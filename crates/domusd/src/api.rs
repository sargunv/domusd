use std::convert::Infallible;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

use axum::extract::connect_info::ConnectInfo;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use chrono::Utc;
use domus_agent::{AgentAutonomy, AgentStreamEvent, KernelBackend, TRIAGE_PROMPT};
use domus_core::{LeasePriority, TraitValue};
use futures_util::stream;
use serde::{Deserialize, Serialize};
use tower_http::services::{ServeDir, ServeFile};
use tower_http::trace::TraceLayer;
use uuid::Uuid;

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
        .route("/config/rollback", post(rollback_config))
        .route("/agent/status", get(get_agent_status))
        .route(
            "/agent/sessions",
            get(list_agent_sessions).post(create_agent_session),
        )
        .route("/agent/sessions/{id}", get(get_agent_session))
        .route("/agent/sessions/{id}/messages", post(send_agent_message))
        .route("/agent/sessions/{id}/cancel", post(cancel_agent_run))
        .route("/agent/sessions/{id}/stream", get(stream_agent_session))
        .route("/agent/triage", post(run_agent_triage))
        .route("/matter/status", get(get_matter_status))
        .route("/ws", get(ws_handler))
        .layer(middleware::from_fn_with_state(
            runtime.clone(),
            auth_middleware,
        ));

    // Health and OIDC auth routes live outside auth middleware.
    let api = Router::new()
        .route("/health", get(get_health))
        .route("/auth/status", get(get_auth_status))
        .route("/auth/oidc/login", get(oidc_login))
        .route("/auth/oidc/callback", get(oidc_callback))
        .route("/auth/logout", get(auth_logout).post(auth_logout))
        .merge(protected_api);

    let mut app = Router::new()
        .nest("/api/v1", api)
        .route("/metrics", get(prometheus_metrics))
        .layer(TraceLayer::new_for_http())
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
    if rt.api_token.is_some() || rt.oidc.is_some() || !rt.trusted_proxies.is_empty() {
        let bearer_ok = rt.api_token.as_ref().is_some_and(|expected| {
            headers
                .get(header::AUTHORIZATION)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.strip_prefix("Bearer "))
                .is_some_and(|tok| tok == expected)
        });

        let proxy_ok = request
            .extensions()
            .get::<ConnectInfo<SocketAddr>>()
            .is_some_and(|ci| rt.trusted_proxies.contains(&ci.0.ip()))
            && headers
                .get("remote-user")
                .and_then(|v| v.to_str().ok())
                .is_some_and(|u| !u.trim().is_empty());

        let oidc_ok = rt
            .oidc
            .as_ref()
            .is_some_and(|o| o.verify_session_headers(&headers).is_some());

        if !bearer_ok && !proxy_ok && !oidc_ok {
            return (
                StatusCode::UNAUTHORIZED,
                Json(serde_json::json!({ "error": "unauthorized" })),
            )
                .into_response();
        }
    }
    next.run(request).await
}

#[derive(Deserialize)]
struct OidcCallbackQuery {
    code: String,
    state: String,
}

async fn get_auth_status(State(rt): State<KernelRuntime>, headers: HeaderMap) -> impl IntoResponse {
    let oidc_enabled = rt.oidc.is_some();
    let user = rt
        .oidc
        .as_ref()
        .and_then(|o| o.verify_session_headers(&headers));
    Json(serde_json::json!({
        "oidc_enabled": oidc_enabled,
        "authenticated": user.is_some(),
        "user": user,
        "login_url": if oidc_enabled { Some("/api/v1/auth/oidc/login") } else { None },
        "logout_url": if oidc_enabled { Some("/api/v1/auth/logout") } else { None },
    }))
}

async fn oidc_login(State(rt): State<KernelRuntime>) -> Response {
    let Some(oidc) = &rt.oidc else {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "OIDC is not configured" })),
        )
            .into_response();
    };
    match oidc.begin_login().await {
        Ok((auth_url, tx_cookie)) => {
            let mut resp = Redirect::temporary(&auth_url).into_response();
            if let Ok(val) = HeaderValue::from_str(&tx_cookie) {
                resp.headers_mut().append(header::SET_COOKIE, val);
            }
            resp
        }
        Err(err) => (
            StatusCode::BAD_GATEWAY,
            Json(serde_json::json!({ "error": format!("OIDC login failed: {err}") })),
        )
            .into_response(),
    }
}

async fn oidc_callback(
    State(rt): State<KernelRuntime>,
    headers: HeaderMap,
    Query(q): Query<OidcCallbackQuery>,
) -> Response {
    let Some(oidc) = &rt.oidc else {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "OIDC is not configured" })),
        )
            .into_response();
    };
    match oidc.finish_login(&q.code, &q.state, &headers).await {
        Ok((_user, session_cookie)) => {
            let mut resp = Redirect::temporary("/").into_response();
            if let Ok(val) = HeaderValue::from_str(&session_cookie) {
                resp.headers_mut().append(header::SET_COOKIE, val);
            }
            if let Ok(clear) = HeaderValue::from_str(&oidc.clear_cookie(crate::oidc::TX_COOKIE)) {
                resp.headers_mut().append(header::SET_COOKIE, clear);
            }
            resp
        }
        Err(err) => (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({ "error": format!("OIDC callback failed: {err}") })),
        )
            .into_response(),
    }
}

async fn auth_logout(State(rt): State<KernelRuntime>) -> Response {
    let secure = rt.oidc.as_ref().is_none_or(|o| o.secure_cookies());
    let clear = crate::oidc::format_cookie(crate::oidc::SESSION_COOKIE, "", 0, secure);
    let mut resp = Redirect::temporary("/").into_response();
    if let Ok(val) = HeaderValue::from_str(&clear) {
        resp.headers_mut().append(header::SET_COOKIE, val);
    }
    resp
}

async fn get_matter_status(State(rt): State<KernelRuntime>) -> impl IntoResponse {
    Json(rt.matter.status().await)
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

async fn rollback_config(State(rt): State<KernelRuntime>) -> Response {
    match KernelBackend::rollback_config(&rt, AgentAutonomy::Direct).await {
        Ok(res) => Json(res).into_response(),
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct CreateSessionRequest {
    title: Option<String>,
}

#[derive(Deserialize)]
struct SendMessageRequest {
    content: String,
}

async fn get_agent_status(State(rt): State<KernelRuntime>) -> impl IntoResponse {
    match &rt.agent_config {
        Some(cfg) => Json(serde_json::json!({
            "enabled": true,
            "model": cfg.model,
            "autonomy": cfg.autonomy,
        })),
        None => Json(serde_json::json!({
            "enabled": false,
            "model": serde_json::Value::Null,
            "autonomy": AgentAutonomy::Direct,
        })),
    }
}

async fn list_agent_sessions(State(rt): State<KernelRuntime>) -> Response {
    match rt.store.list_agent_sessions(50).await {
        Ok(sessions) => {
            let running = rt.agent_runs.running_sessions().await;
            let enriched: Vec<serde_json::Value> = sessions
                .into_iter()
                .map(|s| {
                    let is_running = running.contains(&s.id);
                    serde_json::json!({
                        "id": s.id,
                        "title": s.title,
                        "created_at": s.created_at,
                        "updated_at": s.updated_at,
                        "message_count": s.message_count,
                        "running": is_running,
                    })
                })
                .collect();
            Json(serde_json::json!({ "sessions": enriched })).into_response()
        }
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

async fn create_agent_session(
    State(rt): State<KernelRuntime>,
    Json(req): Json<CreateSessionRequest>,
) -> Response {
    let title = req
        .title
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "New session".to_string());
    match rt.store.create_agent_session(&title).await {
        Ok(session) => Json(serde_json::json!({
            "id": session.id,
            "title": session.title,
            "created_at": session.created_at,
            "updated_at": session.updated_at,
            "messages": session.messages,
            "running": false,
            "active_run": serde_json::Value::Null,
            "last_error": serde_json::Value::Null,
        }))
        .into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

async fn get_agent_session(State(rt): State<KernelRuntime>, Path(id): Path<String>) -> Response {
    let Ok(uuid) = Uuid::parse_str(&id) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "invalid session id" })),
        )
            .into_response();
    };
    match rt.store.get_agent_session(uuid).await {
        Ok(Some(session)) => {
            let (running, active_run, last_error) = rt.agent_runs.status_for(uuid).await;
            Json(serde_json::json!({
                "id": session.id,
                "title": session.title,
                "created_at": session.created_at,
                "updated_at": session.updated_at,
                "messages": session.messages,
                "running": running,
                "active_run": active_run,
                "last_error": last_error,
            }))
            .into_response()
        }
        Ok(None) => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "session not found" })),
        )
            .into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

async fn send_agent_message(
    State(rt): State<KernelRuntime>,
    Path(id): Path<String>,
    Json(req): Json<SendMessageRequest>,
) -> Response {
    let Some(agent_cfg) = rt.agent_config.clone() else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({ "error": "agent is not configured (set DOMUSD_AGENT_BASE_URL, DOMUSD_AGENT_API_KEY, DOMUSD_AGENT_MODEL)" })),
        )
            .into_response();
    };
    let Ok(session_id) = Uuid::parse_str(&id) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "invalid session id" })),
        )
            .into_response();
    };
    let session_lock = rt.session_lock(session_id).await;
    let _session_guard = session_lock.lock().await;

    if rt.agent_runs.is_running(session_id).await {
        return (
            StatusCode::CONFLICT,
            Json(serde_json::json!({ "error": "an agent run is already in progress for this session" })),
        )
            .into_response();
    }

    let session = match rt.store.get_agent_session(session_id).await {
        Ok(Some(s)) => s,
        Ok(None) => {
            return (
                StatusCode::NOT_FOUND,
                Json(serde_json::json!({ "error": "session not found" })),
            )
                .into_response();
        }
        Err(err) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": err.to_string() })),
            )
                .into_response();
        }
    };

    let user_msg = match rt
        .store
        .append_agent_message(session_id, "user", &req.content, "", &[])
        .await
    {
        Ok(m) => m,
        Err(err) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": err.to_string() })),
            )
                .into_response();
        }
    };

    if let Err(err) = rt
        .agent_runs
        .start_run(
            rt.clone(),
            agent_cfg,
            session_id,
            session.messages,
            req.content,
        )
        .await
    {
        return (
            StatusCode::CONFLICT,
            Json(serde_json::json!({ "error": err.to_string() })),
        )
            .into_response();
    }

    (
        StatusCode::ACCEPTED,
        Json(serde_json::json!({
            "session_id": session_id,
            "running": true,
            "user_message": user_msg,
        })),
    )
        .into_response()
}

async fn cancel_agent_run(State(rt): State<KernelRuntime>, Path(id): Path<String>) -> Response {
    let Ok(session_id) = Uuid::parse_str(&id) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "invalid session id" })),
        )
            .into_response();
    };
    match rt.agent_runs.cancel_run(&rt, session_id).await {
        Ok(cancelled) => Json(serde_json::json!({ "cancelled": cancelled })).into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

async fn stream_agent_session(State(rt): State<KernelRuntime>, Path(id): Path<String>) -> Response {
    let Ok(session_id) = Uuid::parse_str(&id) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "invalid session id" })),
        )
            .into_response();
    };
    let (initial, rx) = rt.agent_runs.subscribe(session_id).await;
    let runs = rt.agent_runs.clone();

    enum StreamState {
        SendInitial {
            initial: Option<AgentStreamEvent>,
            rx: Option<tokio::sync::broadcast::Receiver<AgentStreamEvent>>,
        },
        Live(tokio::sync::broadcast::Receiver<AgentStreamEvent>),
        Done,
    }

    let sse_stream = stream::unfold(
        (
            StreamState::SendInitial {
                initial: Some(initial),
                rx,
            },
            runs,
        ),
        move |(state, runs)| async move {
            match state {
                StreamState::SendInitial { mut initial, rx } => {
                    let ev = initial.take()?;
                    let data = serde_json::to_string(&ev).unwrap_or_default();
                    let next = match rx {
                        Some(rx) => StreamState::Live(rx),
                        None => StreamState::Done,
                    };
                    Some((
                        Ok::<Event, Infallible>(Event::default().data(data)),
                        (next, runs),
                    ))
                }
                StreamState::Live(mut rx) => match rx.recv().await {
                    Ok(ev) => {
                        let terminal = matches!(
                            ev,
                            AgentStreamEvent::RunCompleted { .. }
                                | AgentStreamEvent::RunFailed { .. }
                                | AgentStreamEvent::RunCancelled
                        );
                        let data = serde_json::to_string(&ev).unwrap_or_default();
                        let next = if terminal {
                            StreamState::Done
                        } else {
                            StreamState::Live(rx)
                        };
                        Some((Ok(Event::default().data(data)), (next, runs)))
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        let (snap, new_rx) = runs.subscribe(session_id).await;
                        let data = serde_json::to_string(&snap).unwrap_or_default();
                        let next = match new_rx {
                            Some(fresh_rx) => StreamState::Live(fresh_rx),
                            None => StreamState::Done,
                        };
                        Some((Ok(Event::default().data(data)), (next, runs)))
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => None,
                },
                StreamState::Done => None,
            }
        },
    );

    Sse::new(sse_stream)
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
        .into_response()
}

async fn run_agent_triage(State(rt): State<KernelRuntime>) -> Response {
    let Some(agent_cfg) = rt.agent_config.clone() else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({ "error": "agent is not configured" })),
        )
            .into_response();
    };
    let session = match rt.store.create_agent_session("System Triage").await {
        Ok(s) => s,
        Err(err) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": err.to_string() })),
            )
                .into_response();
        }
    };
    let user_msg = match rt
        .store
        .append_agent_message(session.id, "user", TRIAGE_PROMPT, "", &[])
        .await
    {
        Ok(m) => m,
        Err(err) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": err.to_string() })),
            )
                .into_response();
        }
    };
    if let Err(err) = rt
        .agent_runs
        .start_run(
            rt.clone(),
            agent_cfg,
            session.id,
            Vec::new(),
            TRIAGE_PROMPT.to_string(),
        )
        .await
    {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": err.to_string() })),
        )
            .into_response();
    }
    (
        StatusCode::ACCEPTED,
        Json(serde_json::json!({
            "session_id": session.id,
            "running": true,
            "user_message": user_msg,
        })),
    )
        .into_response()
}

async fn ws_handler(
    ws: WebSocketUpgrade,
    headers: HeaderMap,
    State(rt): State<KernelRuntime>,
) -> Response {
    if let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
        let origin_host = origin
            .strip_prefix("https://")
            .or_else(|| origin.strip_prefix("http://"))
            .map(|rest| rest.split('/').next().unwrap_or(""));
        let req_host = headers
            .get("x-forwarded-host")
            .or_else(|| headers.get(header::HOST))
            .and_then(|v| v.to_str().ok())
            .map(|h| h.split(',').next().unwrap_or("").trim());
        if origin_host != req_host {
            return (
                StatusCode::FORBIDDEN,
                Json(serde_json::json!({ "error": "cross-origin WebSocket rejected" })),
            )
                .into_response();
        }
    }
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
