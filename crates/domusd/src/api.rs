use std::convert::Infallible;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

use axum::extract::connect_info::ConnectInfo;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{DefaultBodyLimit, Extension, Path, Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{delete, get, patch, post};
use axum::{Json, Router};
use chrono::Utc;
use domus_agent::{
    AgentAutonomy, AgentRunOptions, AgentStreamEvent, KernelBackend, TRIAGE_PROMPT,
    generate_commit_message, generate_session_title,
};
use domus_core::{LeasePriority, TemperatureUnit, TraitValue};
use domus_store::{AgentAttachment, UserRole};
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
    temperature_unit: TemperatureUnit,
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
        .route("/entities/{id}/overrides", post(acquire_lease))
        .route("/entities/{id}/overrides/{owner}", delete(release_lease))
        .route("/scenes/{id}/activate", post(activate_scene))
        .route("/dashboards", get(list_dashboards))
        .route("/automations", get(list_automations))
        .route("/discovery", get(list_discovery))
        .route("/discovery/draft", post(draft_discovery_entity))
        .route("/drivers", get(list_drivers))
        .route("/events", get(list_events))
        .route("/traces", get(list_traces))
        .route("/metrics/{entity_id}/{metric_name}", get(query_metrics))
        .route("/config/files", get(list_config_files))
        .route("/config/file", get(read_config_file).put(write_config_file))
        .route("/config/commit-message", post(suggest_commit_message))
        .route("/config/diff", get(get_config_diff))
        .route("/config/history", get(config_history))
        .route("/config/reload", post(reload_config))
        .route("/config/rollback", post(rollback_config))
        .route("/lsp", get(lsp_ws_handler))
        .route("/agent/status", get(get_agent_status))
        .route("/agent/models", get(list_agent_models))
        .route(
            "/agent/sessions",
            get(list_agent_sessions).post(create_agent_session),
        )
        .route(
            "/agent/sessions/{id}",
            get(get_agent_session)
                .patch(rename_agent_session)
                .delete(delete_agent_session),
        )
        .route(
            "/agent/sessions/{id}/messages",
            post(send_agent_message).layer(DefaultBodyLimit::max(16 * 1024 * 1024)),
        )
        .route("/agent/sessions/{id}/cancel", post(cancel_agent_run))
        .route("/agent/sessions/{id}/stream", get(stream_agent_session))
        .route("/agent/triage", post(run_agent_triage))
        .route("/matter/status", get(get_matter_status))
        .route("/auth/me", get(get_auth_me))
        .route("/users", get(list_users).post(create_user))
        .route("/users/{id}", patch(update_user).delete(delete_user))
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

#[derive(Debug, Clone, Serialize)]
struct AuthPrincipal {
    username: String,
    display_name: String,
    email: Option<String>,
    role: UserRole,
    auth_method: &'static str,
}

async fn auth_middleware(
    State(rt): State<KernelRuntime>,
    headers: HeaderMap,
    mut request: Request,
    next: Next,
) -> Response {
    let auth_required =
        rt.api_token.is_some() || rt.oidc.is_some() || !rt.trusted_proxies.is_empty();

    let principal = if !auth_required {
        AuthPrincipal {
            username: "local".to_string(),
            display_name: "Local Admin".to_string(),
            email: None,
            role: UserRole::Admin,
            auth_method: "local",
        }
    } else if rt.api_token.as_ref().is_some_and(|expected| {
        headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .is_some_and(|tok| tok == expected)
    }) {
        AuthPrincipal {
            username: "api-token".to_string(),
            display_name: "API Token".to_string(),
            email: None,
            role: UserRole::Admin,
            auth_method: "bearer",
        }
    } else if request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .is_some_and(|ci| rt.trusted_proxies.contains(&ci.0.ip()))
        && let Some(remote_user) = headers
            .get("remote-user")
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|u| !u.is_empty())
    {
        let remote_email = headers
            .get("remote-email")
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let remote_name = headers
            .get("remote-name")
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        match rt
            .store
            .resolve_or_bootstrap_user(
                remote_user,
                remote_email,
                remote_name,
                None,
                &rt.admin_users,
            )
            .await
        {
            Ok(Some(user)) => AuthPrincipal {
                username: user.username,
                display_name: user.display_name,
                email: user.email,
                role: user.role,
                auth_method: "proxy",
            },
            Ok(None) => {
                return (
                    StatusCode::FORBIDDEN,
                    Json(serde_json::json!({
                        "error": "account is not enabled in domusd; ask a household admin to add your username"
                    })),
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
        }
    } else if let Some(oidc_user) = rt
        .oidc
        .as_ref()
        .and_then(|o| o.verify_session_headers(&headers))
    {
        let canonical_username = oidc_user.email.as_deref().unwrap_or(&oidc_user.sub);
        match rt
            .store
            .resolve_or_bootstrap_user(
                canonical_username,
                oidc_user.email.as_deref(),
                oidc_user.name.as_deref(),
                Some(&oidc_user.sub),
                &rt.admin_users,
            )
            .await
        {
            Ok(Some(user)) => AuthPrincipal {
                username: user.username,
                display_name: user.display_name,
                email: user.email,
                role: user.role,
                auth_method: "oidc",
            },
            Ok(None) => {
                return (
                    StatusCode::FORBIDDEN,
                    Json(serde_json::json!({
                        "error": "account is not enabled in domusd; ask a household admin to add your email or username"
                    })),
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
        }
    } else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({ "error": "unauthorized" })),
        )
            .into_response();
    };

    // Enforce coarse role boundaries cleanly at the API perimeter.
    // Note: Axum strips the nested `/api/v1` prefix before this middleware runs.
    let method = request.method().clone();
    let path = request.uri().path();
    if is_admin_only_request(&method, path) && principal.role != UserRole::Admin {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({ "error": "admin role required" })),
        )
            .into_response();
    }
    if is_guest_blocked_path(path) && principal.role == UserRole::Guest {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({ "error": "member or admin role required" })),
        )
            .into_response();
    }

    request.extensions_mut().insert(principal);
    next.run(request).await
}

fn normalize_api_path(path: &str) -> &str {
    path.strip_prefix("/api/v1").unwrap_or(path)
}

fn is_admin_only_request(method: &Method, path: &str) -> bool {
    let rel = normalize_api_path(path);
    rel == "/users"
        || rel.starts_with("/users/")
        || rel == "/config/reload"
        || rel == "/config/rollback"
        || (rel == "/config/file" && *method != Method::GET && *method != Method::HEAD)
}

fn is_guest_blocked_path(path: &str) -> bool {
    let rel = normalize_api_path(path);
    rel == "/agent"
        || rel.starts_with("/agent/")
        || rel == "/automations"
        || rel.starts_with("/automations/")
        || rel == "/config"
        || rel.starts_with("/config/")
        || rel == "/drivers"
        || rel.starts_with("/drivers/")
        || rel == "/discovery"
        || rel.starts_with("/discovery/")
        || rel == "/lsp"
        || rel.starts_with("/lsp/")
        || rel == "/matter"
        || rel.starts_with("/matter/")
}

async fn get_auth_me(Extension(principal): Extension<AuthPrincipal>) -> impl IntoResponse {
    Json(principal)
}

fn deserialize_optional_nullable<'de, D>(
    deserializer: D,
) -> Result<Option<Option<String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(Some(Option::<String>::deserialize(deserializer)?))
}

#[derive(Deserialize)]
struct CreateUserRequest {
    username: String,
    email: Option<String>,
    display_name: Option<String>,
    role: UserRole,
}

#[derive(Deserialize)]
struct UpdateUserRequest {
    display_name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_optional_nullable")]
    email: Option<Option<String>>,
    role: Option<UserRole>,
    disabled: Option<bool>,
}

async fn list_users(State(rt): State<KernelRuntime>) -> Response {
    match rt.store.list_users().await {
        Ok(users) => Json(serde_json::json!({ "users": users })).into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

async fn create_user(
    State(rt): State<KernelRuntime>,
    Json(req): Json<CreateUserRequest>,
) -> Response {
    let dname = req
        .display_name
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&req.username);
    match rt
        .store
        .create_user(&req.username, req.email.as_deref(), dname, req.role, None)
        .await
    {
        Ok(user) => (StatusCode::CREATED, Json(user)).into_response(),
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

async fn update_user(
    State(rt): State<KernelRuntime>,
    Path(id): Path<String>,
    Json(req): Json<UpdateUserRequest>,
) -> Response {
    let Ok(uid) = Uuid::parse_str(&id) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "invalid user id" })),
        )
            .into_response();
    };
    let email_opt = req.email.as_ref().map(|inner| inner.as_deref());
    match rt
        .store
        .update_user(
            uid,
            req.display_name.as_deref(),
            email_opt,
            req.role,
            req.disabled,
        )
        .await
    {
        Ok(Some(user)) => Json(user).into_response(),
        Ok(None) => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "user not found" })),
        )
            .into_response(),
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

async fn delete_user(State(rt): State<KernelRuntime>, Path(id): Path<String>) -> Response {
    let Ok(uid) = Uuid::parse_str(&id) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "invalid user id" })),
        )
            .into_response();
    };
    match rt.store.delete_user(uid).await {
        Ok(true) => Json(serde_json::json!({ "deleted": true })).into_response(),
        Ok(false) => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "user not found" })),
        )
            .into_response(),
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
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
        temperature_unit: st.config.temperature_unit,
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
    let temperature_unit = st.config.temperature_unit;
    Json(serde_json::json!({
        "entities": entities,
        "rooms": rooms,
        "temperature_unit": temperature_unit,
    }))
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

async fn list_automations(State(rt): State<KernelRuntime>) -> impl IntoResponse {
    let automations = rt.list_automations().await;
    Json(serde_json::json!({ "automations": automations }))
}

async fn list_discovery(State(rt): State<KernelRuntime>) -> impl IntoResponse {
    let devices = rt.list_discovery().await;
    Json(serde_json::json!({ "devices": devices }))
}

#[derive(Deserialize)]
struct DiscoveryDraftRequest {
    driver: String,
    external_id: String,
    room: Option<String>,
    entity_id: Option<String>,
    target_path: Option<String>,
}

async fn draft_discovery_entity(
    State(rt): State<KernelRuntime>,
    Json(req): Json<DiscoveryDraftRequest>,
) -> Response {
    let (device, known_rooms, known_entities, default_room) = {
        let st = rt.state.read().await;
        let Some(dev) = st
            .discovery_inbox
            .get(&(req.driver.clone(), req.external_id.clone()))
            .cloned()
        else {
            return (
                StatusCode::NOT_FOUND,
                Json(serde_json::json!({ "error": "discovered device not found" })),
            )
                .into_response();
        };
        let rooms: std::collections::HashSet<String> = st.config.rooms.keys().cloned().collect();
        let entities: std::collections::HashSet<String> =
            st.config.entities.keys().cloned().collect();
        let first_room = st
            .config
            .rooms
            .keys()
            .next()
            .cloned()
            .unwrap_or_else(|| "home".to_string());
        (dev, rooms, entities, first_room)
    };

    let target_path = if let Some(p) = req
        .target_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if let Err(err) = domus_agent::validate_declarative_rel_path(p) {
            return (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({ "error": err.to_string() })),
            )
                .into_response();
        }
        if !p.starts_with("topology/") || !p.ends_with(".toml") {
            return (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({ "error": "target_path must be a topology/*.toml file" })),
            )
                .into_response();
        }
        p.to_string()
    } else {
        match KernelBackend::list_config_files(&rt).await {
            Ok(files) => files
                .into_iter()
                .find(|f| f.starts_with("topology/") && f.ends_with(".toml"))
                .unwrap_or_else(|| "topology/home.toml".to_string()),
            Err(_) => "topology/home.toml".to_string(),
        }
    };

    let safe_rel = match domus_agent::validate_declarative_rel_path(&target_path) {
        Ok(p) => p,
        Err(err) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({ "error": err.to_string() })),
            )
                .into_response();
        }
    };
    let config_dir = rt.config_dir.clone();
    let existing = match tokio::task::spawn_blocking(move || {
        let full = crate::agent_backend::resolve_safe_config_path(&config_dir, &safe_rel)?;
        match std::fs::symlink_metadata(&full) {
            Ok(meta) if meta.file_type().is_file() => Ok(std::fs::read_to_string(&full)?),
            Ok(_) => anyhow::bail!("target config path is not a regular file"),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
            Err(err) => Err(err.into()),
        }
    })
    .await
    {
        Ok(Ok(content)) => content,
        Ok(Err(err)) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({ "error": err.to_string() })),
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
    let room = req
        .room
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&default_room);

    match crate::discovery_draft::insert_discovered_entity(
        &existing,
        &device,
        room,
        req.entity_id.as_deref(),
        &known_rooms,
        &known_entities,
    ) {
        Ok((entity_id, content)) => Json(serde_json::json!({
            "path": target_path,
            "entity_id": entity_id,
            "content": content,
        }))
        .into_response(),
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

async fn list_drivers(State(rt): State<KernelRuntime>) -> impl IntoResponse {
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
                "read_only": st.config.driver_health_is_read_only(&d.driver),
            })
        })
        .collect();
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

#[derive(Deserialize)]
struct ConfigFileQuery {
    path: String,
}

#[derive(Deserialize)]
struct WriteConfigFileRequest {
    path: String,
    content: String,
    commit_message: Option<String>,
}

#[derive(Deserialize)]
struct ConfigDiffQuery {
    hash: String,
}

fn classify_config_file(rel: &str) -> &'static str {
    if rel == "domusd.toml" {
        "config"
    } else if rel.starts_with("topology/") {
        "topology"
    } else if rel.starts_with("automations/") {
        "automation"
    } else if rel.starts_with("dashboards/") {
        "dashboard"
    } else {
        "other"
    }
}

async fn list_config_files(State(rt): State<KernelRuntime>) -> Response {
    match KernelBackend::list_config_files(&rt).await {
        Ok(paths) => {
            let mut files = Vec::with_capacity(paths.len());
            for rel in paths {
                let bytes = std::fs::symlink_metadata(rt.config_dir.join(&rel))
                    .map(|m| m.len())
                    .unwrap_or(0);
                files.push(serde_json::json!({
                    "path": rel,
                    "kind": classify_config_file(&rel),
                    "bytes": bytes,
                }));
            }
            Json(serde_json::json!({ "files": files })).into_response()
        }
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

async fn read_config_file(
    State(rt): State<KernelRuntime>,
    Query(q): Query<ConfigFileQuery>,
) -> Response {
    match KernelBackend::read_config_file(&rt, q.path.clone()).await {
        Ok(content) => Json(serde_json::json!({
            "path": q.path,
            "content": content,
        }))
        .into_response(),
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct CommitMessageRequest {
    path: String,
    content: String,
}

async fn resolve_commit_message(
    rt: &KernelRuntime,
    path: &str,
    new_content: &str,
    explicit: Option<&str>,
    timeout_secs: u64,
) -> (String, bool) {
    if let Some(msg) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        return (msg.to_string(), false);
    }
    let fallback = format!("chore(config): edit {path}");
    let Some(agent_cfg) = rt.agent_config.clone() else {
        return (fallback, false);
    };
    let Ok(safe_rel) = domus_agent::validate_declarative_rel_path(path) else {
        return (fallback, false);
    };
    let config_dir = rt.config_dir.clone();
    let old_content = tokio::task::spawn_blocking(move || {
        crate::agent_backend::resolve_safe_config_path(&config_dir, &safe_rel)
            .ok()
            .and_then(|full| {
                std::fs::symlink_metadata(&full)
                    .ok()
                    .filter(|m| m.file_type().is_file())
                    .and_then(|_| std::fs::read_to_string(full).ok())
            })
            .unwrap_or_default()
    })
    .await
    .unwrap_or_default();
    match tokio::time::timeout(
        Duration::from_secs(timeout_secs),
        generate_commit_message(&agent_cfg, path, &old_content, new_content),
    )
    .await
    {
        Ok(Ok(msg)) => (msg, true),
        Ok(Err(err)) => {
            tracing::warn!(path, error = %err, "auto commit message generation failed");
            (fallback, false)
        }
        Err(_) => {
            tracing::warn!(path, "auto commit message generation timed out");
            (fallback, false)
        }
    }
}

async fn suggest_commit_message(
    State(rt): State<KernelRuntime>,
    Json(req): Json<CommitMessageRequest>,
) -> Response {
    if let Err(err) = domus_agent::validate_declarative_rel_path(&req.path) {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": err.to_string() })),
        )
            .into_response();
    }
    let (message, generated) = resolve_commit_message(&rt, &req.path, &req.content, None, 6).await;
    Json(serde_json::json!({
        "message": message,
        "generated": generated,
    }))
    .into_response()
}

async fn write_config_file(
    State(rt): State<KernelRuntime>,
    Json(req): Json<WriteConfigFileRequest>,
) -> Response {
    if let Err(err) = domus_agent::validate_declarative_rel_path(&req.path) {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": err.to_string() })),
        )
            .into_response();
    }
    let (msg, _) = resolve_commit_message(
        &rt,
        &req.path,
        &req.content,
        req.commit_message.as_deref(),
        3,
    )
    .await;
    match KernelBackend::write_config_file(&rt, req.path, req.content, msg, AgentAutonomy::Direct)
        .await
    {
        Ok(outcome) => Json(outcome).into_response(),
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": err.to_string() })),
        )
            .into_response(),
    }
}

async fn get_config_diff(
    State(rt): State<KernelRuntime>,
    Query(q): Query<ConfigDiffQuery>,
) -> Response {
    match rt.config_diff(q.hash).await {
        Ok(diff) => Json(diff).into_response(),
        Err(err) => (
            StatusCode::BAD_REQUEST,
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
struct RenameSessionRequest {
    title: String,
}

#[derive(Deserialize)]
struct SendMessageRequest {
    content: String,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    reasoning_effort: Option<String>,
    #[serde(default)]
    attachments: Vec<AgentAttachment>,
}

const MAX_ATTACHMENTS_PER_MESSAGE: usize = 4;
const MAX_ATTACHMENT_DECODED_BYTES: usize = 4 * 1024 * 1024;
const MAX_ATTACHMENT_B64_BYTES: usize = 6 * 1024 * 1024;

fn validate_attachments(attachments: &[AgentAttachment]) -> Result<(), &'static str> {
    use base64::Engine as _;
    if attachments.len() > MAX_ATTACHMENTS_PER_MESSAGE {
        return Err("at most 4 image attachments per message");
    }
    for att in attachments {
        let mt = att.media_type.trim().to_ascii_lowercase();
        if !matches!(
            mt.as_str(),
            "image/png" | "image/jpeg" | "image/webp" | "image/gif"
        ) {
            return Err("unsupported image type (use PNG, JPEG, WebP, or GIF)");
        }
        if att.data_base64.is_empty() || att.data_base64.len() > MAX_ATTACHMENT_B64_BYTES {
            return Err("image attachment exceeds 4 MB limit or is empty");
        }
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(att.data_base64.trim())
            .map_err(|_| "invalid base64 image data")?;
        if decoded.is_empty() || decoded.len() > MAX_ATTACHMENT_DECODED_BYTES {
            return Err("image attachment exceeds 4 MB limit or is empty");
        }
        let magic_ok = match mt.as_str() {
            "image/png" => decoded.starts_with(b"\x89PNG\r\n\x1a\n"),
            "image/jpeg" => decoded.starts_with(&[0xFF, 0xD8, 0xFF]),
            "image/gif" => decoded.starts_with(b"GIF87a") || decoded.starts_with(b"GIF89a"),
            "image/webp" => {
                decoded.len() >= 12 && &decoded[0..4] == b"RIFF" && &decoded[8..12] == b"WEBP"
            }
            _ => false,
        };
        if !magic_ok {
            return Err("image bytes do not match declared media_type");
        }
    }
    Ok(())
}

fn is_default_session_title(title: &str) -> bool {
    let t = title.trim().to_ascii_lowercase();
    t.is_empty()
        || t == "new session"
        || t == "new conversation"
        || t == "new thread"
        || t == "untitled"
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

async fn list_agent_models(State(rt): State<KernelRuntime>) -> Response {
    let Some(cfg) = &rt.agent_config else {
        return Json(serde_json::json!({
            "default_model": serde_json::Value::Null,
            "models": Vec::<String>::new(),
            "effort_levels": ["low", "medium", "high"],
        }))
        .into_response();
    };
    let mut models = Vec::<String>::new();
    let url = format!("{}/models", cfg.base_url.trim_end_matches('/'));
    if let Ok(client) = reqwest::Client::builder()
        .timeout(Duration::from_secs(4))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        && let Ok(resp) = client.get(&url).bearer_auth(&cfg.api_key).send().await
        && resp.status().is_success()
        && let Ok(body) = resp.json::<serde_json::Value>().await
        && let Some(data) = body.get("data").and_then(serde_json::Value::as_array)
    {
        for item in data {
            if let Some(id) = item.get("id").and_then(serde_json::Value::as_str)
                && !id.trim().is_empty()
            {
                models.push(id.to_string());
            }
        }
        models.sort();
        models.dedup();
    }
    if !models.iter().any(|m| m == &cfg.model) {
        models.insert(0, cfg.model.clone());
    }
    Json(serde_json::json!({
        "default_model": cfg.model,
        "models": models,
        "effort_levels": ["low", "medium", "high"],
    }))
    .into_response()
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

async fn rename_agent_session(
    State(rt): State<KernelRuntime>,
    Path(id): Path<String>,
    Json(req): Json<RenameSessionRequest>,
) -> Response {
    let Ok(uuid) = Uuid::parse_str(&id) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "invalid session id" })),
        )
            .into_response();
    };
    let trimmed = req.title.trim();
    if trimmed.is_empty() || trimmed.len() > 120 {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "title must be 1 to 120 characters" })),
        )
            .into_response();
    }
    match rt.store.rename_agent_session(uuid, trimmed).await {
        Ok(true) => Json(serde_json::json!({ "id": uuid, "title": trimmed })).into_response(),
        Ok(false) => (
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

async fn delete_agent_session(State(rt): State<KernelRuntime>, Path(id): Path<String>) -> Response {
    let Ok(uuid) = Uuid::parse_str(&id) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "invalid session id" })),
        )
            .into_response();
    };
    let session_lock = rt.session_lock(uuid).await;
    let _session_guard = session_lock.lock().await;
    rt.agent_runs.abort_for_delete_locked(uuid).await;
    match rt.store.delete_agent_session(uuid).await {
        Ok(true) => Json(serde_json::json!({ "deleted": true })).into_response(),
        Ok(false) => (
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
    if let Err(msg) = validate_attachments(&req.attachments) {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": msg })),
        )
            .into_response();
    }
    if req.content.trim().is_empty() && req.attachments.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "message content or image attachment is required" })),
        )
            .into_response();
    }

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

    let should_autotitle = session.messages.is_empty() && is_default_session_title(&session.title);

    let user_msg = match rt
        .store
        .append_agent_message_with_attachments(
            session_id,
            "user",
            &req.content,
            "",
            &[],
            &[],
            &req.attachments,
        )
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

    let run_options = AgentRunOptions {
        model: req.model,
        reasoning_effort: req.reasoning_effort,
        attachments: req.attachments,
    };

    if let Err(err) = rt
        .agent_runs
        .start_run(
            rt.clone(),
            agent_cfg.clone(),
            session_id,
            session.messages,
            req.content.clone(),
            run_options,
        )
        .await
    {
        return (
            StatusCode::CONFLICT,
            Json(serde_json::json!({ "error": err.to_string() })),
        )
            .into_response();
    }

    if should_autotitle && !req.content.trim().is_empty() {
        let store = rt.store.clone();
        let prompt_for_title = req.content;
        let original_title = session.title.clone();
        tokio::spawn(async move {
            match generate_session_title(&agent_cfg, &prompt_for_title).await {
                Ok(title) => {
                    if let Err(err) = store
                        .rename_agent_session_if_title(session_id, &original_title, &title)
                        .await
                    {
                        tracing::warn!(%session_id, error = %err, "failed to save generated session title");
                    }
                }
                Err(err) => {
                    tracing::warn!(%session_id, error = %err, "failed to generate session title");
                }
            }
        });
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
        .append_agent_message(session.id, "user", TRIAGE_PROMPT, "", &[], &[])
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
            AgentRunOptions::default(),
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

const MAX_LSP_WS_BYTES: usize = 768 * 1024;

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

async fn ws_handler(
    ws: WebSocketUpgrade,
    headers: HeaderMap,
    extensions: axum::http::Extensions,
    State(rt): State<KernelRuntime>,
) -> Response {
    let peer = extensions.get::<ConnectInfo<SocketAddr>>().map(|c| c.0);
    if !same_origin_ws_ok(&headers, peer, &rt) {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({ "error": "cross-origin WebSocket rejected" })),
        )
            .into_response();
    }
    ws.max_message_size(64 * 1024)
        .max_frame_size(64 * 1024)
        .on_upgrade(move |socket| handle_ws(socket, rt))
}

async fn lsp_ws_handler(
    ws: WebSocketUpgrade,
    headers: HeaderMap,
    extensions: axum::http::Extensions,
    State(rt): State<KernelRuntime>,
) -> Response {
    let peer = extensions.get::<ConnectInfo<SocketAddr>>().map(|c| c.0);
    if !same_origin_ws_ok(&headers, peer, &rt) {
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({ "error": "cross-origin WebSocket rejected" })),
        )
            .into_response();
    }
    ws.max_message_size(MAX_LSP_WS_BYTES)
        .max_frame_size(MAX_LSP_WS_BYTES)
        .on_upgrade(move |socket| crate::lsp::handle_lsp_ws(socket, rt))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rbac_path_guards_match_nested_and_prefixed_paths() {
        assert!(is_admin_only_request(&Method::GET, "/users"));
        assert!(is_admin_only_request(&Method::GET, "/api/v1/users"));
        assert!(is_admin_only_request(&Method::PATCH, "/users/123"));
        assert!(is_admin_only_request(&Method::POST, "/config/reload"));
        assert!(is_admin_only_request(
            &Method::POST,
            "/api/v1/config/reload"
        ));
        assert!(is_admin_only_request(&Method::POST, "/config/rollback"));
        assert!(is_admin_only_request(&Method::PUT, "/config/file"));
        assert!(!is_admin_only_request(&Method::GET, "/config/file"));
        assert!(!is_admin_only_request(&Method::GET, "/config/files"));
        assert!(!is_admin_only_request(&Method::GET, "/config/diff"));
        assert!(!is_admin_only_request(&Method::GET, "/entities"));
        assert!(!is_admin_only_request(
            &Method::POST,
            "/entities/light/lease"
        ));

        assert!(is_guest_blocked_path("/agent"));
        assert!(is_guest_blocked_path("/api/v1/agent/sessions"));
        assert!(is_guest_blocked_path("/automations"));
        assert!(is_guest_blocked_path("/config/history"));
        assert!(is_guest_blocked_path("/config/files"));
        assert!(is_guest_blocked_path("/drivers"));
        assert!(is_guest_blocked_path("/matter"));
        assert!(!is_guest_blocked_path("/entities"));
        assert!(!is_guest_blocked_path("/scenes/evening/activate"));
    }

    #[test]
    fn update_user_request_distinguishes_omitted_vs_null_email() {
        let omitted: UpdateUserRequest = serde_json::from_str(r#"{"role":"member"}"#).unwrap();
        assert_eq!(omitted.email, None);

        let cleared: UpdateUserRequest = serde_json::from_str(r#"{"email":null}"#).unwrap();
        assert_eq!(cleared.email, Some(None));

        let set: UpdateUserRequest =
            serde_json::from_str(r#"{"email":"user@example.com"}"#).unwrap();
        assert_eq!(set.email, Some(Some("user@example.com".to_string())));
    }
}
