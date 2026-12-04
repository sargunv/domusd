use std::time::Duration;

use axum::Json;
use axum::extract::{Query, State};
use axum::response::IntoResponse;
use domus_agent::{AgentAutonomy, KernelBackend, generate_commit_message};
use serde::Deserialize;

use super::auth::RequireAdmin;
use super::entities::get_health;
use super::error::{ApiError, ApiResult};
use crate::runtime::KernelRuntime;

#[derive(Deserialize)]
pub struct DiscoveryDraftRequest {
    driver: String,
    external_id: String,
    room: Option<String>,
    entity_id: Option<String>,
    target_path: Option<String>,
}

#[derive(Deserialize)]
pub struct ConfigFileQuery {
    path: String,
}

#[derive(Deserialize)]
pub struct WriteConfigFileRequest {
    path: String,
    content: String,
    commit_message: Option<String>,
}

#[derive(Deserialize)]
pub struct ConfigDiffQuery {
    hash: String,
}

#[derive(Deserialize)]
pub struct CommitMessageRequest {
    path: String,
    content: String,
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

fn default_commit_message(path: &str) -> String {
    format!("chore(config): edit {path}")
}

pub async fn list_discovery(State(rt): State<KernelRuntime>) -> impl IntoResponse {
    let devices = rt.list_discovery().await;
    Json(serde_json::json!({ "devices": devices }))
}

pub async fn draft_discovery_entity(
    State(rt): State<KernelRuntime>,
    Json(req): Json<DiscoveryDraftRequest>,
) -> ApiResult<impl IntoResponse> {
    let (device, known_rooms, known_entities, default_room) = {
        let st = rt.state.read().await;
        let dev = st
            .discovery_inbox
            .get(&(req.driver.clone(), req.external_id.clone()))
            .cloned()
            .ok_or_else(|| ApiError::not_found("discovered device not found"))?;
        let rooms = st.config.rooms.keys().cloned().collect();
        let entities = st.config.entities.keys().cloned().collect();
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
        domus_agent::validate_declarative_rel_path(p)
            .map_err(|err| ApiError::bad_request(err.to_string()))?;
        if !p.starts_with("topology/") || !p.ends_with(".toml") {
            return Err(ApiError::bad_request(
                "target_path must be a topology/*.toml file",
            ));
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

    let safe_rel = domus_agent::validate_declarative_rel_path(&target_path)
        .map_err(|err| ApiError::bad_request(err.to_string()))?;
    let config_dir = rt.config_dir.clone();
    let existing = tokio::task::spawn_blocking(move || {
        let full = crate::agent_backend::resolve_safe_config_path(&config_dir, &safe_rel)?;
        match std::fs::symlink_metadata(&full) {
            Ok(meta) if meta.file_type().is_file() => Ok(std::fs::read_to_string(&full)?),
            Ok(_) => anyhow::bail!("target config path is not a regular file"),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
            Err(err) => Err(err.into()),
        }
    })
    .await
    .map_err(|err| ApiError::internal(err.to_string()))?
    .map_err(|err| ApiError::bad_request(err.to_string()))?;

    let room = req
        .room
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&default_room);

    let (entity_id, content) = crate::discovery_draft::insert_discovered_entity(
        &existing,
        &device,
        room,
        req.entity_id.as_deref(),
        &known_rooms,
        &known_entities,
    )
    .map_err(|err| ApiError::bad_request(err.to_string()))?;

    Ok(Json(serde_json::json!({
        "path": target_path,
        "entity_id": entity_id,
        "content": content,
    })))
}

pub async fn list_config_files(State(rt): State<KernelRuntime>) -> ApiResult<impl IntoResponse> {
    let paths = KernelBackend::list_config_files(&rt)
        .await
        .map_err(|err| ApiError::internal(err.to_string()))?;
    let config_dir = rt.config_dir.clone();
    let files = tokio::task::spawn_blocking(move || {
        paths
            .into_iter()
            .map(|rel| {
                let bytes = std::fs::symlink_metadata(config_dir.join(&rel))
                    .map(|m| m.len())
                    .unwrap_or(0);
                serde_json::json!({
                    "path": rel,
                    "kind": classify_config_file(&rel),
                    "bytes": bytes,
                })
            })
            .collect::<Vec<_>>()
    })
    .await
    .map_err(|err| ApiError::internal(err.to_string()))?;

    Ok(Json(serde_json::json!({ "files": files })))
}

pub async fn read_config_file(
    State(rt): State<KernelRuntime>,
    Query(q): Query<ConfigFileQuery>,
) -> ApiResult<impl IntoResponse> {
    let content = KernelBackend::read_config_file(&rt, q.path.clone())
        .await
        .map_err(|err| ApiError::bad_request(err.to_string()))?;
    Ok(Json(serde_json::json!({
        "path": q.path,
        "content": content,
    })))
}

/// Generates a commit message on demand via the configured Steward LLM.
/// Falls back to a deterministic message if Steward is disabled or times out.
pub async fn suggest_commit_message(
    State(rt): State<KernelRuntime>,
    Json(req): Json<CommitMessageRequest>,
) -> ApiResult<impl IntoResponse> {
    let safe_rel = domus_agent::validate_declarative_rel_path(&req.path)
        .map_err(|err| ApiError::bad_request(err.to_string()))?;
    let fallback = default_commit_message(&req.path);
    let Some(agent_cfg) = rt.agent_config.clone() else {
        return Ok(Json(serde_json::json!({
            "message": fallback,
            "generated": false,
        })));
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

    let (message, generated) = match tokio::time::timeout(
        Duration::from_secs(6),
        generate_commit_message(&agent_cfg, &req.path, &old_content, &req.content),
    )
    .await
    {
        Ok(Ok(msg)) => (msg, true),
        Ok(Err(err)) => {
            tracing::warn!(path = %req.path, error = %err, "commit message generation failed");
            (fallback, false)
        }
        Err(_) => {
            tracing::warn!(path = %req.path, "commit message generation timed out");
            (fallback, false)
        }
    };

    Ok(Json(serde_json::json!({
        "message": message,
        "generated": generated,
    })))
}

/// Saves a declarative config file immediately using the provided commit message
/// or a fast deterministic default — never blocking save/reload on an LLM call.
pub async fn write_config_file(
    _admin: RequireAdmin,
    State(rt): State<KernelRuntime>,
    Json(req): Json<WriteConfigFileRequest>,
) -> ApiResult<impl IntoResponse> {
    domus_agent::validate_declarative_rel_path(&req.path)
        .map_err(|err| ApiError::bad_request(err.to_string()))?;
    let msg = req
        .commit_message
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| default_commit_message(&req.path));
    let outcome =
        KernelBackend::write_config_file(&rt, req.path, req.content, msg, AgentAutonomy::Direct)
            .await
            .map_err(|err| ApiError::bad_request(err.to_string()))?;
    Ok(Json(outcome))
}

pub async fn get_config_diff(
    State(rt): State<KernelRuntime>,
    Query(q): Query<ConfigDiffQuery>,
) -> ApiResult<impl IntoResponse> {
    let diff = rt
        .config_diff(q.hash)
        .await
        .map_err(|err| ApiError::bad_request(err.to_string()))?;
    Ok(Json(diff))
}

pub async fn config_history(State(rt): State<KernelRuntime>) -> impl IntoResponse {
    Json(rt.config_history().await)
}

pub async fn reload_config(State(rt): State<KernelRuntime>) -> ApiResult<impl IntoResponse> {
    rt.mark_bridges_dirty();
    rt.reload_config()
        .await
        .map_err(|err| ApiError::bad_request(err.to_string()))?;
    Ok(get_health(State(rt)).await)
}

pub async fn rollback_config(State(rt): State<KernelRuntime>) -> ApiResult<impl IntoResponse> {
    let res = KernelBackend::rollback_config(&rt, AgentAutonomy::Direct)
        .await
        .map_err(|err| ApiError::bad_request(err.to_string()))?;
    Ok(Json(res))
}

fn audio_content_type(name: &str) -> Option<&'static str> {
    let ext = std::path::Path::new(name)
        .extension()
        .and_then(|e| e.to_str())?
        .to_ascii_lowercase();
    match ext.as_str() {
        "mp3" => Some("audio/mpeg"),
        "flac" => Some("audio/flac"),
        "ogg" => Some("audio/ogg"),
        "wav" => Some("audio/wav"),
        "m4a" => Some("audio/mp4"),
        "aac" => Some("audio/aac"),
        _ => None,
    }
}

/// Serves read-only audio files from `<config_dir>/media/<name>` so local LAN
/// media players (such as Sonos) can play sleep/alert audio without an external
/// media server.
pub async fn serve_media(
    State(rt): State<KernelRuntime>,
    axum::extract::Path(name): axum::extract::Path<String>,
) -> ApiResult<impl IntoResponse> {
    if name.is_empty()
        || name.contains('/')
        || name.contains('\\')
        || name.contains('\0')
        || name == "."
        || name == ".."
    {
        return Err(ApiError::not_found("media file not found"));
    }
    let Some(content_type) = audio_content_type(&name) else {
        return Err(ApiError::not_found("media file not found"));
    };
    let path = rt.config_dir.join("media").join(&name);
    let meta = tokio::fs::symlink_metadata(&path)
        .await
        .map_err(|_| ApiError::not_found("media file not found"))?;
    if !meta.file_type().is_file() {
        return Err(ApiError::not_found("media file not found"));
    }
    let bytes = tokio::fs::read(&path)
        .await
        .map_err(|_| ApiError::not_found("media file not found"))?;
    Ok((
        [
            (axum::http::header::CONTENT_TYPE, content_type),
            (axum::http::header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (axum::http::header::CACHE_CONTROL, "public, max-age=3600"),
        ],
        bytes,
    ))
}
