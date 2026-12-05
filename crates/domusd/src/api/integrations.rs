use std::net::IpAddr;
use std::time::{Duration, Instant};

use axum::Json;
use axum::extract::{Path, State};
use axum::response::IntoResponse;
use domus_agent::{AgentAutonomy, KernelBackend};
use domus_core::GitMode;
use domus_drivers::{
    SmartHqLoginOutcome, extract_oauth_code, nest_oauth_authorize_url, nest_oauth_exchange_code,
    sdm_list_devices, short_device_id, smarthq_login_start,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use toml_edit::{ArrayOfTables, DocumentMut, Item, Table, value};
use uuid::Uuid;

use super::error::{ApiError, ApiResult};
use crate::runtime::{AppleTvPairingSession, KernelRuntime};

// ---------------------------------------------------------------------------
// Integration Status Summary (configured bridges + live driver health)
// ---------------------------------------------------------------------------

#[derive(Serialize)]
pub struct ConfiguredIntegration {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub summary: String,
    pub status: String,
    pub message: Option<String>,
    pub target_id: Option<String>,
    pub host: Option<String>,
    pub project_id: Option<String>,
    pub region: Option<String>,
    pub has_saved_credentials: Option<bool>,
}

fn driver_status_str(s: domus_core::DriverStatus) -> &'static str {
    match s {
        domus_core::DriverStatus::Healthy => "healthy",
        domus_core::DriverStatus::Degraded => "degraded",
        domus_core::DriverStatus::Unreachable => "unreachable",
        domus_core::DriverStatus::AuthExpired => "auth_expired",
    }
}

pub async fn integrations_status(State(rt): State<KernelRuntime>) -> impl IntoResponse {
    let st = rt.state.read().await;
    let cfg = &st.config.bridges;
    let drivers = &st.drivers;
    let mut configured = Vec::new();

    for atv in &cfg.apple_tv {
        let health_key = format!("apple_tv:{}", atv.id);
        let health = drivers.get(&health_key);
        let has_comp =
            atv.companion_credentials_env.is_some() || atv.companion_credentials_file.is_some();
        let has_ap =
            atv.airplay_credentials_env.is_some() || atv.airplay_credentials_file.is_some();
        let proto_summary = match (has_comp, has_ap) {
            (true, true) => "Remote & Now Playing",
            (true, false) => "Remote control only",
            (false, true) => "Now Playing only",
            (false, false) => "Not paired yet",
        };
        configured.push(ConfiguredIntegration {
            id: health_key,
            kind: "apple_tv".to_string(),
            name: format!("Apple TV ({})", atv.id.replace('_', " ")),
            summary: format!("{} · {proto_summary}", atv.host),
            status: health
                .map(|h| driver_status_str(h.status).to_string())
                .unwrap_or_else(|| "connecting".to_string()),
            message: health.and_then(|h| h.message.clone()),
            target_id: Some(atv.id.clone()),
            host: Some(atv.host.clone()),
            project_id: None,
            region: None,
            has_saved_credentials: None,
        });
    }

    if let Some(nest) = &cfg.nest_sdm {
        let health = drivers.get("nest_sdm");
        configured.push(ConfiguredIntegration {
            id: "nest_sdm".to_string(),
            kind: "nest_sdm".to_string(),
            name: "Google Nest".to_string(),
            summary: "Thermostats & climate".to_string(),
            status: health
                .map(|h| driver_status_str(h.status).to_string())
                .unwrap_or_else(|| "connecting".to_string()),
            message: health.and_then(|h| h.message.clone()),
            target_id: None,
            host: None,
            project_id: Some(nest.project_id.clone()),
            region: None,
            has_saved_credentials: None,
        });
    }

    if let Some(shq) = &cfg.smarthq {
        let health = drivers.get("smarthq");
        let saved_secrets = rt.store.load_all_secrets().await.unwrap_or_default();
        let has_saved = saved_secrets
            .get(SMARTHQ_EMAIL_SECRET)
            .is_some_and(|v| !v.trim().is_empty())
            && saved_secrets
                .get(SMARTHQ_PASSWORD_SECRET)
                .is_some_and(|v| !v.is_empty());
        configured.push(ConfiguredIntegration {
            id: "smarthq".to_string(),
            kind: "smarthq".to_string(),
            name: "GE Profile / SmartHQ".to_string(),
            summary: format!("Ovens & appliances ({})", shq.region),
            status: health
                .map(|h| driver_status_str(h.status).to_string())
                .unwrap_or_else(|| "connecting".to_string()),
            message: health.and_then(|h| h.message.clone()),
            target_id: None,
            host: None,
            project_id: None,
            region: Some(shq.region.clone()),
            has_saved_credentials: Some(has_saved),
        });
    }

    Json(json!({ "configured": configured }))
}

// ---------------------------------------------------------------------------
// Driver Secrets Vault (SQLite-backed, write-only values)
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
pub struct UpsertSecretRequest {
    value: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default = "default_true")]
    reload: bool,
}

fn default_true() -> bool {
    true
}

pub async fn list_secrets(State(rt): State<KernelRuntime>) -> ApiResult<impl IntoResponse> {
    let secrets = rt
        .store
        .list_secrets()
        .await
        .map_err(|err| ApiError::internal(err.to_string()))?;
    Ok(Json(json!({ "secrets": secrets })))
}

pub async fn upsert_secret(
    State(rt): State<KernelRuntime>,
    Path(name): Path<String>,
    Json(req): Json<UpsertSecretRequest>,
) -> ApiResult<impl IntoResponse> {
    let desc = req.description.as_deref().unwrap_or("");
    let record = rt
        .store
        .set_secret(&name, &req.value, desc)
        .await
        .map_err(|err| ApiError::bad_request(err.to_string()))?;
    rt.mark_bridges_dirty();
    if req.reload {
        let _ = rt.reload_config().await;
    }
    Ok(Json(json!({ "secret": record, "reloaded": req.reload })))
}

pub async fn delete_secret(
    State(rt): State<KernelRuntime>,
    Path(name): Path<String>,
) -> ApiResult<impl IntoResponse> {
    let deleted = rt
        .store
        .delete_secret(&name)
        .await
        .map_err(|err| ApiError::internal(err.to_string()))?;
    if !deleted {
        return Err(ApiError::not_found(format!("secret '{name}' not found")));
    }
    rt.mark_bridges_dirty();
    let _ = rt.reload_config().await;
    Ok(Json(json!({ "deleted": true })))
}

// ---------------------------------------------------------------------------
// Apple TV mDNS Discovery & Interactive PIN Pairing
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
pub struct AppleTvPairStartRequest {
    host: String,
    protocol: String,
    #[serde(default)]
    port: Option<u16>,
}

#[derive(Deserialize)]
pub struct AppleTvPairFinishRequest {
    session_id: String,
    pin: String,
    secret_name: String,
    #[serde(default)]
    client_name: Option<String>,
    #[serde(default)]
    target_id: Option<String>,
    #[serde(default)]
    host: Option<String>,
    #[serde(default)]
    configure_bridge: bool,
}

pub async fn discover_apple_tvs() -> ApiResult<impl IntoResponse> {
    let devices = atv::discover(Duration::from_secs(3))
        .await
        .map_err(|err| ApiError::internal(format!("mDNS discovery failed: {err}")))?;
    Ok(Json(json!({ "devices": devices })))
}

pub async fn apple_tv_pair_start(
    State(rt): State<KernelRuntime>,
    Json(req): Json<AppleTvPairStartRequest>,
) -> ApiResult<impl IntoResponse> {
    let host = req.host.trim().to_string();
    if host.is_empty() {
        return Err(ApiError::bad_request("host must not be empty"));
    }
    let proto = req.protocol.trim().to_ascii_lowercase();
    let (session, port) = match proto.as_str() {
        "companion" => {
            let port = match req.port {
                Some(p) => p,
                None => {
                    let ip: IpAddr = host.parse().map_err(|_| {
                        ApiError::bad_request(
                            "pass an IPv4 address or explicit Companion port to start pairing",
                        )
                    })?;
                    atv::resolve_companion_port(ip, Duration::from_secs(3))
                        .await
                        .map_err(|err| ApiError::bad_request(err.to_string()))?
                        .ok_or_else(|| {
                            ApiError::bad_request(format!(
                                "could not discover _companion-link._tcp port for {host}"
                            ))
                        })?
                }
            };
            let pairing = atv::CompanionPairing::start(&host, port)
                .await
                .map_err(|err| {
                    ApiError::bad_request(format!("Companion pairing start failed: {err}"))
                })?;
            (AppleTvPairingSession::Companion(pairing), port)
        }
        "airplay" => {
            let port = req.port.unwrap_or(7000);
            let pairing = atv::AirPlayPairing::start(&host, port)
                .await
                .map_err(|err| {
                    ApiError::bad_request(format!("AirPlay pairing start failed: {err}"))
                })?;
            (AppleTvPairingSession::AirPlay(pairing), port)
        }
        other => {
            return Err(ApiError::bad_request(format!(
                "protocol must be 'companion' or 'airplay' (got '{other}')"
            )));
        }
    };

    let session_id = Uuid::now_v7().to_string();
    {
        let mut sessions = rt.pairing_sessions.lock().await;
        sessions.prune_expired();
        sessions
            .apple_tv
            .insert(session_id.clone(), (Instant::now(), session));
    }

    Ok(Json(json!({
        "session_id": session_id,
        "protocol": proto,
        "port": port,
    })))
}

pub async fn apple_tv_pair_finish(
    State(rt): State<KernelRuntime>,
    Json(req): Json<AppleTvPairFinishRequest>,
) -> ApiResult<impl IntoResponse> {
    let pin = req.pin.trim();
    if pin.is_empty() {
        return Err(ApiError::bad_request("PIN must not be empty"));
    }
    let session = {
        let mut sessions = rt.pairing_sessions.lock().await;
        sessions.prune_expired();
        sessions
            .apple_tv
            .remove(req.session_id.trim())
            .map(|(_, s)| s)
    }
    .ok_or_else(|| ApiError::not_found("pairing session expired or not found; start again"))?;

    let client_name = req
        .client_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("domusd");

    let (protocol, creds) = match session {
        AppleTvPairingSession::Companion(p) => (
            "companion",
            p.finish(pin, client_name).await.map_err(|err| {
                ApiError::bad_request(format!("Companion PIN verify failed: {err}"))
            })?,
        ),
        AppleTvPairingSession::AirPlay(p) => (
            "airplay",
            p.finish(pin, Some(client_name)).await.map_err(|err| {
                ApiError::bad_request(format!("AirPlay PIN verify failed: {err}"))
            })?,
        ),
    };

    let secret_name = req.secret_name.trim().to_string();
    rt.store
        .set_secret(
            &secret_name,
            &creds.to_credential_string(),
            &format!("Apple TV {protocol} HAP credentials"),
        )
        .await
        .map_err(|err| ApiError::bad_request(err.to_string()))?;
    rt.mark_bridges_dirty();

    let mut configured = false;
    if req.configure_bridge
        && let (Some(target_id), Some(host)) = (
            req.target_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty()),
            req.host.as_deref().map(str::trim).filter(|s| !s.is_empty()),
        )
    {
        configured = maybe_update_domusd_toml(
            &rt,
            &format!("feat(apple_tv): configure {target_id} ({protocol})"),
            |doc| upsert_apple_tv_bridge(doc, target_id, host, protocol, &secret_name, client_name),
        )
        .await?;
    }
    if !configured {
        let _ = rt.reload_config().await;
    }

    Ok(Json(json!({
        "status": "paired",
        "protocol": protocol,
        "secret_name": secret_name,
        "configured": configured,
    })))
}

// ---------------------------------------------------------------------------
// GE Profile / SmartHQ Interactive Login + MFA
// ---------------------------------------------------------------------------

const SMARTHQ_EMAIL_SECRET: &str = "DOMUSD_SMARTHQ_EMAIL";
const SMARTHQ_PASSWORD_SECRET: &str = "DOMUSD_SMARTHQ_PASSWORD";

#[derive(Deserialize)]
pub struct SmartHqLoginRequest {
    #[serde(default)]
    email: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    use_saved_credentials: bool,
    #[serde(default = "default_true")]
    save_credentials: bool,
    #[serde(default = "default_smarthq_region")]
    region: String,
    #[serde(default = "default_smarthq_secret_name")]
    secret_name: String,
    #[serde(default = "default_true")]
    configure_bridge: bool,
}

#[derive(Deserialize)]
pub struct SmartHqMfaRequest {
    session_id: String,
    code: String,
    #[serde(default = "default_smarthq_region")]
    region: String,
    #[serde(default = "default_smarthq_secret_name")]
    secret_name: String,
    #[serde(default = "default_true")]
    configure_bridge: bool,
}

fn default_smarthq_region() -> String {
    "US".to_string()
}

fn default_smarthq_secret_name() -> String {
    "DOMUSD_SMARTHQ_REFRESH_TOKEN".to_string()
}

pub async fn smarthq_login(
    State(rt): State<KernelRuntime>,
    Json(req): Json<SmartHqLoginRequest>,
) -> ApiResult<impl IntoResponse> {
    let (email, password, from_saved) =
        if req.use_saved_credentials || (req.email.trim().is_empty() && req.password.is_empty()) {
            let saved = rt
                .store
                .load_all_secrets()
                .await
                .map_err(|err| ApiError::internal(err.to_string()))?;
            let email = saved
                .get(SMARTHQ_EMAIL_SECRET)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    ApiError::bad_request(
                        "No saved SmartHQ email found — enter your email and password to sign in.",
                    )
                })?;
            let password = saved
            .get(SMARTHQ_PASSWORD_SECRET)
            .cloned()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                ApiError::bad_request(
                    "No saved SmartHQ password found — enter your email and password to sign in.",
                )
            })?;
            (email, password, true)
        } else {
            let email = req.email.trim().to_string();
            if email.is_empty() || req.password.is_empty() {
                return Err(ApiError::bad_request(
                    "SmartHQ email and password are required",
                ));
            }
            (email, req.password.clone(), false)
        };
    let region = if req.region.eq_ignore_ascii_case("EU") {
        "EU"
    } else {
        "US"
    };

    let outcome = smarthq_login_start(&email, &password, region)
        .await
        .map_err(|err| ApiError::bad_request(err.to_string()))?;

    // Credentials were accepted by GE; save them for silent re-login and one-click reconnect.
    if !from_saved && req.save_credentials {
        let _ = rt
            .store
            .set_secret(
                SMARTHQ_EMAIL_SECRET,
                &email,
                "GE SmartHQ account email (saved for auto-reconnect)",
            )
            .await;
        let _ = rt
            .store
            .set_secret(
                SMARTHQ_PASSWORD_SECRET,
                &password,
                "GE SmartHQ account password (saved for auto-reconnect)",
            )
            .await;
    }

    match outcome {
        SmartHqLoginOutcome::Authenticated(tok) => {
            let refresh_token = tok.refresh_token.ok_or_else(|| {
                ApiError::internal("SmartHQ login did not return a refresh_token")
            })?;
            rt.seed_smarthq_access_token(tok.access_token, tok.expires_in)
                .await;
            let configured = finalize_smarthq_auth(
                &rt,
                &req.secret_name,
                &refresh_token,
                region,
                req.configure_bridge,
            )
            .await?;
            Ok(Json(json!({
                "status": "authenticated",
                "secret_name": req.secret_name.trim(),
                "configured": configured,
            })))
        }
        SmartHqLoginOutcome::MfaRequired {
            mut session,
            methods,
        } => {
            let method = methods
                .first()
                .cloned()
                .unwrap_or_else(|| "email".to_string());
            session.send_code(&method).await.map_err(|err| {
                ApiError::bad_request(format!("failed to send SmartHQ MFA code: {err}"))
            })?;
            let session_id = Uuid::now_v7().to_string();
            {
                let mut sessions = rt.pairing_sessions.lock().await;
                sessions.prune_expired();
                sessions
                    .smarthq_mfa
                    .insert(session_id.clone(), (Instant::now(), session));
            }
            Ok(Json(json!({
                "status": "mfa_required",
                "session_id": session_id,
                "method": method,
                "methods": methods,
            })))
        }
    }
}

pub async fn smarthq_mfa_submit(
    State(rt): State<KernelRuntime>,
    Json(req): Json<SmartHqMfaRequest>,
) -> ApiResult<impl IntoResponse> {
    let code = req.code.trim();
    if code.is_empty() {
        return Err(ApiError::bad_request("MFA verification code is required"));
    }
    let mut session = {
        let mut sessions = rt.pairing_sessions.lock().await;
        sessions.prune_expired();
        sessions
            .smarthq_mfa
            .remove(req.session_id.trim())
            .map(|(_, s)| s)
    }
    .ok_or_else(|| {
        ApiError::not_found("SmartHQ MFA session expired or not found; sign in again")
    })?;

    let tok = match session.submit_code(code).await {
        Ok(t) => t,
        Err(err) => {
            // Put session back so the user can retry a mistyped code without re-logging in.
            let mut sessions = rt.pairing_sessions.lock().await;
            sessions
                .smarthq_mfa
                .insert(req.session_id.trim().to_string(), (Instant::now(), session));
            return Err(ApiError::bad_request(err.to_string()));
        }
    };

    let refresh_token = tok
        .refresh_token
        .ok_or_else(|| ApiError::internal("SmartHQ MFA did not return a refresh_token"))?;
    rt.seed_smarthq_access_token(tok.access_token, tok.expires_in)
        .await;
    let region = if req.region.eq_ignore_ascii_case("EU") {
        "EU"
    } else {
        "US"
    };
    let configured = finalize_smarthq_auth(
        &rt,
        &req.secret_name,
        &refresh_token,
        region,
        req.configure_bridge,
    )
    .await?;

    Ok(Json(json!({
        "status": "authenticated",
        "secret_name": req.secret_name.trim(),
        "configured": configured,
    })))
}

async fn finalize_smarthq_auth(
    rt: &KernelRuntime,
    secret_name: &str,
    refresh_token: &str,
    region: &str,
    configure_bridge: bool,
) -> ApiResult<bool> {
    let key = secret_name.trim();
    rt.store
        .set_secret(key, refresh_token, "GE SmartHQ OAuth2 refresh token")
        .await
        .map_err(|err| ApiError::bad_request(err.to_string()))?;
    rt.mark_bridges_dirty();

    let configured = if configure_bridge {
        maybe_update_domusd_toml(rt, "feat(smarthq): configure SmartHQ bridge", |doc| {
            upsert_smarthq_bridge(doc, region, key)
        })
        .await?
    } else {
        false
    };
    if !configured {
        let _ = rt.reload_config().await;
    }
    Ok(configured)
}

// ---------------------------------------------------------------------------
// Google Nest SDM OAuth Flow
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
pub struct NestAuthorizeRequest {
    project_id: String,
    #[serde(default)]
    client_id: Option<String>,
    #[serde(default)]
    client_secret: Option<String>,
    #[serde(default = "default_nest_redirect_uri")]
    redirect_uri: String,
}

#[derive(Deserialize)]
pub struct NestExchangeRequest {
    project_id: String,
    #[serde(default = "default_nest_redirect_uri")]
    redirect_uri: String,
    code_or_url: String,
    #[serde(default = "default_true")]
    configure_bridge: bool,
}

#[derive(Serialize)]
struct NestDiscoveredDevice {
    device_id: String,
    device_type: String,
    display_name: String,
}

fn default_nest_redirect_uri() -> String {
    "https://www.google.com".to_string()
}

pub async fn nest_authorize(
    State(rt): State<KernelRuntime>,
    Json(req): Json<NestAuthorizeRequest>,
) -> ApiResult<impl IntoResponse> {
    let project_id = req.project_id.trim();
    if project_id.is_empty() {
        return Err(ApiError::bad_request("project_id is required"));
    }
    if let Some(cid) = req
        .client_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        rt.store
            .set_secret(
                "DOMUSD_NEST_CLIENT_ID",
                cid,
                "Google Nest SDM OAuth client ID",
            )
            .await
            .map_err(|err| ApiError::bad_request(err.to_string()))?;
    }
    if let Some(csec) = req
        .client_secret
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        rt.store
            .set_secret(
                "DOMUSD_NEST_CLIENT_SECRET",
                csec,
                "Google Nest SDM OAuth client secret",
            )
            .await
            .map_err(|err| ApiError::bad_request(err.to_string()))?;
    }

    let client_id = resolve_store_or_env(&rt, "DOMUSD_NEST_CLIENT_ID")
        .await
        .ok_or_else(|| {
            ApiError::bad_request("client_id is required (not yet stored in secrets or env)")
        })?;
    let redirect_uri = req.redirect_uri.trim().trim_end_matches('/');
    let authorize_url = nest_oauth_authorize_url(project_id, &client_id, redirect_uri);

    Ok(Json(json!({
        "authorize_url": authorize_url,
        "redirect_uri": redirect_uri,
    })))
}

pub async fn nest_exchange(
    State(rt): State<KernelRuntime>,
    Json(req): Json<NestExchangeRequest>,
) -> ApiResult<impl IntoResponse> {
    let project_id = req.project_id.trim();
    if project_id.is_empty() {
        return Err(ApiError::bad_request("project_id is required"));
    }
    let client_id = resolve_store_or_env(&rt, "DOMUSD_NEST_CLIENT_ID")
        .await
        .ok_or_else(|| ApiError::bad_request("DOMUSD_NEST_CLIENT_ID is not stored yet"))?;
    let client_secret = resolve_store_or_env(&rt, "DOMUSD_NEST_CLIENT_SECRET")
        .await
        .ok_or_else(|| ApiError::bad_request("DOMUSD_NEST_CLIENT_SECRET is not stored yet"))?;

    let code = extract_oauth_code(&req.code_or_url)
        .map_err(|err| ApiError::bad_request(err.to_string()))?;
    let redirect_uri = req.redirect_uri.trim().trim_end_matches('/');

    let (access_token, refresh_token) =
        nest_oauth_exchange_code(&client_id, &client_secret, redirect_uri, &code)
            .await
            .map_err(|err| ApiError::bad_request(err.to_string()))?;

    rt.store
        .set_secret(
            "DOMUSD_NEST_REFRESH_TOKEN",
            &refresh_token,
            "Google Nest SDM OAuth refresh token",
        )
        .await
        .map_err(|err| ApiError::bad_request(err.to_string()))?;

    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap_or_default();
    let devices: Vec<NestDiscoveredDevice> = sdm_list_devices(&http, project_id, &access_token)
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|d| {
            let short = short_device_id(&d.name).to_string();
            let display = d
                .parent_relations
                .first()
                .and_then(|r| r.display_name.clone())
                .unwrap_or_else(|| short.clone());
            NestDiscoveredDevice {
                device_id: short,
                device_type: d.device_type,
                display_name: display,
            }
        })
        .collect();

    rt.mark_bridges_dirty();
    let configured = if req.configure_bridge {
        maybe_update_domusd_toml(&rt, "feat(nest_sdm): configure Nest SDM bridge", |doc| {
            upsert_nest_bridge(doc, project_id)
        })
        .await?
    } else {
        false
    };
    if !configured {
        let _ = rt.reload_config().await;
    }

    Ok(Json(json!({
        "status": "authenticated",
        "devices": devices,
        "configured": configured,
    })))
}

async fn resolve_store_or_env(rt: &KernelRuntime, name: &str) -> Option<String> {
    if let Ok(Some(v)) = rt.store.get_secret(name).await
        && !v.trim().is_empty()
    {
        return Some(v.trim().to_string());
    }
    std::env::var(name)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

// ---------------------------------------------------------------------------
// Comment-preserving `domusd.toml` bridge upsert helpers
// ---------------------------------------------------------------------------

async fn maybe_update_domusd_toml<F>(
    rt: &KernelRuntime,
    commit_msg: &str,
    mutate: F,
) -> ApiResult<bool>
where
    F: FnOnce(&mut DocumentMut),
{
    let git_mode = rt.state.read().await.config.git_mode;
    if git_mode == GitMode::Readonly {
        return Ok(false);
    }
    let path = rt.config_dir.join("domusd.toml");
    let raw = std::fs::read_to_string(&path)
        .map_err(|err| ApiError::internal(format!("reading domusd.toml: {err}")))?;
    let mut doc = raw
        .parse::<DocumentMut>()
        .map_err(|err| ApiError::internal(format!("parsing domusd.toml: {err}")))?;
    mutate(&mut doc);
    KernelBackend::write_config_file(
        rt,
        "domusd.toml".to_string(),
        doc.to_string(),
        commit_msg.to_string(),
        AgentAutonomy::Direct,
    )
    .await
    .map_err(|err| ApiError::bad_request(err.to_string()))?;
    Ok(true)
}

fn ensure_bridges_table(doc: &mut DocumentMut) -> &mut Table {
    if !doc.contains_key("bridges") {
        let mut t = Table::new();
        t.set_implicit(true);
        doc["bridges"] = Item::Table(t);
    }
    doc["bridges"]
        .as_table_mut()
        .expect("bridges is a TOML table")
}

fn upsert_smarthq_bridge(doc: &mut DocumentMut, region: &str, secret_name: &str) {
    let bridges = ensure_bridges_table(doc);
    let mut tbl = Table::new();
    tbl["region"] = value(region);
    tbl["refresh_token_env"] = value(secret_name);
    bridges["smarthq"] = Item::Table(tbl);
}

fn upsert_nest_bridge(doc: &mut DocumentMut, project_id: &str) {
    let bridges = ensure_bridges_table(doc);
    let mut tbl = Table::new();
    tbl["project_id"] = value(project_id);
    tbl["client_id_env"] = value("DOMUSD_NEST_CLIENT_ID");
    tbl["client_secret_env"] = value("DOMUSD_NEST_CLIENT_SECRET");
    tbl["refresh_token_env"] = value("DOMUSD_NEST_REFRESH_TOKEN");
    tbl["poll_interval_secs"] = value(60i64);
    bridges["nest_sdm"] = Item::Table(tbl);
}

fn upsert_apple_tv_bridge(
    doc: &mut DocumentMut,
    target_id: &str,
    host: &str,
    protocol: &str,
    secret_name: &str,
    client_name: &str,
) {
    let bridges = ensure_bridges_table(doc);
    if !bridges.contains_key("apple_tv") {
        bridges["apple_tv"] = Item::ArrayOfTables(ArrayOfTables::new());
    }
    let Some(arr) = bridges["apple_tv"].as_array_of_tables_mut() else {
        return;
    };
    let cred_key = if protocol == "airplay" {
        "airplay_credentials_env"
    } else {
        "companion_credentials_env"
    };
    for existing in arr.iter_mut() {
        if existing
            .get("id")
            .and_then(|v| v.as_str())
            .is_some_and(|id| id == target_id)
        {
            existing["host"] = value(host);
            existing[cred_key] = value(secret_name);
            return;
        }
    }
    let mut tbl = Table::new();
    tbl["id"] = value(target_id);
    tbl["host"] = value(host);
    tbl["airplay_port"] = value(7000i64);
    tbl[cred_key] = value(secret_name);
    tbl["client_name"] = value(client_name);
    tbl["poll_interval_secs"] = value(15i64);
    arr.push(tbl);
}
