use std::collections::BTreeMap;
use std::net::SocketAddr;

use axum::Json;
use axum::extract::connect_info::ConnectInfo;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Extension, Path, Query, State};
use axum::http::{HeaderMap, header};
use axum::response::{IntoResponse, Response};
use chrono::Utc;
use domus_core::{LeasePriority, TemperatureUnit, TraitValue};
use serde::{Deserialize, Serialize};

use super::auth::AuthPrincipal;
use super::error::{ApiError, ApiResult};
use crate::runtime::{ActionInvokeResult, CommandFailure, KernelRuntime, MutationOutcome};

const MAX_LSP_WS_BYTES: usize = 768 * 1024;

/// Wire-contract version served under `/api/v1`. Breaking changes are allowed
/// during the v0 epoch; this becomes additive-only at v1.0.
pub const API_VERSION: u32 = 1;

#[derive(Serialize)]
pub struct HealthResponse {
    status: &'static str,
    version: &'static str,
    api_version: u32,
    /// Oldest client version this server supports; `None` while unenforced (v0).
    min_client_version: Option<&'static str>,
    home_name: String,
    temperature_unit: TemperatureUnit,
    git_mode: domus_core::GitMode,
    uptime_seconds: u64,
    entities_count: usize,
    automations_count: usize,
    dashboards_count: usize,
}

#[derive(Deserialize)]
pub struct AcquireLeaseRequest {
    owner: String,
    priority: LeasePriority,
    desired: TraitValue,
    reason: String,
    ttl_seconds: Option<i64>,
}

#[derive(Serialize)]
pub struct MutationResponse {
    events_recorded: usize,
    commands_emitted: usize,
    trace_id: String,
    command_failures: Vec<CommandFailure>,
}

impl From<MutationOutcome> for MutationResponse {
    fn from(outcome: MutationOutcome) -> Self {
        Self {
            events_recorded: outcome.events_recorded,
            commands_emitted: outcome.commands_emitted,
            trace_id: outcome.trace_id.to_string(),
            command_failures: outcome.command_failures,
        }
    }
}

#[derive(Deserialize)]
pub struct ListQuery {
    entity_id: Option<String>,
    limit: Option<i64>,
}

pub async fn prometheus_metrics(State(rt): State<KernelRuntime>) -> String {
    rt.prometheus.render()
}

pub async fn get_health(State(rt): State<KernelRuntime>) -> Json<HealthResponse> {
    let st = rt.state.read().await;
    Json(HealthResponse {
        status: "ok",
        version: env!("CARGO_PKG_VERSION"),
        api_version: API_VERSION,
        min_client_version: None,
        home_name: st.config.name.clone(),
        temperature_unit: st.config.temperature_unit,
        git_mode: st.config.git_mode,
        uptime_seconds: rt.started_at.elapsed().as_secs(),
        entities_count: st.config.entities.len(),
        automations_count: st.config.automations.len(),
        dashboards_count: st.config.dashboards.len(),
    })
}

pub async fn get_matter_status(State(rt): State<KernelRuntime>) -> impl IntoResponse {
    Json(rt.matter.status().await)
}

pub async fn open_matter_commissioning_window(
    State(rt): State<KernelRuntime>,
) -> ApiResult<impl IntoResponse> {
    let status = rt
        .matter
        .open_commissioning_window()
        .await
        .map_err(|err| ApiError::bad_request(err.to_string()))?;
    Ok(Json(status))
}

pub async fn list_entities(State(rt): State<KernelRuntime>) -> impl IntoResponse {
    let st = rt.state.read().await;
    let entities = st.entity_views(Utc::now());
    let rooms: std::collections::BTreeMap<String, String> = st
        .config
        .rooms
        .iter()
        .map(|(k, r)| (k.clone(), r.name.clone()))
        .collect();
    let temperature_unit = st.config.temperature_unit;
    Json(serde_json::json!({
        "entities": entities,
        "rooms": rooms,
        "temperature_unit": temperature_unit,
    }))
}

pub async fn get_entity(
    State(rt): State<KernelRuntime>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    let st = rt.state.read().await;
    let entity = st
        .entity_views(Utc::now())
        .into_iter()
        .find(|e| e.id == id)
        .ok_or_else(|| ApiError::not_found(format!("unknown entity '{id}'")))?;
    Ok(Json(entity))
}

pub async fn explain_entity(
    State(rt): State<KernelRuntime>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    let report = rt
        .explain_entity(&id)
        .await
        .ok_or_else(|| ApiError::not_found(format!("unknown entity '{id}'")))?;
    Ok(Json(report))
}

pub async fn acquire_lease(
    State(rt): State<KernelRuntime>,
    Path(id): Path<String>,
    Json(req): Json<AcquireLeaseRequest>,
) -> ApiResult<Json<MutationResponse>> {
    let outcome = rt
        .acquire_lease_api(
            &id,
            req.owner,
            req.priority,
            req.desired,
            req.reason,
            req.ttl_seconds,
        )
        .await
        .map_err(|err| ApiError::bad_request(err.to_string()))?;
    Ok(Json(outcome.into()))
}

pub async fn release_lease(
    State(rt): State<KernelRuntime>,
    Path((id, owner)): Path<(String, String)>,
) -> ApiResult<Json<MutationResponse>> {
    let outcome = rt
        .release_lease_api(&id, &owner)
        .await
        .map_err(|err| ApiError::internal(err.to_string()))?;
    Ok(Json(outcome.into()))
}

#[derive(Deserialize, Default)]
pub struct InvokeActionRequest {
    #[serde(default)]
    args: BTreeMap<String, serde_json::Value>,
}

pub async fn activate_scene(
    State(rt): State<KernelRuntime>,
    Path(id): Path<String>,
) -> ApiResult<Json<MutationResponse>> {
    let outcome = rt
        .activate_scene_api(&id)
        .await
        .map_err(|err| ApiError::not_found(err.to_string()))?;
    Ok(Json(outcome.into()))
}

pub async fn invoke_action(
    State(rt): State<KernelRuntime>,
    Path(action): Path<String>,
    body: Option<Json<InvokeActionRequest>>,
) -> ApiResult<Json<ActionInvokeResult>> {
    let args = body.map(|Json(req)| req.args).unwrap_or_default();
    let res = rt
        .invoke_action_api(&action, args)
        .await
        .map_err(|err| ApiError::bad_request(err.to_string()))?;
    match res {
        Some(outcome) => Ok(Json(outcome)),
        None => Err(ApiError::not_found(format!(
            "no automation handles action '{action}'"
        ))),
    }
}

pub async fn list_dashboards(State(rt): State<KernelRuntime>) -> impl IntoResponse {
    let dashboards = rt.evaluate_dashboards().await;
    Json(serde_json::json!({ "dashboards": dashboards }))
}

#[derive(Deserialize)]
pub struct SetAutomationEnabledRequest {
    enabled: bool,
}

pub async fn list_automations(State(rt): State<KernelRuntime>) -> impl IntoResponse {
    let st = rt.state.read().await;
    let automations: Vec<serde_json::Value> = st
        .config
        .automations
        .iter()
        .map(|a| {
            let state = st.automation_states.get(&a.name);
            let enabled = state.map(|s| s.enabled).unwrap_or(true);
            let manifest = st
                .automation_manifests
                .get(&a.name)
                .cloned()
                .unwrap_or_default();
            let scheduled = manifest.is_deterministic_schedule(&st.config);
            let upcoming = if enabled {
                st.schedule_plans
                    .get(&a.name)
                    .map(|p| p.upcoming.as_slice())
                    .unwrap_or(&[])
            } else {
                &[]
            };
            serde_json::json!({
                "name": a.name,
                "path": a.path,
                "source": a.source,
                "enabled": enabled,
                "scheduled": scheduled,
                "clock": manifest.clock,
                "on": manifest.on,
                "reads": manifest.reads,
                "writes": manifest.writes,
                "upcoming": upcoming,
                "updated_at": state.map(|s| s.updated_at),
                "updated_by": state.map(|s| s.updated_by.clone()),
            })
        })
        .collect();
    Json(serde_json::json!({ "automations": automations }))
}

pub async fn set_automation_enabled(
    State(rt): State<KernelRuntime>,
    Extension(principal): Extension<AuthPrincipal>,
    Path(name): Path<String>,
    Json(req): Json<SetAutomationEnabledRequest>,
) -> ApiResult<impl IntoResponse> {
    let updated = rt
        .set_automation_enabled_api(&name, req.enabled, principal.username)
        .await
        .map_err(|err| ApiError::internal(err.to_string()))?;
    match updated {
        Some(state) => Ok(Json(serde_json::json!({
            "name": name,
            "enabled": state.enabled,
            "updated_at": state.updated_at,
            "updated_by": state.updated_by,
        }))),
        None => Err(ApiError::not_found(format!("unknown automation '{name}'"))),
    }
}

pub async fn list_drivers(State(rt): State<KernelRuntime>) -> impl IntoResponse {
    let st = rt.state.read().await;
    let drivers: Vec<serde_json::Value> = st
        .drivers
        .values()
        .map(|d| {
            serde_json::json!({
                "driver": d.driver,
                "status": d.status,
                "message": d.message,
                "last_seen": d.last_seen,
            })
        })
        .collect();
    Json(serde_json::json!({ "drivers": drivers }))
}

pub async fn list_events(
    State(rt): State<KernelRuntime>,
    Query(q): Query<ListQuery>,
) -> ApiResult<impl IntoResponse> {
    let limit = q.limit.unwrap_or(100).clamp(1, 1000);
    let events = rt
        .store
        .list_events(q.entity_id.as_deref(), None, limit)
        .await?;
    Ok(Json(serde_json::json!({ "events": events })))
}

pub async fn list_traces(
    State(rt): State<KernelRuntime>,
    Query(q): Query<ListQuery>,
) -> ApiResult<impl IntoResponse> {
    let limit = q.limit.unwrap_or(100).clamp(1, 500);
    let spans = rt.store.list_traces(q.entity_id.as_deref(), limit).await?;
    Ok(Json(serde_json::json!({ "spans": spans })))
}

pub async fn query_metrics(
    State(rt): State<KernelRuntime>,
    Path((entity_id, metric_name)): Path<(String, String)>,
    Query(q): Query<ListQuery>,
) -> ApiResult<impl IntoResponse> {
    let limit = q.limit.unwrap_or(200).clamp(1, 2000);
    let points = rt
        .store
        .query_metrics(&entity_id, &metric_name, limit)
        .await?;
    Ok(Json(serde_json::json!({ "points": points })))
}

fn normalize_host_port(scheme: &str, authority: &str) -> String {
    let lower = authority.trim().to_ascii_lowercase();
    if scheme == "https" {
        lower.strip_suffix(":443").unwrap_or(&lower).to_string()
    } else if scheme == "http" {
        lower.strip_suffix(":80").unwrap_or(&lower).to_string()
    } else {
        lower
    }
}

fn same_origin_ws_ok(headers: &HeaderMap, peer: Option<SocketAddr>, rt: &KernelRuntime) -> bool {
    let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) else {
        return true;
    };
    let (origin_scheme, origin_rest) = if let Some(rest) = origin.strip_prefix("https://") {
        ("https", rest)
    } else if let Some(rest) = origin.strip_prefix("http://") {
        ("http", rest)
    } else {
        return false;
    };
    let origin_authority = origin_rest.split('/').next().unwrap_or("");
    let from_trusted_proxy = peer.is_some_and(|addr| rt.trusted_proxies.contains(&addr.ip()));

    let req_host = if from_trusted_proxy {
        headers
            .get("x-forwarded-host")
            .or_else(|| headers.get(header::HOST))
    } else {
        headers.get(header::HOST)
    }
    .and_then(|v| v.to_str().ok())
    .map(|h| h.split(',').next().unwrap_or("").trim())
    .unwrap_or("");

    let req_scheme = if from_trusted_proxy {
        headers
            .get("x-forwarded-proto")
            .and_then(|v| v.to_str().ok())
            .map(|p| {
                p.split(',')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .to_ascii_lowercase()
            })
    } else {
        None
    };

    if let Some(expected_scheme) = req_scheme.as_deref()
        && expected_scheme != origin_scheme
    {
        return false;
    }

    !req_host.is_empty()
        && normalize_host_port(origin_scheme, origin_authority)
            == normalize_host_port(origin_scheme, req_host)
}

pub async fn ws_handler(
    ws: WebSocketUpgrade,
    headers: HeaderMap,
    extensions: axum::http::Extensions,
    State(rt): State<KernelRuntime>,
) -> ApiResult<Response> {
    let peer = extensions.get::<ConnectInfo<SocketAddr>>().map(|c| c.0);
    if !same_origin_ws_ok(&headers, peer, &rt) {
        return Err(ApiError::forbidden("cross-origin WebSocket rejected"));
    }
    Ok(ws
        .max_message_size(64 * 1024)
        .max_frame_size(64 * 1024)
        .on_upgrade(move |socket| handle_ws(socket, rt)))
}

pub async fn lsp_ws_handler(
    ws: WebSocketUpgrade,
    headers: HeaderMap,
    extensions: axum::http::Extensions,
    State(rt): State<KernelRuntime>,
) -> ApiResult<Response> {
    let peer = extensions.get::<ConnectInfo<SocketAddr>>().map(|c| c.0);
    if !same_origin_ws_ok(&headers, peer, &rt) {
        return Err(ApiError::forbidden("cross-origin WebSocket rejected"));
    }
    Ok(ws
        .max_message_size(MAX_LSP_WS_BYTES)
        .max_frame_size(MAX_LSP_WS_BYTES)
        .on_upgrade(move |socket| crate::lsp::handle_lsp_ws(socket, rt)))
}

async fn handle_ws(mut socket: WebSocket, rt: KernelRuntime) {
    let mut rx = rt.events_tx.subscribe();
    loop {
        tokio::select! {
            event = rx.recv() => {
                let Ok(event) = event else { break };
                if let Ok(text) = serde_json::to_string(&event)
                    && socket.send(Message::Text(text.into())).await.is_err()
                {
                    break;
                }
            }
            // Reading lets axum answer client pings and close frames.
            msg = socket.recv() => match msg {
                Some(Ok(Message::Close(_))) => {
                    // Send the queued close reply before dropping the socket.
                    let _ = futures_util::SinkExt::flush(&mut socket).await;
                    break;
                }
                Some(Err(_)) | None => break,
                Some(Ok(_)) => {}
            },
        }
    }
}
