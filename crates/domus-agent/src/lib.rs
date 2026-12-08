use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use anyhow::Result;
use chrono::{DateTime, Utc};
use domus_core::{
    DiscoveredDevice, DriverHealth, EntityView, ExplainReport, KernelEvent, TraceSpan, TraitValue,
    ValueQuality,
};
use domus_store::{
    AgentAttachment, AgentMessagePart, AgentMessageRecord, AgentToolCallRecord,
    ConfigProposalStatus, ToolPartStatus,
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
    pub autonomy: Option<AgentAutonomy>,
    pub attachments: Vec<AgentAttachment>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WriteConfigOutcome {
    pub applied: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proposal_id: Option<Uuid>,
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit_message: Option<String>,
    pub commit_hash: Option<String>,
    pub simulation_actions: usize,
    pub simulation_errors: Vec<String>,
    pub summary: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diff: Option<String>,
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
    fn list_automations(&self) -> BoxFuture<'_, Value>;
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
    fn edit_config_file(
        &self,
        rel_path: String,
        old_text: String,
        new_text: String,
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
    fn get_proposal_status(
        &self,
        id: Uuid,
    ) -> BoxFuture<'_, Option<(ConfigProposalStatus, Option<String>)>>;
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

/// Applies a single unique exact-text replacement to `source`.
/// Returns an informative error if `old_text` matches 0 times or more than once.
pub fn apply_surgical_edit(source: &str, old_text: &str, new_text: &str) -> Result<String> {
    if old_text.is_empty() {
        anyhow::bail!("old_text must not be empty; use write_file to create or replace a file");
    }
    if old_text == new_text {
        anyhow::bail!("old_text and new_text are identical; nothing to change");
    }
    let matches: Vec<usize> = source.match_indices(old_text).map(|(idx, _)| idx).collect();
    match matches.as_slice() {
        [] => {
            anyhow::bail!(
                "old_text was not found in the file. Use read_file or grep_files to inspect the exact current text (including whitespace and indentation)."
            )
        }
        [idx] => {
            let mut updated = String::with_capacity(source.len() - old_text.len() + new_text.len());
            updated.push_str(&source[..*idx]);
            updated.push_str(new_text);
            updated.push_str(&source[*idx + old_text.len()..]);
            Ok(updated)
        }
        many => {
            let lines: Vec<String> = many
                .iter()
                .take(8)
                .map(|&idx| (source[..idx].bytes().filter(|&b| b == b'\n').count() + 1).to_string())
                .collect();
            anyhow::bail!(
                "old_text matched {} places (starting at lines {}). Include more surrounding lines so the match is unique.",
                many.len(),
                lines.join(", ")
            )
        }
    }
}

/// Produces a compact unified diff preview between `old_content` and `new_content`
/// with 3 lines of surrounding context for LLM feedback. Output is byte-capped at
/// `max_bytes` (which may truncate mid-hunk for large edits; the UI renders full
/// diffs from stored proposal/commit contents).
pub fn unified_diff(path: &str, old_content: &str, new_content: &str, max_bytes: usize) -> String {
    let old_lines: Vec<&str> = old_content.lines().collect();
    let new_lines: Vec<&str> = new_content.lines().collect();
    let mut prefix = 0usize;
    while prefix < old_lines.len()
        && prefix < new_lines.len()
        && old_lines[prefix] == new_lines[prefix]
    {
        prefix += 1;
    }
    let mut suffix = 0usize;
    while prefix + suffix < old_lines.len()
        && prefix + suffix < new_lines.len()
        && old_lines[old_lines.len() - 1 - suffix] == new_lines[new_lines.len() - 1 - suffix]
    {
        suffix += 1;
    }
    let old_changed_end = old_lines.len().saturating_sub(suffix);
    let new_changed_end = new_lines.len().saturating_sub(suffix);
    if prefix == old_changed_end && prefix == new_changed_end {
        return String::new();
    }

    const CTX: usize = 3;
    let ctx_before_start = prefix.saturating_sub(CTX);
    let ctx_after_end_old = (old_changed_end + CTX).min(old_lines.len());
    let ctx_after_end_new = (new_changed_end + CTX).min(new_lines.len());

    let old_hunk_len = ctx_after_end_old.saturating_sub(ctx_before_start);
    let new_hunk_len = ctx_after_end_new.saturating_sub(ctx_before_start);
    let old_start_1 = if old_hunk_len == 0 {
        ctx_before_start
    } else {
        ctx_before_start + 1
    };
    let new_start_1 = if new_hunk_len == 0 {
        ctx_before_start
    } else {
        ctx_before_start + 1
    };

    let mut out = format!(
        "--- a/{path}\n+++ b/{path}\n@@ -{old_start_1},{old_hunk_len} +{new_start_1},{new_hunk_len} @@\n"
    );
    for line in &old_lines[ctx_before_start..prefix] {
        out.push(' ');
        out.push_str(line);
        out.push('\n');
    }
    for line in &old_lines[prefix..old_changed_end] {
        out.push('-');
        out.push_str(line);
        out.push('\n');
    }
    for line in &new_lines[prefix..new_changed_end] {
        out.push('+');
        out.push_str(line);
        out.push('\n');
    }
    for line in &old_lines[old_changed_end..ctx_after_end_old] {
        out.push(' ');
        out.push_str(line);
        out.push('\n');
    }
    truncate_str(&out, max_bytes)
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
            Ok(s) => (true, truncate_str(s, 12000)),
            Err(e) => (false, truncate_str(&e.0, 1200)),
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
struct QueryEntitiesArgs {
    /// Optional case-insensitive substring matched against entity id, name, room, tags, or trait kinds.
    query: Option<String>,
    /// Optional room id filter (e.g. "kitchen", "living_room").
    room: Option<String>,
    /// Optional source driver filter (e.g. "lifx", "smarthq", "lutron_leap", "zigbee2mqtt").
    driver: Option<String>,
    /// Optional observed quality filter: "ok", "unavailable", "stale", or "no_reading".
    quality: Option<String>,
    /// Maximum entities to return (default 50, max 200).
    limit: Option<usize>,
    /// Zero-based pagination offset (default 0).
    offset: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct QueryDiscoveryArgs {
    /// Optional case-insensitive substring matched against name, external_id, driver, manufacturer, model, or suggested traits.
    query: Option<String>,
    /// Optional exact driver filter (e.g. "smarthq", "lifx", "zigbee2mqtt").
    driver: Option<String>,
    /// Maximum devices to return (default 50, max 200).
    limit: Option<usize>,
    /// Zero-based pagination offset (default 0).
    offset: Option<usize>,
}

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
struct ReadFileArgs {
    /// Relative path inside the declarative config directory (e.g. "domusd.toml",
    /// "topology/home.toml", "automations/grow_lights.star", "dashboards/home.star").
    path: String,
    /// Optional 1-based starting line number (default 1).
    offset: Option<usize>,
    /// Optional maximum number of lines to return (default 200, max 500).
    limit: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct GrepFilesArgs {
    /// Substring to search for across declarative config files.
    query: String,
    /// Optional file path or directory prefix (e.g. "topology/home.toml" or "automations/").
    path: Option<String>,
    /// Case-sensitive match when true (default false).
    case_sensitive: Option<bool>,
    /// Maximum matching lines to return (default 50, max 200).
    limit: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct EditFileArgs {
    /// Relative path inside the declarative config directory
    /// ("domusd.toml", "topology/<name>.toml", "automations/<name>.star",
    /// or "dashboards/<name>.star").
    path: String,
    /// Exact existing text to find and replace (must match uniquely in the file).
    old_text: String,
    /// Replacement text.
    new_text: String,
    /// Concise Conventional Commit message describing the change.
    commit_message: String,
    /// When true, validate, simulate, and attach an approval proposal without applying immediately.
    dry_run: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct WriteFileArgs {
    /// Relative path inside the declarative config directory
    /// ("domusd.toml", "topology/<name>.toml", "automations/<name>.star",
    /// or "dashboards/<name>.star").
    path: String,
    /// Full file contents to validate, simulate, and propose or commit.
    content: String,
    /// Concise Conventional Commit message describing the change.
    commit_message: String,
    /// When true, validate, simulate, and attach an approval proposal without applying immediately.
    dry_run: Option<bool>,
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

fn entity_overall_quality(entity: &EntityView) -> &'static str {
    if entity.observed.is_empty() {
        return "no_reading";
    }
    if entity
        .observed
        .values()
        .any(|o| o.quality == ValueQuality::Unavailable)
    {
        return "unavailable";
    }
    if entity
        .observed
        .values()
        .any(|o| o.quality == ValueQuality::Stale)
    {
        return "stale";
    }
    "ok"
}

fn summarize_entity(entity: &EntityView) -> Value {
    let observed: BTreeMap<String, Value> = entity
        .observed
        .iter()
        .map(|(k, obs)| {
            (
                format!("{k:?}").to_ascii_lowercase(),
                json!({
                    "value": obs.value,
                    "quality": obs.quality,
                    "driver": obs.source_driver,
                    "last_reported": obs.last_reported,
                }),
            )
        })
        .collect();
    json!({
        "id": entity.id,
        "name": entity.name,
        "room": entity.room,
        "tags": entity.tags,
        "declared_traits": entity.declared_traits,
        "quality": entity_overall_quality(entity),
        "observed": observed,
        "active_leases": entity.active_leases.len(),
        "matter_expose": entity.matter_expose,
    })
}

struct QueryEntitiesTool {
    backend: Arc<dyn KernelBackend>,
    rec: ToolRecorder,
}

impl Tool for QueryEntitiesTool {
    const NAME: &'static str = "query_entities";
    type Args = QueryEntitiesArgs;
    type Output = String;
    type Error = ToolErr;

    fn description(&self) -> String {
        "Search, filter, and paginate declared rooms and entities with observed state summaries. Use explain_entity for full lease/override details on one entity."
            .to_string()
    }
    fn parameters(&self) -> Value {
        schema_json::<Self::Args>()
    }
    async fn call(&self, _ctx: &mut ToolContext, args: Self::Args) -> Result<String, ToolErr> {
        let limit = args.limit.unwrap_or(50).clamp(1, 200);
        let offset = args.offset.unwrap_or(0);
        let q = args
            .query
            .as_deref()
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty());
        let room_f = args
            .room
            .as_deref()
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty());
        let driver_f = args
            .driver
            .as_deref()
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty());
        let quality_f = args
            .quality
            .as_deref()
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty());
        let arg_val = json!({
            "query": args.query,
            "room": args.room,
            "driver": args.driver,
            "quality": args.quality,
            "limit": limit,
            "offset": offset,
        });

        let (entities, rooms) = self.backend.list_entities().await;
        let total = entities.len();
        let filtered: Vec<Value> = entities
            .iter()
            .filter(|e| {
                if let Some(ref rf) = room_f
                    && e.room.to_ascii_lowercase() != *rf
                {
                    return false;
                }
                if let Some(ref df) = driver_f
                    && !e
                        .observed
                        .values()
                        .any(|o| o.source_driver.to_ascii_lowercase() == *df)
                {
                    return false;
                }
                if let Some(ref qf) = quality_f
                    && entity_overall_quality(e) != qf.as_str()
                {
                    return false;
                }
                if let Some(ref needle) = q {
                    let hay = format!(
                        "{} {} {} {} {:?}",
                        e.id,
                        e.name,
                        e.room,
                        e.tags.join(" "),
                        e.declared_traits
                    )
                    .to_ascii_lowercase();
                    if !hay.contains(needle) {
                        return false;
                    }
                }
                true
            })
            .map(summarize_entity)
            .collect();

        let matched = filtered.len();
        let page: Vec<Value> = filtered.into_iter().skip(offset).take(limit).collect();
        let out = serde_json::to_string_pretty(&json!({
            "total": total,
            "matched": matched,
            "offset": offset,
            "limit": limit,
            "rooms": rooms,
            "entities": page,
        }))
        .map_err(|e| ToolErr(e.to_string()));
        self.rec.record(Self::NAME, arg_val, &out).await;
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
        "Explain why an entity is in its current state: observed value, winning override/lease, suppressed intents, and convergence."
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

struct ListAutomationsTool {
    backend: Arc<dyn KernelBackend>,
    rec: ToolRecorder,
}

impl Tool for ListAutomationsTool {
    const NAME: &'static str = "list_automations";
    type Args = EmptyArgs;
    type Output = String;
    type Error = ToolErr;

    fn description(&self) -> String {
        "List all Starlark automations with their enabled state, leading summary, declared triggers (on), reads, writes, upcoming scheduled transitions, write-target overlaps/conflicts, and active manual overrides."
            .to_string()
    }
    fn parameters(&self) -> Value {
        schema_json::<Self::Args>()
    }
    async fn call(&self, _ctx: &mut ToolContext, _args: Self::Args) -> Result<String, ToolErr> {
        let data = self.backend.list_automations().await;
        let out = serde_json::to_string_pretty(&data).map_err(|e| ToolErr(e.to_string()));
        self.rec.record(Self::NAME, json!({}), &out).await;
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

struct QueryDiscoveryTool {
    backend: Arc<dyn KernelBackend>,
    rec: ToolRecorder,
}

impl Tool for QueryDiscoveryTool {
    const NAME: &'static str = "query_discovery";
    type Args = QueryDiscoveryArgs;
    type Output = String;
    type Error = ToolErr;

    fn description(&self) -> String {
        "Search, filter, and paginate unadopted devices in the discovery inbox, with per-driver counts."
            .to_string()
    }
    fn parameters(&self) -> Value {
        schema_json::<Self::Args>()
    }
    async fn call(&self, _ctx: &mut ToolContext, args: Self::Args) -> Result<String, ToolErr> {
        let limit = args.limit.unwrap_or(50).clamp(1, 200);
        let offset = args.offset.unwrap_or(0);
        let q = args
            .query
            .as_deref()
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty());
        let driver_f = args
            .driver
            .as_deref()
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty());
        let arg_val = json!({
            "query": args.query,
            "driver": args.driver,
            "limit": limit,
            "offset": offset,
        });

        let mut devices = self.backend.list_discovery().await;
        let total = devices.len();
        let mut driver_counts: BTreeMap<String, usize> = BTreeMap::new();
        for d in &devices {
            *driver_counts.entry(d.driver.clone()).or_insert(0) += 1;
        }
        devices.sort_by(|a, b| {
            a.driver
                .cmp(&b.driver)
                .then_with(|| {
                    a.name
                        .to_ascii_lowercase()
                        .cmp(&b.name.to_ascii_lowercase())
                })
                .then_with(|| a.external_id.cmp(&b.external_id))
        });

        let filtered: Vec<DiscoveredDevice> = devices
            .into_iter()
            .filter(|d| {
                if let Some(ref df) = driver_f
                    && d.driver.to_ascii_lowercase() != *df
                {
                    return false;
                }
                if let Some(ref needle) = q {
                    let hay = format!(
                        "{} {} {} {} {} {:?}",
                        d.name,
                        d.external_id,
                        d.driver,
                        d.manufacturer.as_deref().unwrap_or(""),
                        d.model.as_deref().unwrap_or(""),
                        d.suggested_traits,
                    )
                    .to_ascii_lowercase();
                    if !hay.contains(needle) {
                        return false;
                    }
                }
                true
            })
            .collect();

        let matched = filtered.len();
        let page: Vec<_> = filtered.into_iter().skip(offset).take(limit).collect();
        let out = serde_json::to_string_pretty(&json!({
            "total": total,
            "matched": matched,
            "offset": offset,
            "limit": limit,
            "driver_counts": driver_counts,
            "devices": page,
        }))
        .map_err(|e| ToolErr(e.to_string()));
        self.rec.record(Self::NAME, arg_val, &out).await;
        out
    }
}

struct QueryEventsTool {
    backend: Arc<dyn KernelBackend>,
    rec: ToolRecorder,
}

impl Tool for QueryEventsTool {
    const NAME: &'static str = "query_events";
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

struct ListFilesTool {
    backend: Arc<dyn KernelBackend>,
    rec: ToolRecorder,
}

impl Tool for ListFilesTool {
    const NAME: &'static str = "list_files";
    type Args = EmptyArgs;
    type Output = String;
    type Error = ToolErr;

    fn description(&self) -> String {
        "List all declarative config files (domusd.toml, topology/*.toml, automations/*.star, dashboards/*.star) with line counts."
            .to_string()
    }
    fn parameters(&self) -> Value {
        schema_json::<Self::Args>()
    }
    async fn call(&self, _ctx: &mut ToolContext, _args: Self::Args) -> Result<String, ToolErr> {
        let out = match self.backend.list_config_files().await {
            Ok(files) => {
                let mut entries = Vec::with_capacity(files.len());
                for path in files {
                    let (lines, bytes) = match self.backend.read_config_file(path.clone()).await {
                        Ok(text) => (text.lines().count(), text.len()),
                        Err(_) => (0, 0),
                    };
                    entries.push(json!({ "path": path, "lines": lines, "bytes": bytes }));
                }
                serde_json::to_string_pretty(&entries).map_err(|e| ToolErr(e.to_string()))
            }
            Err(e) => Err(ToolErr(e.to_string())),
        };
        self.rec.record(Self::NAME, json!({}), &out).await;
        out
    }
}

struct ReadFileTool {
    backend: Arc<dyn KernelBackend>,
    rec: ToolRecorder,
}

impl Tool for ReadFileTool {
    const NAME: &'static str = "read_file";
    type Args = ReadFileArgs;
    type Output = String;
    type Error = ToolErr;

    fn description(&self) -> String {
        "Read a line-numbered slice of a declarative config, automation, or dashboard file (secrets are never accessible). Supports 1-based offset and limit (default 200 lines)."
            .to_string()
    }
    fn parameters(&self) -> Value {
        schema_json::<Self::Args>()
    }
    async fn call(&self, _ctx: &mut ToolContext, args: Self::Args) -> Result<String, ToolErr> {
        let offset = args.offset.unwrap_or(1).max(1);
        let limit = args.limit.unwrap_or(200).clamp(1, 500);
        let arg_val = json!({
            "path": args.path,
            "offset": offset,
            "limit": limit,
        });
        let out = match self.backend.read_config_file(args.path.clone()).await {
            Ok(raw) => {
                let all_lines: Vec<&str> = raw.lines().collect();
                let total_lines = all_lines.len();
                let start_idx = (offset - 1).min(total_lines);
                let end_idx = (start_idx + limit).min(total_lines);
                let mut numbered = String::new();
                for (i, line) in all_lines[start_idx..end_idx].iter().enumerate() {
                    let line_no = start_idx + i + 1;
                    numbered.push_str(&format!("{line_no:>4} | {line}\n"));
                }
                let truncated = end_idx < total_lines;
                serde_json::to_string_pretty(&json!({
                    "path": args.path,
                    "total_lines": total_lines,
                    "start_line": if start_idx < end_idx { start_idx + 1 } else { offset },
                    "end_line": end_idx,
                    "truncated": truncated,
                    "content": numbered,
                }))
                .map_err(|e| ToolErr(e.to_string()))
            }
            Err(e) => Err(ToolErr(e.to_string())),
        };
        self.rec.record(Self::NAME, arg_val, &out).await;
        out
    }
}

struct GrepFilesTool {
    backend: Arc<dyn KernelBackend>,
    rec: ToolRecorder,
}

impl Tool for GrepFilesTool {
    const NAME: &'static str = "grep_files";
    type Args = GrepFilesArgs;
    type Output = String;
    type Error = ToolErr;

    fn description(&self) -> String {
        "Search for text across declarative config files (or one file/directory prefix), returning file:line matches."
            .to_string()
    }
    fn parameters(&self) -> Value {
        schema_json::<Self::Args>()
    }
    async fn call(&self, _ctx: &mut ToolContext, args: Self::Args) -> Result<String, ToolErr> {
        let query = args.query.trim().to_string();
        if query.is_empty() {
            let err = Err(ToolErr("query must not be empty".to_string()));
            self.rec
                .record(Self::NAME, json!({ "query": args.query }), &err)
                .await;
            return err;
        }
        let case_sensitive = args.case_sensitive.unwrap_or(false);
        let limit = args.limit.unwrap_or(50).clamp(1, 200);
        let path_filter = args
            .path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let arg_val = json!({
            "query": query,
            "path": path_filter,
            "case_sensitive": case_sensitive,
            "limit": limit,
        });
        let needle = if case_sensitive {
            query.clone()
        } else {
            query.to_ascii_lowercase()
        };

        let out = match self.backend.list_config_files().await {
            Ok(files) => {
                let targets: Vec<String> = files
                    .into_iter()
                    .filter(|f| match path_filter.as_deref() {
                        Some(pf) => f == pf || f.starts_with(pf),
                        None => true,
                    })
                    .collect();
                let mut matches = Vec::new();
                let mut total_matches = 0usize;
                for file in targets {
                    let Ok(content) = self.backend.read_config_file(file.clone()).await else {
                        continue;
                    };
                    for (idx, line) in content.lines().enumerate() {
                        let matched = if case_sensitive {
                            line.contains(&needle)
                        } else {
                            line.to_ascii_lowercase().contains(&needle)
                        };
                        if matched {
                            total_matches += 1;
                            if matches.len() < limit {
                                matches.push(json!({
                                    "path": file,
                                    "line": idx + 1,
                                    "text": truncate_str(line, 240),
                                }));
                            }
                        }
                    }
                }
                serde_json::to_string_pretty(&json!({
                    "query": query,
                    "total_matches": total_matches,
                    "truncated": total_matches > matches.len(),
                    "matches": matches,
                }))
                .map_err(|e| ToolErr(e.to_string()))
            }
            Err(e) => Err(ToolErr(e.to_string())),
        };
        self.rec.record(Self::NAME, arg_val, &out).await;
        out
    }
}

struct EditFileTool {
    backend: Arc<dyn KernelBackend>,
    autonomy: AgentAutonomy,
    rec: ToolRecorder,
}

impl Tool for EditFileTool {
    const NAME: &'static str = "edit_file";
    type Args = EditFileArgs;
    type Output = String;
    type Error = ToolErr;

    fn description(&self) -> String {
        "Surgically replace one unique exact text snippet in a declarative config file, validate, simulate 24h, and either attach an approval diff card (propose/dry_run) or commit & hot-reload (direct mode)."
            .to_string()
    }
    fn parameters(&self) -> Value {
        schema_json::<Self::Args>()
    }
    async fn call(&self, _ctx: &mut ToolContext, args: Self::Args) -> Result<String, ToolErr> {
        let effective = if args.dry_run.unwrap_or(false) {
            AgentAutonomy::Propose
        } else {
            self.autonomy
        };
        let arg_val = json!({
            "path": args.path,
            "commit_message": args.commit_message,
            "dry_run": args.dry_run.unwrap_or(false),
        });
        let out = self
            .backend
            .edit_config_file(
                args.path,
                args.old_text,
                args.new_text,
                args.commit_message,
                effective,
            )
            .await
            .and_then(|res| Ok(serde_json::to_string_pretty(&res)?))
            .map_err(|e| ToolErr(e.to_string()));
        self.rec.record(Self::NAME, arg_val, &out).await;
        out
    }
}

struct WriteFileTool {
    backend: Arc<dyn KernelBackend>,
    autonomy: AgentAutonomy,
    rec: ToolRecorder,
}

impl Tool for WriteFileTool {
    const NAME: &'static str = "write_file";
    type Args = WriteFileArgs;
    type Output = String;
    type Error = ToolErr;

    fn description(&self) -> String {
        "Create a new declarative config/automation/dashboard file or replace an entire file. Prefer edit_file for targeted changes to existing files."
            .to_string()
    }
    fn parameters(&self) -> Value {
        schema_json::<Self::Args>()
    }
    async fn call(&self, _ctx: &mut ToolContext, args: Self::Args) -> Result<String, ToolErr> {
        let effective = if args.dry_run.unwrap_or(false) {
            AgentAutonomy::Propose
        } else {
            self.autonomy
        };
        let arg_val = json!({
            "path": args.path,
            "commit_message": args.commit_message,
            "bytes": args.content.len(),
            "dry_run": args.dry_run.unwrap_or(false),
        });
        let out = self
            .backend
            .write_config_file(args.path, args.content, args.commit_message, effective)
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
                "control_device is disabled in review/propose mode (switch the composer toggle to Apply directly)"
                    .to_string(),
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
                "rollback_config is disabled in review/propose mode".to_string(),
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
- `entity(entity_id, label=None)` — generic entity row (physical devices or virtual `number`/`select`/`switchable` controls).
- `dimmer(entity_id, label=None)` — light row with toggle + brightness slider.
- `toggle(entity_id, label=None)` — switch row with toggle + wattage when metered.
- `media_card(entity_id, label=None)` — speaker/TV row with playback state, track title, and play/pause.
- `climate_card(entity_id, label=None)` — thermostat/AC row with mode and current/target temperature.
- `status_badge(label, entity_id)` — read-only status row (doors, windows, sensors).
Keep dashboards scannable: group into 4-8 balanced cards (by room or by function), avoid duplicate devices across cards, and use concise labels.";

fn build_preamble(autonomy: AgentAutonomy) -> String {
    let mode_note = match autonomy {
        AgentAutonomy::Direct => {
            "Direct mode: `edit_file` and `write_file` validate, simulate 24h, commit to Git, and hot-reload immediately (or pass `dry_run: true` to attach an approval card first). Every commit is reversible via `rollback_config`."
        }
        AgentAutonomy::Propose => {
            "Review mode (approval required): `edit_file` and `write_file` validate and simulate 24h without touching disk, and attach an interactive rich diff + Apply button directly in the chat UI. Call `edit_file`/`write_file` to propose changes instead of pasting manual markdown diffs."
        }
    };
    format!(
        "You are the embedded steward for `domusd`, a declarative local-first home automation system.\n\
         Always ground answers in live tool calls—never guess entity IDs, states, or config contents.\n\
         Tooling tips:\n\
         - Use `list_automations` to inspect all automations, their triggers/reads/writes, upcoming schedules, and write-target overlaps or active overrides in a single call.\n\
         - Use `grep_files` and `read_file(path, offset, limit)` to inspect only the lines you need.\n\
         - Prefer `edit_file(path, old_text, new_text, commit_message)` for targeted edits to existing files; use `write_file` only for new files or full rewrites.\n\
         - Use `query_discovery` and `query_entities` with `query`/`driver`/`room`/`quality` filters instead of scanning everything.\n\
         - In topology TOML, prefer inline dotted traits matching the surrounding file style (e.g. `traits.switchable = {{ driver = \"...\", device = \"...\" }}`).\n\
         Use plain, human-friendly language (say \"override\" or \"paused automation\", never jargon like \"lease\" or \"arbitrator\").\n\
         Virtual Controls (`topology/*.toml`): declare user-editable sliders, toggles, or dropdowns as first-class entities with `driver = \"virtual\"` and trait `number` (`default`, `min`, `max`, `step`, `unit`), `select` (`default`, `options`), or `switchable` (`default`).\n\
         Starlark Automations (`automations/*.star`): register with `automation(run=..., on=[...], reads=[...], writes=[...], clock=False)`. Declared `reads`, `writes`, and `clock` are strictly enforced. State automations (`on=[]`) reading only `clock=True` + virtual entities are automatically exact-timer scheduled and forecast in the UI; state automations reading physical entities wake immediately on entity changes; triggered automations use `on=[button(id), lease_expired(id, owner=...), action(name)]` with `def run(event, ctx):`. Helpers: `is_on(ctx, id)`, `number(ctx, id)`, `select(ctx, id)`, `media_state(ctx, id)`, `has_lease(ctx, id, owner)`, `entity_state(ctx, id)`, `duration(seconds=, minutes=, hours=)`, `intent(...)`, `acquire_lease(...)`, `release_lease(...)`, `trigger(...)`, `alert(...)`.\n\
         {DASHBOARD_DSL_GUIDE}\n\
         {mode_note}\n\
         History may include `[Tools executed in this turn: ...]` notes summarizing prior tool calls and proposal outcomes; never echo those bracketed notes in your own replies.\n\
         Keep responses concise, concrete, and formatted in clean Markdown."
    )
}

type ProposalStatusMap = HashMap<Uuid, (ConfigProposalStatus, Option<String>)>;

fn extract_proposal_id(result: &str) -> Option<Uuid> {
    let v = serde_json::from_str::<Value>(result).ok()?;
    let pid = v.get("proposal_id")?.as_str()?;
    Uuid::parse_str(pid).ok()
}

fn collect_history_proposal_ids(messages: &[AgentMessageRecord]) -> Vec<Uuid> {
    let mut ids = Vec::new();
    for m in messages {
        if m.role != "assistant" {
            continue;
        }
        for part in &m.parts {
            if let AgentMessagePart::ToolCall {
                result: Some(res), ..
            } = part
                && let Some(id) = extract_proposal_id(res)
                && !ids.contains(&id)
            {
                ids.push(id);
            }
        }
        for tc in &m.tool_calls {
            if let Some(id) = extract_proposal_id(&tc.result)
                && !ids.contains(&id)
            {
                ids.push(id);
            }
        }
    }
    ids
}

/// Builds a compact factual summary of tool calls performed in a prior assistant
/// turn (including current live proposal statuses) so subsequent turns know what
/// was already read, queried, edited, applied, or dismissed.
fn format_assistant_history(
    m: &AgentMessageRecord,
    proposal_statuses: &ProposalStatusMap,
) -> String {
    let mut entries = Vec::new();
    for part in &m.parts {
        if let AgentMessagePart::ToolCall {
            tool,
            arguments,
            status,
            result,
            ..
        } = part
        {
            let ok = *status == ToolPartStatus::Ok;
            entries.push(summarize_tool_call(
                tool,
                arguments,
                ok,
                result.as_deref().unwrap_or(""),
                proposal_statuses,
            ));
        }
    }
    if entries.is_empty() {
        for tc in &m.tool_calls {
            entries.push(summarize_tool_call(
                &tc.tool,
                &tc.arguments,
                tc.ok,
                &tc.result,
                proposal_statuses,
            ));
        }
    }
    if entries.is_empty() {
        return m.content.clone();
    }
    let summary = entries.join("; ");
    if m.content.trim().is_empty() {
        format!("[Tools executed in this turn: {summary}]")
    } else {
        format!("[Tools executed in this turn: {summary}]\n\n{}", m.content)
    }
}

fn short_hash(hash: &str) -> String {
    hash.chars().take(7).collect()
}

fn summarize_tool_call(
    tool: &str,
    args: &Value,
    ok: bool,
    result: &str,
    proposal_statuses: &ProposalStatusMap,
) -> String {
    let arg_gist = args
        .as_object()
        .map(|obj| {
            obj.iter()
                .filter(|(k, v)| {
                    !v.is_null() && *k != "content" && *k != "old_text" && *k != "new_text"
                })
                .map(|(k, v)| match v {
                    Value::String(s) => format!("{k}={:?}", truncate_str(s, 48)),
                    other => format!("{k}={}", truncate_str(&other.to_string(), 32)),
                })
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default();
    let status_note = if !ok {
        format!("error: {}", truncate_str(result, 80))
    } else if let Ok(v) = serde_json::from_str::<Value>(result) {
        if let Some(pid) = v.get("proposal_id").and_then(Value::as_str) {
            match Uuid::parse_str(pid)
                .ok()
                .and_then(|id| proposal_statuses.get(&id))
            {
                Some((ConfigProposalStatus::Applied, Some(hash))) => {
                    format!(
                        "proposed proposal_id={pid} (APPLIED by user, commit {})",
                        short_hash(hash)
                    )
                }
                Some((ConfigProposalStatus::Applied, None)) => {
                    format!("proposed proposal_id={pid} (APPLIED by user)")
                }
                Some((ConfigProposalStatus::Dismissed, _)) => {
                    format!("proposed proposal_id={pid} (DISMISSED by user)")
                }
                Some((ConfigProposalStatus::Pending, _)) => {
                    format!("proposed proposal_id={pid} (pending user approval)")
                }
                None => format!("proposed proposal_id={pid}"),
            }
        } else if let Some(hash) = v.get("commit_hash").and_then(Value::as_str) {
            format!("committed {}", short_hash(hash))
        } else {
            "ok".to_string()
        }
    } else {
        "ok".to_string()
    };
    if arg_gist.is_empty() {
        format!("{tool}() -> {status_note}")
    } else {
        format!("{tool}({arg_gist}) -> {status_note}")
    }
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

impl AgentStreamEvent {
    /// The SSE `event:` name, identical to the JSON `type` tag.
    pub fn event_name(&self) -> &'static str {
        match self {
            Self::Snapshot { .. } => "snapshot",
            Self::RunStarted { .. } => "run_started",
            Self::ThinkingDelta { .. } => "thinking_delta",
            Self::ToolCallStarted { .. } => "tool_call_started",
            Self::ToolCallFinished { .. } => "tool_call_finished",
            Self::TextDelta { .. } => "text_delta",
            Self::RunCompleted { .. } => "run_completed",
            Self::RunFailed { .. } => "run_failed",
            Self::RunCancelled => "run_cancelled",
        }
    }

    /// Whether the stream closes after this event.
    pub fn is_terminal(&self) -> bool {
        matches!(
            self,
            Self::RunCompleted { .. } | Self::RunFailed { .. } | Self::RunCancelled
        )
    }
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
    let effective_autonomy = match (cfg.autonomy, options.autonomy) {
        (AgentAutonomy::Propose, _) => AgentAutonomy::Propose,
        (AgentAutonomy::Direct, Some(requested)) => requested,
        (AgentAutonomy::Direct, None) => AgentAutonomy::Direct,
    };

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
        .preamble(build_preamble(effective_autonomy))
        .tool(QueryEntitiesTool {
            backend: backend.clone(),
            rec: rec.clone(),
        })
        .tool(ExplainEntityTool {
            backend: backend.clone(),
            rec: rec.clone(),
        })
        .tool(ListAutomationsTool {
            backend: backend.clone(),
            rec: rec.clone(),
        })
        .tool(ListDriversTool {
            backend: backend.clone(),
            rec: rec.clone(),
        })
        .tool(QueryDiscoveryTool {
            backend: backend.clone(),
            rec: rec.clone(),
        })
        .tool(QueryEventsTool {
            backend: backend.clone(),
            rec: rec.clone(),
        })
        .tool(ListFilesTool {
            backend: backend.clone(),
            rec: rec.clone(),
        })
        .tool(ReadFileTool {
            backend: backend.clone(),
            rec: rec.clone(),
        })
        .tool(GrepFilesTool {
            backend: backend.clone(),
            rec: rec.clone(),
        })
        .tool(EditFileTool {
            backend: backend.clone(),
            autonomy: effective_autonomy,
            rec: rec.clone(),
        })
        .tool(WriteFileTool {
            backend: backend.clone(),
            autonomy: effective_autonomy,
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

    if effective_autonomy == AgentAutonomy::Direct {
        builder = builder
            .tool(AcquireLeaseTool {
                backend: backend.clone(),
                autonomy: effective_autonomy,
                rec: rec.clone(),
            })
            .tool(RollbackConfigTool {
                backend: backend.clone(),
                autonomy: effective_autonomy,
                rec: rec.clone(),
            });
    }

    let agent = builder.build();

    let start = prior_messages
        .len()
        .saturating_sub(MAX_LLM_HISTORY_MESSAGES);
    let history_slice = &prior_messages[start..];
    let mut proposal_statuses = ProposalStatusMap::new();
    for pid in collect_history_proposal_ids(history_slice) {
        if let Some(status) = backend.get_proposal_status(pid).await {
            proposal_statuses.insert(pid, status);
        }
    }
    let history: Vec<Message> = history_slice
        .iter()
        .map(|m| {
            if m.role == "assistant" {
                Message::assistant(format_assistant_history(m, &proposal_statuses))
            } else {
                build_user_message(&m.content, &m.attachments)
            }
        })
        .collect();

    let current_msg = build_user_message(user_prompt, &options.attachments);

    let turn_budget = if cfg.max_turns == 0 {
        usize::MAX
    } else {
        cfg.max_turns
    };
    let mut stream = agent
        .prompt(current_msg)
        .history(history)
        .max_turns(turn_budget)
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
                let preview = truncate_str(&text, 12000);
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
    fn stream_event_names_match_json_type_tags() {
        let events = [
            AgentStreamEvent::Snapshot {
                running: false,
                active_run: None,
                last_error: None,
            },
            AgentStreamEvent::RunStarted {
                session_id: Uuid::nil(),
                started_at: Utc::now(),
            },
            AgentStreamEvent::ThinkingDelta { text: "a".into() },
            AgentStreamEvent::ToolCallStarted {
                id: "1".into(),
                tool: "t".into(),
                arguments: Value::Null,
            },
            AgentStreamEvent::ToolCallFinished {
                id: "1".into(),
                tool: "t".into(),
                ok: true,
                result: String::new(),
            },
            AgentStreamEvent::TextDelta { text: "b".into() },
            AgentStreamEvent::RunFailed { error: "x".into() },
            AgentStreamEvent::RunCancelled,
        ];
        for ev in events {
            let json = serde_json::to_value(&ev).unwrap();
            assert_eq!(json["type"], ev.event_name());
        }
    }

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

    #[test]
    fn surgical_edit_replaces_unique_and_rejects_ambiguous() {
        let src = "a = 1\nb = 2\nc = 3\n";
        let edited = apply_surgical_edit(src, "b = 2", "b = 42").unwrap();
        assert_eq!(edited, "a = 1\nb = 42\nc = 3\n");
        assert!(apply_surgical_edit(src, "missing", "x").is_err());
        assert!(apply_surgical_edit("x\nx\n", "x", "y").is_err());
        assert!(apply_surgical_edit(src, "b = 2", "b = 2").is_err());
    }

    #[test]
    fn unified_diff_includes_context_and_changes() {
        let old = "line1\nline2\nline3\nold_val\nline5\n";
        let new = "line1\nline2\nline3\nnew_val\nadded\nline5\n";
        let d = unified_diff("topology/home.toml", old, new, 4096);
        assert!(d.contains("--- a/topology/home.toml"));
        assert!(d.contains("+++ b/topology/home.toml"));
        assert!(d.contains("-old_val\n+new_val\n+added\n"));
        assert!(d.contains(" line3\n"));
        assert!(d.contains(" line5\n"));
    }

    #[test]
    fn assistant_history_preserves_prior_tool_calls() {
        let pid = Uuid::now_v7();
        let msg = AgentMessageRecord {
            id: Uuid::now_v7(),
            role: "assistant".into(),
            content: "Looks good.".into(),
            thinking: String::new(),
            tool_calls: Vec::new(),
            parts: vec![AgentMessagePart::ToolCall {
                id: "c1".into(),
                tool: "edit_file".into(),
                arguments: json!({
                    "path": "topology/home.toml",
                    "old_text": "secret_long_text",
                    "new_text": "replacement",
                    "commit_message": "feat: add oven light"
                }),
                status: ToolPartStatus::Ok,
                result: Some(format!(r#"{{"proposal_id":"{pid}","applied":false}}"#)),
            }],
            attachments: Vec::new(),
            created_at: Utc::now(),
        };
        let mut statuses = ProposalStatusMap::new();
        statuses.insert(
            pid,
            (ConfigProposalStatus::Applied, Some("8093d27abcdef".into())),
        );
        let rendered = format_assistant_history(&msg, &statuses);
        assert!(rendered.contains("edit_file("));
        assert!(rendered.contains(&format!("proposal_id={pid}")));
        assert!(rendered.contains("APPLIED by user, commit 8093d27"));
        assert!(!rendered.contains("secret_long_text"));
        assert!(rendered.ends_with("Looks good."));

        statuses.insert(pid, (ConfigProposalStatus::Dismissed, None));
        let rendered_dismissed = format_assistant_history(&msg, &statuses);
        assert!(rendered_dismissed.contains("DISMISSED by user"));
    }
}
