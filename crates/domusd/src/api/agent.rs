use std::convert::Infallible;
use std::time::Duration;

use axum::Json;
use axum::extract::{Extension, Path, State};
use axum::http::StatusCode;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use domus_agent::{
    AgentAutonomy, AgentRunOptions, AgentStreamEvent, TRIAGE_PROMPT, generate_session_title,
};
use domus_store::{AgentAttachment, UserRole};
use futures_util::stream;
use serde::Deserialize;

use super::auth::AuthPrincipal;
use super::error::{ApiError, ApiResult, parse_uuid_param};
use crate::agent_backend::ProposalApplyError;
use crate::runtime::KernelRuntime;

#[derive(Deserialize)]
pub struct CreateSessionRequest {
    title: Option<String>,
}

#[derive(Deserialize)]
pub struct RenameSessionRequest {
    title: String,
}

#[derive(Deserialize)]
pub struct SendMessageRequest {
    content: String,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    reasoning_effort: Option<String>,
    #[serde(default)]
    autonomy: Option<AgentAutonomy>,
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

pub async fn get_agent_status(State(rt): State<KernelRuntime>) -> impl IntoResponse {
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

pub async fn list_agent_models(State(rt): State<KernelRuntime>) -> impl IntoResponse {
    let Some(cfg) = &rt.agent_config else {
        return Json(serde_json::json!({
            "default_model": serde_json::Value::Null,
            "models": Vec::<String>::new(),
            "effort_levels": ["low", "medium", "high"],
        }));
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
}

pub async fn list_agent_sessions(State(rt): State<KernelRuntime>) -> ApiResult<impl IntoResponse> {
    let sessions = rt.store.list_agent_sessions(50).await?;
    let running = rt.agent_runs.running_sessions().await;
    let enriched: Vec<serde_json::Value> = sessions
        .into_iter()
        .map(|s| {
            serde_json::json!({
                "id": s.id,
                "title": s.title,
                "created_at": s.created_at,
                "updated_at": s.updated_at,
                "message_count": s.message_count,
                "running": running.contains(&s.id),
            })
        })
        .collect();
    Ok(Json(serde_json::json!({ "sessions": enriched })))
}

pub async fn create_agent_session(
    State(rt): State<KernelRuntime>,
    Json(req): Json<CreateSessionRequest>,
) -> ApiResult<impl IntoResponse> {
    let title = req
        .title
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "New session".to_string());
    let session = rt.store.create_agent_session(&title).await?;
    Ok(Json(serde_json::json!({
        "id": session.id,
        "title": session.title,
        "created_at": session.created_at,
        "updated_at": session.updated_at,
        "messages": session.messages,
        "running": false,
        "active_run": serde_json::Value::Null,
        "last_error": serde_json::Value::Null,
    })))
}

pub async fn get_agent_session(
    State(rt): State<KernelRuntime>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    let uuid = parse_uuid_param(&id, "session id")?;
    let session = rt
        .store
        .get_agent_session(uuid)
        .await?
        .ok_or_else(|| ApiError::not_found("session not found"))?;
    let (running, active_run, last_error) = rt.agent_runs.status_for(uuid).await;
    Ok(Json(serde_json::json!({
        "id": session.id,
        "title": session.title,
        "created_at": session.created_at,
        "updated_at": session.updated_at,
        "messages": session.messages,
        "running": running,
        "active_run": active_run,
        "last_error": last_error,
    })))
}

pub async fn rename_agent_session(
    State(rt): State<KernelRuntime>,
    Path(id): Path<String>,
    Json(req): Json<RenameSessionRequest>,
) -> ApiResult<impl IntoResponse> {
    let uuid = parse_uuid_param(&id, "session id")?;
    let trimmed = req.title.trim();
    if trimmed.is_empty() || trimmed.len() > 120 {
        return Err(ApiError::bad_request("title must be 1 to 120 characters"));
    }
    if !rt.store.rename_agent_session(uuid, trimmed).await? {
        return Err(ApiError::not_found("session not found"));
    }
    Ok(Json(serde_json::json!({ "id": uuid, "title": trimmed })))
}

pub async fn delete_agent_session(
    State(rt): State<KernelRuntime>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    let uuid = parse_uuid_param(&id, "session id")?;
    let session_lock = rt.session_lock(uuid).await;
    let _session_guard = session_lock.lock().await;
    rt.agent_runs.abort_for_delete_locked(uuid).await;
    if !rt.store.delete_agent_session(uuid).await? {
        return Err(ApiError::not_found("session not found"));
    }
    Ok(Json(serde_json::json!({ "deleted": true })))
}

pub(crate) fn resolve_effective_autonomy(
    requested: Option<AgentAutonomy>,
    server: AgentAutonomy,
    role: UserRole,
) -> AgentAutonomy {
    // Default to approval/propose mode unless the caller explicitly requests
    // direct mode AND both the server policy and the user's role allow it.
    let requested = requested.unwrap_or(AgentAutonomy::Propose);
    if requested == AgentAutonomy::Direct
        && server == AgentAutonomy::Direct
        && role == UserRole::Admin
    {
        AgentAutonomy::Direct
    } else {
        AgentAutonomy::Propose
    }
}

pub async fn send_agent_message(
    Extension(principal): Extension<AuthPrincipal>,
    State(rt): State<KernelRuntime>,
    Path(id): Path<String>,
    Json(req): Json<SendMessageRequest>,
) -> ApiResult<impl IntoResponse> {
    let agent_cfg = rt.agent_config.clone().ok_or_else(|| {
        ApiError::service_unavailable(
            "agent is not configured (set DOMUSD_AGENT_BASE_URL, DOMUSD_AGENT_API_KEY, DOMUSD_AGENT_MODEL)",
        )
    })?;
    let session_id = parse_uuid_param(&id, "session id")?;
    validate_attachments(&req.attachments).map_err(ApiError::bad_request)?;
    if req.content.trim().is_empty() && req.attachments.is_empty() {
        return Err(ApiError::bad_request(
            "message content or image attachment is required",
        ));
    }

    let session_lock = rt.session_lock(session_id).await;
    let _session_guard = session_lock.lock().await;

    if rt.agent_runs.is_running(session_id).await {
        return Err(ApiError::conflict(
            "an agent run is already in progress for this session",
        ));
    }

    let session = rt
        .store
        .get_agent_session(session_id)
        .await?
        .ok_or_else(|| ApiError::not_found("session not found"))?;

    let should_autotitle = session.messages.is_empty() && is_default_session_title(&session.title);

    let user_msg = rt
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
        .await?;

    let effective_autonomy =
        resolve_effective_autonomy(req.autonomy, agent_cfg.autonomy, principal.role);

    let run_options = AgentRunOptions {
        model: req.model,
        reasoning_effort: req.reasoning_effort,
        autonomy: Some(effective_autonomy),
        attachments: req.attachments,
    };

    rt.agent_runs
        .start_run(
            rt.clone(),
            agent_cfg.clone(),
            session_id,
            session.messages,
            req.content.clone(),
            run_options,
        )
        .await
        .map_err(|err| ApiError::conflict(err.to_string()))?;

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

    Ok((
        StatusCode::ACCEPTED,
        Json(serde_json::json!({
            "session_id": session_id,
            "running": true,
            "user_message": user_msg,
        })),
    ))
}

pub async fn cancel_agent_run(
    State(rt): State<KernelRuntime>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    let session_id = parse_uuid_param(&id, "session id")?;
    let cancelled = rt
        .agent_runs
        .cancel_run(&rt, session_id)
        .await
        .map_err(|err| ApiError::internal(err.to_string()))?;
    Ok(Json(serde_json::json!({ "cancelled": cancelled })))
}

pub async fn stream_agent_session(
    State(rt): State<KernelRuntime>,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    let session_id = parse_uuid_param(&id, "session id")?;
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

    Ok(Sse::new(sse_stream)
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
        .into_response())
}

pub async fn run_agent_triage(State(rt): State<KernelRuntime>) -> ApiResult<impl IntoResponse> {
    let agent_cfg = rt
        .agent_config
        .clone()
        .ok_or_else(|| ApiError::service_unavailable("agent is not configured"))?;
    let session = rt.store.create_agent_session("System Triage").await?;
    let user_msg = rt
        .store
        .append_agent_message(session.id, "user", TRIAGE_PROMPT, "", &[], &[])
        .await?;
    rt.agent_runs
        .start_run(
            rt.clone(),
            agent_cfg,
            session.id,
            Vec::new(),
            TRIAGE_PROMPT.to_string(),
            AgentRunOptions {
                autonomy: Some(AgentAutonomy::Propose),
                ..AgentRunOptions::default()
            },
        )
        .await
        .map_err(|err| ApiError::internal(err.to_string()))?;
    Ok((
        StatusCode::ACCEPTED,
        Json(serde_json::json!({
            "session_id": session.id,
            "running": true,
            "user_message": user_msg,
        })),
    ))
}

pub async fn get_agent_proposal(
    State(rt): State<KernelRuntime>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    let proposal_id = parse_uuid_param(&id, "proposal id")?;
    let proposal = rt
        .store
        .get_config_proposal(proposal_id)
        .await?
        .ok_or_else(|| ApiError::not_found("proposal not found"))?;
    let current_matches_base = rt.proposal_base_matches(&proposal);
    Ok(Json(serde_json::json!({
        "id": proposal.id,
        "path": proposal.path,
        "commit_message": proposal.commit_message,
        "old_content": proposal.old_content,
        "new_content": proposal.new_content,
        "simulation_actions": proposal.simulation_actions,
        "status": proposal.status,
        "commit_hash": proposal.commit_hash,
        "created_at": proposal.created_at,
        "resolved_at": proposal.resolved_at,
        "current_matches_base": current_matches_base,
    })))
}

#[derive(Debug, Default, Deserialize)]
pub struct ApplyProposalRequest {
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub reasoning_effort: Option<String>,
    #[serde(default)]
    pub autonomy: Option<AgentAutonomy>,
}

pub async fn apply_agent_proposal(
    Extension(principal): Extension<AuthPrincipal>,
    State(rt): State<KernelRuntime>,
    Path(id): Path<String>,
    body: Option<Json<ApplyProposalRequest>>,
) -> ApiResult<impl IntoResponse> {
    let proposal_id = parse_uuid_param(&id, "proposal id")?;
    let req = body.map(|Json(v)| v).unwrap_or_default();
    let continuation_session_id = match req
        .session_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => Some(parse_uuid_param(raw, "session id")?),
        None => None,
    };

    let (proposal, outcome) =
        rt.apply_config_proposal(proposal_id)
            .await
            .map_err(|err| match err {
                ProposalApplyError::NotFound => ApiError::not_found("proposal not found"),
                ProposalApplyError::BadRequest(msg) => ApiError::bad_request(msg),
                ProposalApplyError::Conflict(msg) => ApiError::conflict(msg),
                ProposalApplyError::Internal(msg) => ApiError::internal(msg),
            })?;

    let mut continuation = None;
    if let (Some(session_id), Some(agent_cfg)) = (continuation_session_id, rt.agent_config.clone())
    {
        let session_lock = rt.session_lock(session_id).await;
        let _session_guard = session_lock.lock().await;

        if !rt.agent_runs.is_running(session_id).await {
            match rt.store.get_agent_session(session_id).await {
                Ok(Some(session)) => {
                    let short_hash = proposal
                        .commit_hash
                        .as_deref()
                        .map(|h| h.chars().take(7).collect::<String>());
                    let event_content = match short_hash.as_deref() {
                        Some(hash) => {
                            format!("Applied {} (commit {hash}) — hot-reloaded.", proposal.path)
                        }
                        None => format!("Applied {} — hot-reloaded.", proposal.path),
                    };
                    let continuation_prompt = format!(
                        "{event_content}\n\
                         Proposal ID: {}. Commit message: {}.\n\
                         Briefly verify the live result if helpful (e.g. affected entities, \
                         drivers, or events) and continue with any remaining steps, or confirm \
                         concisely in 1–2 sentences if everything is done.",
                        proposal.id, proposal.commit_message
                    );
                    let effective_autonomy = resolve_effective_autonomy(
                        req.autonomy,
                        agent_cfg.autonomy,
                        principal.role,
                    );
                    let run_options = AgentRunOptions {
                        model: req.model,
                        reasoning_effort: req.reasoning_effort,
                        autonomy: Some(effective_autonomy),
                        attachments: Vec::new(),
                    };

                    match rt
                        .store
                        .append_agent_message(session_id, "event", &event_content, "", &[], &[])
                        .await
                    {
                        Ok(event_msg) => {
                            match rt
                                .agent_runs
                                .start_run(
                                    rt.clone(),
                                    agent_cfg,
                                    session_id,
                                    session.messages,
                                    continuation_prompt,
                                    run_options,
                                )
                                .await
                            {
                                Ok(()) => {
                                    continuation = Some(serde_json::json!({
                                        "session_id": session_id,
                                        "running": true,
                                        "user_message": event_msg,
                                    }));
                                }
                                Err(err) => {
                                    tracing::warn!(
                                        %session_id,
                                        %proposal_id,
                                        error = %err,
                                        "failed to start post-apply continuation run"
                                    );
                                }
                            }
                        }
                        Err(err) => {
                            tracing::warn!(
                                %session_id,
                                %proposal_id,
                                error = %err,
                                "failed to append post-apply event message"
                            );
                        }
                    }
                }
                Ok(None) => {
                    tracing::warn!(
                        %session_id,
                        %proposal_id,
                        "skipping post-apply continuation: session not found"
                    );
                }
                Err(err) => {
                    tracing::warn!(
                        %session_id,
                        %proposal_id,
                        error = %err,
                        "failed to load session for post-apply continuation"
                    );
                }
            }
        }
    }

    Ok(Json(serde_json::json!({
        "proposal": {
            "id": proposal.id,
            "path": proposal.path,
            "commit_message": proposal.commit_message,
            "old_content": proposal.old_content,
            "new_content": proposal.new_content,
            "simulation_actions": proposal.simulation_actions,
            "status": proposal.status,
            "commit_hash": proposal.commit_hash,
            "created_at": proposal.created_at,
            "resolved_at": proposal.resolved_at,
            "current_matches_base": false,
        },
        "outcome": outcome,
        "continuation": continuation,
    })))
}

pub async fn dismiss_agent_proposal(
    State(rt): State<KernelRuntime>,
    Path(id): Path<String>,
) -> ApiResult<impl IntoResponse> {
    let proposal_id = parse_uuid_param(&id, "proposal id")?;
    let proposal = rt
        .dismiss_config_proposal(proposal_id)
        .await
        .map_err(|err| match err {
            ProposalApplyError::NotFound => ApiError::not_found("proposal not found"),
            ProposalApplyError::BadRequest(msg) => ApiError::bad_request(msg),
            ProposalApplyError::Conflict(msg) => ApiError::conflict(msg),
            ProposalApplyError::Internal(msg) => ApiError::internal(msg),
        })?;
    let current_matches_base = rt.proposal_base_matches(&proposal);
    Ok(Json(serde_json::json!({
        "id": proposal.id,
        "path": proposal.path,
        "commit_message": proposal.commit_message,
        "old_content": proposal.old_content,
        "new_content": proposal.new_content,
        "simulation_actions": proposal.simulation_actions,
        "status": proposal.status,
        "commit_hash": proposal.commit_hash,
        "created_at": proposal.created_at,
        "resolved_at": proposal.resolved_at,
        "current_matches_base": current_matches_base,
    })))
}
