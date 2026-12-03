use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use anyhow::Result;
use chrono::{DateTime, Utc};
use domus_core::{
    DiscoveredDevice, DriverHealth, EntityView, ExplainReport, KernelEvent, TraceSpan, TraitValue,
};
use domus_store::{
    AgentAttachment, AgentMessagePart, AgentMessageRecord, AgentToolCallRecord, ToolPartStatus,
};
use futures_util::StreamExt;
use rig_agent::AgentBuilder;
use rig_agent::agent::MultiTurnStreamItem;
use rig_core::message::{
    DocumentSourceKind, Image, ImageMediaType, Message, MimeType, UserContent,
};
use rig_core::providers::openai::OpenAIConfig;
use rig_core::streaming::{Item, StreamEvent};
use rig_core::tool::{Tool, ToolContext};
use schemars::{JsonSchema, schema_for};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use thiserror::Error;
use tokio::sync::Mutex;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AgentAutonomy {
    #[default]
    Direct,
    Propose,
}

#[derive(Debug, Clone)]
pub struct AgentConfig {
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub title_model: Option<String>,
    pub autonomy: AgentAutonomy,
    pub max_turns: usize,
}

#[derive(Debug, Clone, Default)]
pub struct AgentRunOptions {
    pub model: Option<String>,
    pub reasoning_effort: Option<String>,
    pub attachments: Vec<AgentAttachment>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WriteConfigOutcome {
    pub applied: bool,
    pub path: String,
    pub commit_hash: Option<String>,
    pub simulation_actions: usize,
    pub simulation_errors: Vec<String>,
    pub summary: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proposed_content: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RollbackOutcome {
    pub reverted: bool,
    pub message: String,
    pub head_commit: Option<String>,
}

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// In-process kernel operations exposed to the embedded `rig-core` agent tools.
pub trait KernelBackend: Send + Sync + 'static {
    fn list_entities(&self) -> BoxFuture<'_, (Vec<EntityView>, BTreeMap<String, String>)>;
    fn explain_entity(&self, entity_id: String) -> BoxFuture<'_, Option<ExplainReport>>;
    fn list_drivers(&self) -> BoxFuture<'_, Vec<DriverHealth>>;
    fn list_discovery(&self) -> BoxFuture<'_, Vec<DiscoveredDevice>>;
    fn list_events(
        &self,
        entity_id: Option<String>,
        limit: i64,
    ) -> BoxFuture<'_, Result<Vec<KernelEvent>>>;
    fn list_traces(
        &self,
        entity_id: Option<String>,
        limit: i64,
    ) -> BoxFuture<'_, Result<Vec<TraceSpan>>>;
    fn list_config_files(&self) -> BoxFuture<'_, Result<Vec<String>>>;
    fn read_config_file(&self, rel_path: String) -> BoxFuture<'_, Result<String>>;
    fn write_config_file(
        &self,
        rel_path: String,
        content: String,
        commit_message: String,
        autonomy: AgentAutonomy,
    ) -> BoxFuture<'_, Result<WriteConfigOutcome>>;
    fn acquire_agent_lease(
        &self,
        entity_id: String,
        desired: TraitValue,
        reason: String,
        ttl_seconds: Option<i64>,
        autonomy: AgentAutonomy,
    ) -> BoxFuture<'_, Result<String>>;
    fn rollback_config(&self, autonomy: AgentAutonomy) -> BoxFuture<'_, Result<RollbackOutcome>>;
}

#[derive(Debug, Error)]
#[error("{0}")]
struct ToolErr(String);

fn truncate_str(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_string();
    }
    let mut end = max_bytes;
    while !s.is_char_boundary(end) && end > 0 {
        end -= 1;
    }
    format!("{}...(truncated)", &s[..end])
}

#[derive(Clone)]
struct ToolRecorder {
    calls: Arc<Mutex<Vec<AgentToolCallRecord>>>,
}

impl ToolRecorder {
    fn new() -> Self {
        Self {
            calls: Arc::new(Mutex::new(Vec::new())),
        }
    }

    async fn record(&self, tool: &str, arguments: Value, result: &Result<String, ToolErr>) {
        let (ok, text) = match result {
            Ok(s) => (true, truncate_str(s, 2000)),
            Err(e) => (false, truncate_str(&e.0, 1000)),
        };
        self.calls.lock().await.push(AgentToolCallRecord {
            tool: tool.to_string(),
            arguments,
            result: text,
            ok,
        });
    }

    async fn take(&self) -> Vec<AgentToolCallRecord> {
        self.calls.lock().await.clone()
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
struct EmptyArgs {}

#[derive(Debug, Deserialize, JsonSchema)]
struct EntityIdArgs {
    /// Logical entity id (e.g. "bedroom.lamp", "living_room.air_quality").
    entity_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct EventsTracesArgs {
    /// Optional logical entity id filter.
    entity_id: Option<String>,
    /// Maximum items to return (default 25, max 100).
    limit: Option<i64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct ReadConfigArgs {
    /// Relative path inside the declarative config directory (e.g. "domusd.toml",
    /// "topology/home.toml", "automations/grow_lights.star", "dashboards/home.star").
    path: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct WriteConfigArgs {
    /// Relative path inside the declarative config directory
    /// ("domusd.toml", "topology/<name>.toml", "automations/<name>.star",
    /// or "dashboards/<name>.star").
    path: String,
    /// Full file contents to validate, simulate, and (in direct mode) commit & reload.
    content: String,
    /// Concise Conventional Commit message describing the change.
    commit_message: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct AcquireLeaseArgs {
    /// Logical entity id to actuate.
    entity_id: String,
    /// Tagged TraitValue JSON, e.g. {"kind":"switchable","on":true} or
    /// {"kind":"dimmable","brightness_pct":50.0}.
    desired: Value,
    /// Short explanation recorded in lease provenance.
    reason: String,
    /// Optional TTL in seconds (must be positive if provided).
    ttl_seconds: Option<i64>,
}

fn schema_json<T: JsonSchema>() -> Value {
    serde_json::to_value(schema_for!(T)).unwrap_or_else(|_| json!({}))
}

struct ListEntitiesTool {
    backend: Arc<dyn KernelBackend>,
    rec: ToolRecorder,
}

impl Tool for ListEntitiesTool {
    const NAME: &'static str = "list_entities";
    type Args = EmptyArgs;
    type Output = String;
    type Error = ToolErr;

    fn description(&self) -> String {
        "List all declared rooms and entities with their observed traits and active leases."
            .to_string()
    }
    fn parameters(&self) -> Value {
        schema_json::<Self::Args>()
    }
    async fn call(&self, _ctx: &mut ToolContext, _args: Self::Args) -> Result<String, ToolErr> {
        let (entities, rooms) = self.backend.list_entities().await;
        let out = serde_json::to_string_pretty(&json!({
            "rooms": rooms,
            "entities": entities,
        }))
        .map_err(|e| ToolErr(e.to_string()));
        self.rec.record(Self::NAME, json!({}), &out).await;
        out
    }
}

struct ExplainEntityTool {
    backend: Arc<dyn KernelBackend>,
    rec: ToolRecorder,
}

impl Tool for ExplainEntityTool {
    const NAME: &'static str = "explain_entity";
    type Args = EntityIdArgs;
    type Output = String;
    type Error = ToolErr;

    fn description(&self) -> String {
        "Explain why an entity is in its current state: observed value, winning lease, suppressed leases, and convergence."
            .to_string()
    }
    fn parameters(&self) -> Value {
        schema_json::<Self::Args>()
    }
    async fn call(&self, _ctx: &mut ToolContext, args: Self::Args) -> Result<String, ToolErr> {
        let arg_val = json!({ "entity_id": args.entity_id });
        let out = match self.backend.explain_entity(args.entity_id.clone()).await {
            Some(rep) => serde_json::to_string_pretty(&rep).map_err(|e| ToolErr(e.to_string())),
            None => Err(ToolErr(format!("unknown entity '{}'", args.entity_id))),
        };
        self.rec.record(Self::NAME, arg_val, &out).await;
        out
    }
}

struct ListDriversTool {
    backend: Arc<dyn KernelBackend>,
    rec: ToolRecorder,
}

impl Tool for ListDriversTool {
    const NAME: &'static str = "list_drivers";
    type Args = EmptyArgs;
    type Output = String;
    type Error = ToolErr;

    fn description(&self) -> String {
        "List driver health statuses (healthy, degraded, auth_expired, unreachable) and diagnostic messages."
            .to_string()
    }
    fn parameters(&self) -> Value {
        schema_json::<Self::Args>()
    }
    async fn call(&self, _ctx: &mut ToolContext, _args: Self::Args) -> Result<String, ToolErr> {
        let drivers = self.backend.list_drivers().await;
        let out = serde_json::to_string_pretty(&drivers).map_err(|e| ToolErr(e.to_string()));
        self.rec.record(Self::NAME, json!({}), &out).await;
        out
    }
}

struct ListDiscoveryTool {
    backend: Arc<dyn KernelBackend>,
    rec: ToolRecorder,
}

impl Tool for ListDiscoveryTool {
    const NAME: &'static str = "list_discovery";
    type Args = EmptyArgs;
    type Output = String;
    type Error = ToolErr;

    fn description(&self) -> String {
        "List unadopted devices waiting in the discovery inbox (returns first 50 plus total count)."
            .to_string()
    }
    fn parameters(&self) -> Value {
        schema_json::<Self::Args>()
    }
    async fn call(&self, _ctx: &mut ToolContext, _args: Self::Args) -> Result<String, ToolErr> {
        let devices = self.backend.list_discovery().await;
        let total = devices.len();
        let sample: Vec<_> = devices.into_iter().take(50).collect();
        let out = serde_json::to_string_pretty(&json!({
            "total": total,
            "devices": sample,
        }))
        .map_err(|e| ToolErr(e.to_string()));
        self.rec.record(Self::NAME, json!({}), &out).await;
        out
    }
}

struct ListEventsAndTracesTool {
    backend: Arc<dyn KernelBackend>,
    rec: ToolRecorder,
}

impl Tool for ListEventsAndTracesTool {
    const NAME: &'static str = "list_events_and_traces";
    type Args = EventsTracesArgs;
    type Output = String;
    type Error = ToolErr;

    fn description(&self) -> String {
        "Fetch recent kernel events and causal trace spans from SQLite, optionally filtered by entity_id."
            .to_string()
    }
    fn parameters(&self) -> Value {
        schema_json::<Self::Args>()
    }
    async fn call(&self, _ctx: &mut ToolContext, args: Self::Args) -> Result<String, ToolErr> {
        let limit = args.limit.unwrap_or(25).clamp(1, 100);
        let arg_val = json!({ "entity_id": args.entity_id, "limit": limit });
        let events = self
            .backend
            .list_events(args.entity_id.clone(), limit)
            .await
            .map_err(|e| ToolErr(e.to_string()));
        let traces = self
            .backend
            .list_traces(args.entity_id, limit)
            .await
            .map_err(|e| ToolErr(e.to_string()));
        let out = match (events, traces) {
            (Ok(ev), Ok(tr)) => serde_json::to_string_pretty(&json!({
                "events": ev,
                "traces": tr,
            }))
            .map_err(|e| ToolErr(e.to_string())),
            (Err(e), _) | (_, Err(e)) => Err(e),
        };
        self.rec.record(Self::NAME, arg_val, &out).await;
        out
    }
}

struct ListConfigFilesTool {
    backend: Arc<dyn KernelBackend>,
    rec: ToolRecorder,
}

impl Tool for ListConfigFilesTool {
    const NAME: &'static str = "list_config_files";
    type Args = EmptyArgs;
    type Output = String;
    type Error = ToolErr;

    fn description(&self) -> String {
        "List all declarative config files (domusd.toml, topology/*.toml, automations/*.star, dashboards/*.star)."
            .to_string()
    }
    fn parameters(&self) -> Value {
        schema_json::<Self::Args>()
    }
    async fn call(&self, _ctx: &mut ToolContext, _args: Self::Args) -> Result<String, ToolErr> {
        let out = self
            .backend
            .list_config_files()
            .await
            .and_then(|files| Ok(serde_json::to_string_pretty(&files)?))
            .map_err(|e| ToolErr(e.to_string()));
        self.rec.record(Self::NAME, json!({}), &out).await;
        out
    }
}

struct ReadConfigFileTool {
    backend: Arc<dyn KernelBackend>,
    rec: ToolRecorder,
}

impl Tool for ReadConfigFileTool {
    const NAME: &'static str = "read_config_file";
    type Args = ReadConfigArgs;
    type Output = String;
    type Error = ToolErr;

    fn description(&self) -> String {
        "Read the contents of a declarative config, automation, or dashboard file (secrets are never accessible)."
            .to_string()
    }
    fn parameters(&self) -> Value {
        schema_json::<Self::Args>()
    }
    async fn call(&self, _ctx: &mut ToolContext, args: Self::Args) -> Result<String, ToolErr> {
        let arg_val = json!({ "path": args.path });
        let out = self
            .backend
            .read_config_file(args.path)
            .await
            .map_err(|e| ToolErr(e.to_string()));
        self.rec.record(Self::NAME, arg_val, &out).await;
        out
    }
}

struct WriteConfigFileTool {
    backend: Arc<dyn KernelBackend>,
    autonomy: AgentAutonomy,
    rec: ToolRecorder,
}

impl Tool for WriteConfigFileTool {
    const NAME: &'static str = "write_config_file";
    type Args = WriteConfigArgs;
    type Output = String;
    type Error = ToolErr;

    fn description(&self) -> String {
        "Validate, simulate against historical events, and (in direct autonomy mode) commit and hot-reload a declarative config, Starlark automation, or Starlark dashboard file."
            .to_string()
    }
    fn parameters(&self) -> Value {
        schema_json::<Self::Args>()
    }
    async fn call(&self, _ctx: &mut ToolContext, args: Self::Args) -> Result<String, ToolErr> {
        let arg_val = json!({
            "path": args.path,
            "commit_message": args.commit_message,
            "bytes": args.content.len(),
        });
        let out = self
            .backend
            .write_config_file(args.path, args.content, args.commit_message, self.autonomy)
            .await
            .and_then(|res| Ok(serde_json::to_string_pretty(&res)?))
            .map_err(|e| ToolErr(e.to_string()));
        self.rec.record(Self::NAME, arg_val, &out).await;
        out
    }
}

struct AcquireLeaseTool {
    backend: Arc<dyn KernelBackend>,
    autonomy: AgentAutonomy,
    rec: ToolRecorder,
}

impl Tool for AcquireLeaseTool {
    const NAME: &'static str = "control_device";
    type Args = AcquireLeaseArgs;
    type Output = String;
    type Error = ToolErr;

    fn description(&self) -> String {
        "Control a device by setting a temporary override on one of its traits (subject to configured limits)."
            .to_string()
    }
    fn parameters(&self) -> Value {
        schema_json::<Self::Args>()
    }
    async fn call(&self, _ctx: &mut ToolContext, args: Self::Args) -> Result<String, ToolErr> {
        let arg_val = json!({
            "entity_id": args.entity_id,
            "desired": args.desired,
            "reason": args.reason,
            "ttl_seconds": args.ttl_seconds,
        });
        let out = if self.autonomy != AgentAutonomy::Direct {
            Err(ToolErr(
                "acquire_lease is disabled in propose autonomy mode".to_string(),
            ))
        } else {
            let parsed: Result<TraitValue, ToolErr> = serde_json::from_value(args.desired)
                .map_err(|e| ToolErr(format!("invalid TraitValue: {e}")));
            match parsed {
                Ok(val) => self
                    .backend
                    .acquire_agent_lease(
                        args.entity_id,
                        val,
                        args.reason,
                        args.ttl_seconds,
                        self.autonomy,
                    )
                    .await
                    .map_err(|e| ToolErr(e.to_string())),
                Err(e) => Err(e),
            }
        };
        self.rec.record(Self::NAME, arg_val, &out).await;
        out
    }
}

struct RollbackConfigTool {
    backend: Arc<dyn KernelBackend>,
    autonomy: AgentAutonomy,
    rec: ToolRecorder,
}

impl Tool for RollbackConfigTool {
    const NAME: &'static str = "rollback_config";
    type Args = EmptyArgs;
    type Output = String;
    type Error = ToolErr;

    fn description(&self) -> String {
        "Revert the latest commit in the embedded declarative config repo and hot-reload domusd."
            .to_string()
    }
    fn parameters(&self) -> Value {
        schema_json::<Self::Args>()
    }
    async fn call(&self, _ctx: &mut ToolContext, _args: Self::Args) -> Result<String, ToolErr> {
        let out = if self.autonomy != AgentAutonomy::Direct {
            Err(ToolErr(
                "rollback_config is disabled in propose autonomy mode".to_string(),
            ))
        } else {
            self.backend
                .rollback_config(self.autonomy)
                .await
                .and_then(|res| Ok(serde_json::to_string_pretty(&res)?))
                .map_err(|e| ToolErr(e.to_string()))
        };
        self.rec.record(Self::NAME, json!({}), &out).await;
        out
    }
}

pub const TRIAGE_PROMPT: &str = "\
Perform a concise system health triage of this home. \
Inspect driver health (`list_drivers`), declared entities (`list_entities`), and recent events/traces (`list_events_and_traces`). \
Report: (1) any degraded/auth_expired/unreachable drivers or read-only shadow bridges, (2) any unavailable or stale sensors/entities (like dead batteries), \
(3) any active overrides or limit denials, and (4) clear, prioritized next actions.";

const DASHBOARD_DSL_GUIDE: &str = "\
Starlark Dashboard DSL (`dashboards/*.star`):
Define `dashboard(world)` returning `page(title, sections=[...])`.
Layout rules:
- `section(title, widgets, layout=\"card\")` (or `card(title, widgets)`) renders as a bordered card panel in the responsive column grid.
- Only pass `layout=\"strip\"` for a short row of 2-4 top quick-access chips; NEVER put large groups of devices in a strip.
- `room_card(room_id, title, entity_ids)` renders a room card panel (often paired with `room_entities(world, room_id)`).
- `scene_button(label, scene)` is placed in the sticky page header bar.
- `metric_card(entity_id, metrics, label=None)` is placed in the sticky page header bar as live reading chips.
  Valid metric keys: \"co2_ppm\", \"temp_c\", \"humidity_pct\", \"voc_ppb\", \"pm25_ugm3\", \"power_w\", \"energy_kwh\", \"battery_pct\".
  Never guess \"value\" for air_quality entities — always use \"temp_c\", \"humidity_pct\", \"co2_ppm\", etc.
Row widgets inside cards:
- `dimmer(entity_id, label=None)` — light row with toggle + brightness slider.
- `toggle(entity_id, label=None)` — switch row with toggle + wattage when metered.
- `media_card(entity_id, label=None)` — speaker/TV row with playback state, track title, and play/pause.
- `climate_card(entity_id, label=None)` — thermostat/AC row with mode and current/target temperature.
- `status_badge(label, entity_id)` — read-only status row (doors, windows, sensors).
Keep dashboards scannable: group into 4-8 balanced cards (by room or by function), avoid duplicate devices across cards, and use concise labels.";

fn build_preamble(autonomy: AgentAutonomy) -> String {
    let mode_note = match autonomy {
        AgentAutonomy::Direct => {
            "Config edits via `write_config_file` validate, simulate, commit to Git, and hot-reload immediately. Every edit is reversible via `rollback_config`."
        }
        AgentAutonomy::Propose => {
            "Proposal mode: `write_config_file` validates and simulates changes without applying them to disk; present the validated result clearly."
        }
    };
    format!(
        "You are the embedded steward for `domusd`, a declarative local-first home automation system.\n\
         Always ground answers in live tool calls—never guess entity IDs, states, or config contents.\n\
         Use plain, human-friendly language (say \"override\" or \"paused automation\", never jargon like \"lease\" or \"arbitrator\").\n\
         Starlark Automations (`automations/*.star`): define pure `reconcile(world, clock)` and/or `on_event(event, world, clock)` returning lists of `intent(...)`, `acquire_lease(...)`, `release_lease(...)`, or `alert(...)`. Builtins: `param(world, key, default)`, `has_lease(world, entity_id, owner)`, `is_on(world, entity_id)`, `room_entities(world, room_id)`, `duration(seconds=, minutes=, hours=)`.\n\
         {DASHBOARD_DSL_GUIDE}\n\
         {mode_note}\n\
         Keep responses concise, concrete, and formatted in clean Markdown."
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActiveToolStatus {
    Running,
    Ok,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActiveToolCall {
    pub id: String,
    pub tool: String,
    pub arguments: Value,
    pub status: ActiveToolStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActiveAgentRun {
    pub session_id: Uuid,
    pub started_at: DateTime<Utc>,
    pub thinking: String,
    pub text: String,
    pub tool_calls: Vec<ActiveToolCall>,
    pub parts: Vec<AgentMessagePart>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AgentStreamEvent {
    Snapshot {
        running: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        active_run: Option<ActiveAgentRun>,
        #[serde(skip_serializing_if = "Option::is_none")]
        last_error: Option<String>,
    },
    RunStarted {
        session_id: Uuid,
        started_at: DateTime<Utc>,
    },
    ThinkingDelta {
        text: String,
    },
    ToolCallStarted {
        id: String,
        tool: String,
        arguments: Value,
    },
    ToolCallFinished {
        id: String,
        tool: String,
        ok: bool,
        result: String,
    },
    TextDelta {
        text: String,
    },
    RunCompleted {
        message: AgentMessageRecord,
    },
    RunFailed {
        error: String,
    },
    RunCancelled,
}

#[derive(Debug, Clone)]
pub struct AgentTurnOutput {
    pub reply: String,
    pub thinking: String,
    pub tool_calls: Vec<AgentToolCallRecord>,
    pub parts: Vec<AgentMessagePart>,
}

const MAX_LLM_HISTORY_MESSAGES: usize = 24;

pub async fn run_agent_turn(
    cfg: &AgentConfig,
    backend: Arc<dyn KernelBackend>,
    prior_messages: &[AgentMessageRecord],
    user_prompt: &str,
) -> Result<AgentTurnOutput> {
    run_agent_turn_stream(
        cfg,
        backend,
        prior_messages,
        user_prompt,
        &AgentRunOptions::default(),
        |_| {},
    )
    .await
}

fn build_user_message(text: &str, attachments: &[AgentAttachment]) -> Message {
    if attachments.is_empty() {
        return Message::user(text.to_string());
    }
    let mut items = Vec::with_capacity(attachments.len() + 1);
    if !text.is_empty() {
        items.push(UserContent::text(text.to_string()));
    }
    for att in attachments {
        items.push(UserContent::Image(Image {
            data: DocumentSourceKind::Base64(att.data_base64.clone()),
            media_type: ImageMediaType::from_mime_type(&att.media_type),
            detail: None,
            native: None,
        }));
    }
    if items.is_empty() {
        Message::user(text.to_string())
    } else {
        Message::User { content: items }
    }
}

/// Generate a concise 3-6 word thread title using a fast/tiny model.
pub async fn generate_session_title(cfg: &AgentConfig, first_prompt: &str) -> Result<String> {
    let model_name = cfg
        .title_model
        .as_deref()
        .filter(|m| !m.trim().is_empty())
        .unwrap_or(&cfg.model);
    let client = OpenAIConfig::new(cfg.api_key.clone())
        .with_base_url(cfg.base_url.clone())
        .client();
    let agent = AgentBuilder::new(client.chat(model_name.to_string()))
        // Reasoning models consume completion tokens while thinking before
        // emitting the final title, so give them enough headroom to finish.
        .max_tokens(512)
        .preamble(
            "Generate a concise 3 to 6 word title for this smart home assistant conversation. \
             Output plain text only: no quotes, no markdown, no prefixes, no trailing punctuation.",
        )
        .build();
    let raw = agent
        .prompt(truncate_str(first_prompt, 600))
        .await?
        .output()
        .to_string();
    let cleaned = raw
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim()
        .trim_matches(|c| matches!(c, '"' | '\'' | '`' | '.' | '#'))
        .trim();
    if cleaned.is_empty() {
        anyhow::bail!("empty generated title");
    }
    Ok(truncate_str(cleaned, 80))
}

/// Build a compact line-level summary of changes between `old_content` and
/// `new_content` suitable for feeding to a fast model for commit messages.
fn compact_diff_excerpt(old_content: &str, new_content: &str) -> String {
    let old_lines: Vec<&str> = old_content.lines().collect();
    let new_lines: Vec<&str> = new_content.lines().collect();
    let mut prefix = 0;
    while prefix < old_lines.len()
        && prefix < new_lines.len()
        && old_lines[prefix] == new_lines[prefix]
    {
        prefix += 1;
    }
    let mut suffix = 0;
    while prefix + suffix < old_lines.len()
        && prefix + suffix < new_lines.len()
        && old_lines[old_lines.len() - 1 - suffix] == new_lines[new_lines.len() - 1 - suffix]
    {
        suffix += 1;
    }
    let old_end = old_lines.len().saturating_sub(suffix);
    let new_end = new_lines.len().saturating_sub(suffix);
    let mut removed = String::new();
    for line in &old_lines[prefix..old_end] {
        let piece = truncate_str(line, 240);
        if removed.len() + piece.len() + 2 > 1400 {
            break;
        }
        removed.push('-');
        removed.push_str(&piece);
        removed.push('\n');
    }
    let mut added = String::new();
    for line in &new_lines[prefix..new_end] {
        let piece = truncate_str(line, 240);
        if added.len() + piece.len() + 2 > 1800 {
            break;
        }
        added.push('+');
        added.push_str(&piece);
        added.push('\n');
    }
    let mut out = String::with_capacity(removed.len() + added.len());
    out.push_str(&removed);
    out.push_str(&added);
    if out.is_empty() {
        truncate_str(new_content, 1600)
    } else {
        out
    }
}

/// Generate a concise Conventional Commit message for a config file edit using
/// the configured fast/title model (`DOMUSD_AGENT_TITLE_MODEL`, falling back
/// to `DOMUSD_AGENT_MODEL`).
pub async fn generate_commit_message(
    cfg: &AgentConfig,
    path: &str,
    old_content: &str,
    new_content: &str,
) -> Result<String> {
    let model_name = cfg
        .title_model
        .as_deref()
        .filter(|m| !m.trim().is_empty())
        .unwrap_or(&cfg.model);
    let client = OpenAIConfig::new(cfg.api_key.clone())
        .with_base_url(cfg.base_url.clone())
        .client();
    let agent = AgentBuilder::new(client.chat(model_name.to_string()))
        .max_tokens(512)
        .preamble(
            "Write one Conventional Commit subject line (<= 72 chars) describing a declarative \
             smart-home config edit (e.g. 'feat(automations): turn off porch light at 23:00' or \
             'feat(topology): add kitchen pendant lamp'). Output plain text only: single line, \
             no quotes, no backticks, no trailing period.",
        )
        .build();
    let excerpt = compact_diff_excerpt(old_content, new_content);
    let prompt = format!("File: {path}\n\nDiff excerpt:\n{excerpt}");
    let raw = agent.prompt(prompt).await?.output().to_string();
    let cleaned = raw
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim()
        .trim_matches(|c| matches!(c, '"' | '\'' | '`' | '.'))
        .trim();
    if cleaned.is_empty() {
        anyhow::bail!("empty generated commit message");
    }
    Ok(truncate_str(cleaned, 72))
}

pub async fn run_agent_turn_stream<F>(
    cfg: &AgentConfig,
    backend: Arc<dyn KernelBackend>,
    prior_messages: &[AgentMessageRecord],
    user_prompt: &str,
    options: &AgentRunOptions,
    mut on_event: F,
) -> Result<AgentTurnOutput>
where
    F: FnMut(AgentStreamEvent) + Send,
{
    let active_model = options
        .model
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .unwrap_or(&cfg.model);
    let client = OpenAIConfig::new(cfg.api_key.clone())
        .with_base_url(cfg.base_url.clone())
        .client();
    let model = client.chat(active_model.to_string());
    let rec = ToolRecorder::new();

    let mut builder = AgentBuilder::new(model)
        .preamble(build_preamble(cfg.autonomy))
        .tool(ListEntitiesTool {
            backend: backend.clone(),
            rec: rec.clone(),
        })
        .tool(ExplainEntityTool {
            backend: backend.clone(),
            rec: rec.clone(),
        })
        .tool(ListDriversTool {
            backend: backend.clone(),
            rec: rec.clone(),
        })
        .tool(ListDiscoveryTool {
            backend: backend.clone(),
            rec: rec.clone(),
        })
        .tool(ListEventsAndTracesTool {
            backend: backend.clone(),
            rec: rec.clone(),
        })
        .tool(ListConfigFilesTool {
            backend: backend.clone(),
            rec: rec.clone(),
        })
        .tool(ReadConfigFileTool {
            backend: backend.clone(),
            rec: rec.clone(),
        })
        .tool(WriteConfigFileTool {
            backend: backend.clone(),
            autonomy: cfg.autonomy,
            rec: rec.clone(),
        });

    if let Some(effort) = options
        .reasoning_effort
        .as_deref()
        .map(str::trim)
        .filter(|e| matches!(*e, "low" | "medium" | "high"))
    {
        builder = builder.additional_params(json!({ "reasoning_effort": effort }));
    }

    if cfg.autonomy == AgentAutonomy::Direct {
        builder = builder
            .tool(AcquireLeaseTool {
                backend: backend.clone(),
                autonomy: cfg.autonomy,
                rec: rec.clone(),
            })
            .tool(RollbackConfigTool {
                backend,
                autonomy: cfg.autonomy,
                rec: rec.clone(),
            });
    }

    let agent = builder.build();

    let start = prior_messages
        .len()
        .saturating_sub(MAX_LLM_HISTORY_MESSAGES);
    let history: Vec<Message> = prior_messages[start..]
        .iter()
        .map(|m| {
            if m.role == "assistant" {
                Message::assistant(m.content.clone())
            } else {
                build_user_message(&m.content, &m.attachments)
            }
        })
        .collect();

    let current_msg = build_user_message(user_prompt, &options.attachments);

    let mut stream = agent
        .prompt(current_msg)
        .history(history)
        .max_turns(cfg.max_turns)
        .stream();

    let mut thinking = String::new();
    let mut reply = String::new();
    let mut parts: Vec<AgentMessagePart> = Vec::new();
    let mut need_thinking_sep = false;

    while let Some(item) = stream.next().await {
        match item? {
            MultiTurnStreamItem::StreamAssistantItem(Item::Event(StreamEvent::Reasoning {
                text,
                ..
            })) => {
                if !text.is_empty() {
                    if need_thinking_sep && !thinking.is_empty() {
                        thinking.push_str("\n\n");
                    }
                    need_thinking_sep = false;
                    thinking.push_str(&text);
                    if let Some(AgentMessagePart::Reasoning { text: buf }) = parts.last_mut() {
                        buf.push_str(&text);
                    } else {
                        parts.push(AgentMessagePart::Reasoning { text: text.clone() });
                    }
                    on_event(AgentStreamEvent::ThinkingDelta { text });
                }
            }
            MultiTurnStreamItem::StreamAssistantItem(Item::Event(StreamEvent::Text {
                text,
                ..
            })) => {
                if !text.is_empty() {
                    reply.push_str(&text);
                    if let Some(AgentMessagePart::Text { text: buf }) = parts.last_mut() {
                        buf.push_str(&text);
                    } else {
                        parts.push(AgentMessagePart::Text { text: text.clone() });
                    }
                    on_event(AgentStreamEvent::TextDelta { text });
                }
            }
            MultiTurnStreamItem::ToolExecutionStarted { tool_call } => {
                if !thinking.is_empty() {
                    need_thinking_sep = true;
                }
                let id = tool_call.id.to_string();
                let tool = tool_call.function.name.to_string();
                let arguments = Value::Object(tool_call.function.arguments.clone());
                parts.push(AgentMessagePart::ToolCall {
                    id: id.clone(),
                    tool: tool.clone(),
                    arguments: arguments.clone(),
                    status: ToolPartStatus::Running,
                    result: None,
                });
                on_event(AgentStreamEvent::ToolCallStarted {
                    id,
                    tool,
                    arguments,
                });
            }
            MultiTurnStreamItem::ToolResultItem { tool_result, .. } => {
                let text = tool_result
                    .content
                    .iter()
                    .map(|c| c.to_text("[image]"))
                    .collect::<Vec<_>>()
                    .join("\n");
                let preview = truncate_str(&text, 4000);
                let id = tool_result.call.to_string();
                let tool = tool_result.name.to_string();
                let ok = !tool_result.is_error;
                if let Some(AgentMessagePart::ToolCall { status, result, .. }) = parts
                    .iter_mut()
                    .rev()
                    .find(|p| matches!(p, AgentMessagePart::ToolCall { id: pid, .. } if *pid == id))
                {
                    *status = if ok {
                        ToolPartStatus::Ok
                    } else {
                        ToolPartStatus::Error
                    };
                    *result = Some(preview.clone());
                } else {
                    parts.push(AgentMessagePart::ToolCall {
                        id: id.clone(),
                        tool: tool.clone(),
                        arguments: json!({}),
                        status: if ok {
                            ToolPartStatus::Ok
                        } else {
                            ToolPartStatus::Error
                        },
                        result: Some(preview.clone()),
                    });
                }
                on_event(AgentStreamEvent::ToolCallFinished {
                    id,
                    tool,
                    ok,
                    result: preview,
                });
            }
            MultiTurnStreamItem::FinalResponse(resp) => {
                let final_text = resp.output().to_string();
                if !final_text.is_empty() {
                    if reply.is_empty() {
                        parts.push(AgentMessagePart::Text {
                            text: final_text.clone(),
                        });
                        on_event(AgentStreamEvent::TextDelta {
                            text: final_text.clone(),
                        });
                    }
                    reply = final_text;
                }
            }
            _ => {}
        }
    }

    let tool_calls = rec.take().await;
    Ok(AgentTurnOutput {
        reply,
        thinking,
        tool_calls,
        parts,
    })
}

/// Validates that a relative config path targets only whitelisted declarative
/// files directly scanned by `DomusConfig::load_dir` and never escapes the
/// config directory.
pub fn validate_declarative_rel_path(rel_path: &str) -> Result<std::path::PathBuf> {
    let p = std::path::Path::new(rel_path);
    if p.is_absolute() {
        anyhow::bail!("config path must be relative: {rel_path}");
    }
    let mut parts = Vec::new();
    for comp in p.components() {
        match comp {
            std::path::Component::Normal(seg) => {
                let s = seg
                    .to_str()
                    .ok_or_else(|| anyhow::anyhow!("non-UTF-8 path segment in '{rel_path}'"))?;
                if s.is_empty() || s.starts_with('.') {
                    anyhow::bail!("invalid path segment '{s}' in '{rel_path}'");
                }
                parts.push(s);
            }
            _ => anyhow::bail!("invalid path component in '{rel_path}'"),
        }
    }
    let allowed = match parts.as_slice() {
        ["domusd.toml"] => true,
        ["topology", file] => file.ends_with(".toml") && file.len() > ".toml".len(),
        ["automations" | "dashboards", file] => {
            file.ends_with(".star") && file.len() > ".star".len()
        }
        _ => false,
    };
    if !allowed {
        anyhow::bail!("path '{rel_path}' is outside allowed declarative config files");
    }
    Ok(p.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_declarative_config_paths_strictly() {
        assert!(validate_declarative_rel_path("domusd.toml").is_ok());
        assert!(validate_declarative_rel_path("topology/home.toml").is_ok());
        assert!(validate_declarative_rel_path("automations/towel.star").is_ok());
        assert!(validate_declarative_rel_path("dashboards/home.star").is_ok());
        assert!(validate_declarative_rel_path("automations/sub/towel.star").is_err());
        assert!(validate_declarative_rel_path("automations/.star").is_err());
        assert!(validate_declarative_rel_path("topology/.hidden.toml").is_err());
        assert!(validate_declarative_rel_path("../secrets/ha-token").is_err());
        assert!(validate_declarative_rel_path("/etc/passwd").is_err());
        assert!(validate_declarative_rel_path(".git/config").is_err());
        assert!(validate_declarative_rel_path("secrets.env").is_err());
    }
}
