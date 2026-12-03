use std::net::SocketAddr;
use std::path::PathBuf;

use axum::extract::connect_info::ConnectInfo;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use chrono::Utc;
use domus_core::{LeasePriority, TraitValue};
use serde::{Deserialize, Serialize};
use tower_http::cors::CorsLayer;
use tower_http::services::{ServeDir, ServeFile};
use tower_http::trace::TraceLayer;

use crate::runtime::KernelRuntime;

#[derive(Serialize)]
struct HealthResponse {
    status: &'static str,
    version: &'static str,
    home_name: String,
    git_mode: domus_core::GitMode,
    uptime_seconds: u64,
    entities_count: usize,
    automations_count: usize,
    dashboards_count: usize,
}

#[derive(Deserialize)]
struct AcquireLeaseRequest {
    owner: String,
    priority: LeasePriority,
    desired: TraitValue,
    reason: String,
    ttl_seconds: Option<i64>,
}

#[derive(Serialize)]
struct MutationResponse {
    events_recorded: usize,
    commands_emitted: usize,
    trace_id: String,
}

#[derive(Deserialize)]
struct ListQuery {
    entity_id: Option<String>,
    limit: Option<i64>,
}

pub fn build_router(runtime: KernelRuntime, web_dir: Option<PathBuf>) -> Router {
    let protected_api = Router::new()
        .route("/entities", get(list_entities))
        .route("/entities/{id}", get(get_entity))
        .route("/entities/{id}/explain", get(explain_entity))
        .route("/entities/{id}/leases", post(acquire_lease))
        .route("/entities/{id}/leases/{owner}", delete(release_lease))
        .route("/scenes/{id}/activate", post(activate_scene))
        .route("/dashboards", get(list_dashboards))
        .route("/discovery", get(list_discovery))
        .route("/drivers", get(list_drivers))
        .route("/events", get(list_events))
        .route("/traces", get(list_traces))
        .route("/metrics/{entity_id}/{metric_name}", get(query_metrics))
        .route("/config/history", get(config_history))
        .route("/config/reload", post(reload_config))
        .route("/ws", get(ws_handler))
        .layer(middleware::from_fn_with_state(
            runtime.clone(),
            auth_middleware,
        ));

    // Health endpoint lives outside auth middleware for OCI/systemd probes.
    let api = Router::new()
        .route("/health", get(get_health))
        .merge(protected_api);

    let mut app = Router::new()
        .nest("/api/v1", api)
        .route("/metrics", get(prometheus_metrics))
        .layer(TraceLayer::new_for_http())
        .layer(CorsLayer::permissive())
        .with_state(runtime);

    if let Some(dir) = web_dir
        && dir.is_dir()
    {
        let index = dir.join("index.html");
        let service = ServeDir::new(&dir).not_found_service(ServeFile::new(index));
        app = app.fallback_service(service);
    }

    app
}

async fn auth_middleware(
    State(rt): State<KernelRuntime>,
    headers: HeaderMap,
    request: Request,
    next: Next,
) -> Response {
    if let Some(expected) = &rt.api_token {
        let bearer_ok = headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .is_some_and(|tok| tok == expected);

        let proxy_ok = request
            .extensions()
            .get::<ConnectInfo<SocketAddr>>()
            .is_some_and(|ci| rt.trusted_proxies.contains(&ci.0.ip()))
            && headers
                .get("remote-user")
                .and_then(|v| v.to_str().ok())
                .is_some_and(|u| !u.trim().is_empty());

        if !bearer_ok && !proxy_ok {
            return (
                StatusCode::UNAUTHORIZED,
                Json(serde_json::json!({ "error": "unauthorized" })),
            )
                .into_response();
        }
    }
    next.run(request).await
}

async fn prometheus_metrics(State(rt): State<KernelRuntime>) -> String {
    rt.prometheus.render()
}

async fn get_health(State(rt): State<KernelRuntime>) -> Json<HealthResponse> {
    let st = rt.state.read().await;
    Json(HealthResponse {
        status: "ok",
        version: env!("CARGO_PKG_VERSION"),
        home_name: st.config.name.clone(),
        git_mode: st.config.git_mode,
        uptime_seconds: rt.started_at.elapsed().as_secs(),
        entities_count: st.config.entities.len(),
        automations_count: st.config.automations.len(),
        dashboards_count: st.config.dashboards.len(),
    })
}

async fn list_entities(State(rt): State<KernelRuntime>) -> impl IntoResponse {
    let st = rt.state.read().await;
    let entities = st.entity_views(Utc::now());
    let rooms: std::collections::BTreeMap<String, String> = st
        .config
        .rooms
        .iter()
        .map(|(k, r)| (k.clone(), r.name.clone()))
        .collect();
    Json(serde_json::json!({ "entities": entities, "rooms": rooms }))
}

async fn get_entity(State(rt): State<KernelRuntime>, Path(id): Path<String>) -> Response {
    let st = rt.state.read().await;
    let now = Utc::now();
    match st.entity_views(now).into_iter().find(|e| e.id == id) {
        Some(entity) => Json(entity).into_response(),
        None => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": format!("unknown entity '{id}'") })),
        )
            .into_response(),
    }
}

async fn explain_entity(State(rt): State<KernelRuntime>, Path(id): Path<String>) -> Response {
    match rt.explain_entity(&id).await {
        Some(report) => Json(report).into_response(),
        None => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": format!("unknown entity '{id}'") })),
        )
            .into_response(),
    }
}

async fn acquire_lease(
    State(rt): State<KernelRuntime>,
    Path(id): Path<String>,
    Json(req): Json<AcquireLeaseRequest>,
) -> Response {
    match rt
        .acquire_lease_api(
            &id,
            req.owner,
            req.priority,
            req.desired,
            req.reason,
            req.ttl_seconds,
        )
        .await
    {
        Ok((events_recorded, commands_emitted, trace_id)) => Json(MutationResponse {
            events_recorded,
            commands_emitted,
            trace_id: trace_id.to_string(),
        })
        .into_response(),
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

async fn release_lease(
    State(rt): State<KernelRuntime>,
    Path((id, owner)): Path<(String, String)>,
) -> Response {
    match rt.release_lease_api(&id, &owner).await {
        Ok((events_recorded, commands_emitted, trace_id)) => Json(MutationResponse {
            events_recorded,
            commands_emitted,
            trace_id: trace_id.to_string(),
        })
        .into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

async fn activate_scene(State(rt): State<KernelRuntime>, Path(id): Path<String>) -> Response {
    match rt.activate_scene_api(&id).await {
        Ok((events_recorded, commands_emitted, trace_id)) => Json(MutationResponse {
            events_recorded,
            commands_emitted,
            trace_id: trace_id.to_string(),
        })
        .into_response(),
        Err(err) => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

async fn list_dashboards(State(rt): State<KernelRuntime>) -> impl IntoResponse {
    let dashboards = rt.evaluate_dashboards().await;
    Json(serde_json::json!({ "dashboards": dashboards }))
}

async fn list_discovery(State(rt): State<KernelRuntime>) -> impl IntoResponse {
    let devices = rt.list_discovery().await;
    Json(serde_json::json!({ "devices": devices }))
}

async fn list_drivers(State(rt): State<KernelRuntime>) -> impl IntoResponse {
    let drivers = rt.list_drivers().await;
    Json(serde_json::json!({ "drivers": drivers }))
}

async fn list_events(State(rt): State<KernelRuntime>, Query(q): Query<ListQuery>) -> Response {
    let limit = q.limit.unwrap_or(100).clamp(1, 1000);
    match rt
        .store
        .list_events(q.entity_id.as_deref(), None, limit)
        .await
    {
        Ok(events) => Json(serde_json::json!({ "events": events })).into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

async fn list_traces(State(rt): State<KernelRuntime>, Query(q): Query<ListQuery>) -> Response {
    let limit = q.limit.unwrap_or(100).clamp(1, 500);
    match rt.store.list_traces(q.entity_id.as_deref(), limit).await {
        Ok(spans) => Json(serde_json::json!({ "spans": spans })).into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

async fn query_metrics(
    State(rt): State<KernelRuntime>,
    Path((entity_id, metric_name)): Path<(String, String)>,
    Query(q): Query<ListQuery>,
) -> Response {
    let limit = q.limit.unwrap_or(200).clamp(1, 2000);
    match rt
        .store
        .query_metrics(&entity_id, &metric_name, limit)
        .await
    {
        Ok(points) => Json(serde_json::json!({ "points": points })).into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

async fn config_history(State(rt): State<KernelRuntime>) -> impl IntoResponse {
    Json(rt.config_history().await)
}

async fn reload_config(State(rt): State<KernelRuntime>) -> Response {
    match rt.reload_config().await {
        Ok(()) => get_health(State(rt)).await.into_response(),
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

async fn ws_handler(ws: WebSocketUpgrade, State(rt): State<KernelRuntime>) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_ws(socket, rt))
}

async fn handle_ws(mut socket: WebSocket, rt: KernelRuntime) {
    let mut rx = rt.events_tx.subscribe();
    while let Ok(event) = rx.recv().await {
        if let Ok(text) = serde_json::to_string(&event)
            && socket.send(Message::Text(text.into())).await.is_err()
        {
            break;
        }
    }
}
