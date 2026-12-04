//! Google Smart Device Management (SDM) driver for Nest thermostats.
//!
//! Uses direct SDM REST polling (no fragile GCP Pub/Sub subscription lifecycle)
//! with proactive OAuth 2.0 access-token refresh, automatic retry on `401`, and
//! optional refresh-token rotation persistence.
//!
//! For durable indefinite refresh tokens on personal `@gmail.com` accounts,
//! ensure your Google Cloud OAuth consent screen (`Google Auth Platform ->
//! Audience`) is set to **In Production** (not `Testing`, which hard-expires
//! refresh tokens after 7 days).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use chrono::Utc;
use domus_core::{
    DiscoveredDevice, DriverHealth, DriverStatus, TraitKind, TraitValue, ValueQuality,
};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::{Mutex, Notify, RwLock, mpsc};
use tracing::{debug, info, warn};

use crate::DriverEvent;

const GOOGLE_OAUTH_TOKEN_URL: &str = "https://www.googleapis.com/oauth2/v4/token";
const SDM_API_BASE: &str = "https://smartdevicemanagement.googleapis.com/v1";
const SDM_SCOPE: &str = "https://www.googleapis.com/auth/sdm.service";

/// Configuration for the Google Nest SDM bridge.
#[derive(Debug, Clone)]
pub struct NestSdmOptions {
    pub project_id: String,
    pub client_id: String,
    pub client_secret: String,
    pub refresh_token: String,
    /// Optional path to persist a rotated `refresh_token` if Google ever returns one.
    pub refresh_token_file: Option<PathBuf>,
    pub poll_interval_secs: u64,
}

#[derive(Debug, Clone)]
struct CachedDeviceMeta {
    full_name: String,
    mode: String,
    eco_active: bool,
}

struct TokenState {
    access_token: Option<String>,
    expires_at: Option<Instant>,
    refresh_token: String,
}

/// Shared OAuth + SDM command handle for dispatching climate commands.
#[derive(Clone)]
pub struct NestSdmCommandHandle {
    http: reqwest::Client,
    project_id: String,
    client_id: String,
    client_secret: String,
    refresh_token_file: Option<PathBuf>,
    tokens: Arc<Mutex<TokenState>>,
    devices: Arc<RwLock<HashMap<String, CachedDeviceMeta>>>,
    poll_now: Arc<Notify>,
}

#[derive(Debug, Deserialize)]
struct OAuthTokenResponse {
    access_token: String,
    #[serde(default = "default_expires_in")]
    expires_in: u64,
    #[serde(default)]
    refresh_token: Option<String>,
}

fn default_expires_in() -> u64 {
    3600
}

#[derive(Debug, Clone, Deserialize)]
pub struct SdmDevice {
    pub name: String,
    #[serde(rename = "type", default)]
    pub device_type: String,
    #[serde(default)]
    pub traits: serde_json::Map<String, Value>,
    #[serde(rename = "parentRelations", default)]
    pub parent_relations: Vec<SdmParentRelation>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SdmParentRelation {
    #[serde(rename = "displayName", default)]
    pub display_name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SdmDevicesListResponse {
    #[serde(default)]
    devices: Vec<SdmDevice>,
}

/// Extract the short device ID (final path segment) from an SDM resource name
/// `enterprises/<project>/devices/<device_id>`.
pub fn short_device_id(full_name: &str) -> &str {
    full_name.rsplit('/').next().unwrap_or(full_name)
}

/// Build the Google Partner Connections OAuth authorization URL for SDM.
pub fn nest_oauth_authorize_url(project_id: &str, client_id: &str, redirect_uri: &str) -> String {
    format!(
        "https://nestservices.google.com/partnerconnections/{project_id}/auth\
         ?redirect_uri={redirect}\
         &access_type=offline\
         &prompt=consent\
         &client_id={client}\
         &response_type=code\
         &scope={scope}",
        redirect = percent_encode(redirect_uri),
        client = percent_encode(client_id),
        scope = percent_encode(SDM_SCOPE),
    )
}

/// Extract the `code` query parameter from either a full redirect URL or a bare code string.
pub fn extract_oauth_code(input: &str) -> Result<String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        bail!("empty OAuth authorization code or redirect URL");
    }
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        let query = trimmed
            .split_once('?')
            .map(|(_, q)| q)
            .unwrap_or_default()
            .split('#')
            .next()
            .unwrap_or_default();
        for pair in query.split('&') {
            if let Some((k, v)) = pair.split_once('=')
                && k == "code"
            {
                let decoded = percent_decode(v);
                if !decoded.is_empty() {
                    return Ok(decoded);
                }
            }
        }
        bail!("redirect URL does not contain a `code=` query parameter");
    }
    Ok(trimmed.to_string())
}

/// Exchange an OAuth authorization code for `(access_token, refresh_token)`.
pub async fn nest_oauth_exchange_code(
    client_id: &str,
    client_secret: &str,
    redirect_uri: &str,
    code: &str,
) -> Result<(String, String)> {
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()?;
    let body = encode_form_body(&[
        ("client_id", client_id),
        ("client_secret", client_secret),
        ("code", code),
        ("grant_type", "authorization_code"),
        ("redirect_uri", redirect_uri),
    ]);
    let resp = http
        .post(GOOGLE_OAUTH_TOKEN_URL)
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body(body)
        .send()
        .await
        .context("exchanging Google OAuth authorization code")?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        bail!("Google OAuth token exchange failed (HTTP {status}): {text}");
    }
    let tok: OAuthTokenResponse =
        serde_json::from_str(&text).context("parsing Google OAuth token response")?;
    let refresh = tok.refresh_token.ok_or_else(|| {
        anyhow::anyhow!(
            "Google did not return a refresh_token (ensure access_type=offline & prompt=consent)"
        )
    })?;
    Ok((tok.access_token, refresh))
}

/// List SDM devices using a bearer access token (used by both the driver and `domusctl nest-auth`).
pub async fn sdm_list_devices(
    http: &reqwest::Client,
    project_id: &str,
    access_token: &str,
) -> Result<Vec<SdmDevice>> {
    let url = format!("{SDM_API_BASE}/enterprises/{project_id}/devices");
    let resp = http
        .get(&url)
        .bearer_auth(access_token)
        .send()
        .await
        .context("requesting SDM devices list")?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        bail!("SDM devices list failed (HTTP {status}): {text}");
    }
    let parsed: SdmDevicesListResponse =
        serde_json::from_str(&text).context("parsing SDM devices list")?;
    Ok(parsed.devices)
}

/// Map an SDM thermostat JSON device into `domusd` `TraitValue`s + quality + cached metadata.
pub fn parse_sdm_thermostat(dev: &SdmDevice) -> (Vec<TraitValue>, ValueQuality, String, bool) {
    let connectivity = dev
        .traits
        .get("sdm.devices.traits.Connectivity")
        .and_then(|t| t.get("status"))
        .and_then(Value::as_str)
        .unwrap_or("ONLINE");
    let quality = if connectivity.eq_ignore_ascii_case("OFFLINE") {
        ValueQuality::Unavailable
    } else {
        ValueQuality::Ok
    };

    let current_temp_c = dev
        .traits
        .get("sdm.devices.traits.Temperature")
        .and_then(|t| t.get("ambientTemperatureCelsius"))
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite())
        .map(|v| v as f32);

    let humidity_pct = dev
        .traits
        .get("sdm.devices.traits.Humidity")
        .and_then(|t| t.get("ambientHumidityPercent"))
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite())
        .map(|v| v as f32);

    let raw_mode = dev
        .traits
        .get("sdm.devices.traits.ThermostatMode")
        .and_then(|t| t.get("mode"))
        .and_then(Value::as_str)
        .unwrap_or("OFF");
    let mode = sdm_mode_to_domus(raw_mode).to_string();

    let eco = dev.traits.get("sdm.devices.traits.ThermostatEco");
    let eco_active = eco
        .and_then(|t| t.get("mode"))
        .and_then(Value::as_str)
        .is_some_and(|m| m.eq_ignore_ascii_case("MANUAL_ECO"));

    let sp = dev
        .traits
        .get("sdm.devices.traits.ThermostatTemperatureSetpoint");
    let heat_sp = sp
        .and_then(|t| t.get("heatCelsius"))
        .and_then(Value::as_f64)
        .or_else(|| {
            eco_active
                .then(|| {
                    eco.and_then(|t| t.get("heatCelsius"))
                        .and_then(Value::as_f64)
                })
                .flatten()
        })
        .filter(|v| v.is_finite())
        .map(|v| v as f32);
    let cool_sp = sp
        .and_then(|t| t.get("coolCelsius"))
        .and_then(Value::as_f64)
        .or_else(|| {
            eco_active
                .then(|| {
                    eco.and_then(|t| t.get("coolCelsius"))
                        .and_then(Value::as_f64)
                })
                .flatten()
        })
        .filter(|v| v.is_finite())
        .map(|v| v as f32);

    let target_temp_c = match mode.as_str() {
        "heat" => heat_sp.or(cool_sp),
        "cool" => cool_sp.or(heat_sp),
        "heat_cool" => match (heat_sp, cool_sp) {
            (Some(h), Some(c)) => Some((h + c) * 0.5),
            (Some(h), None) => Some(h),
            (None, Some(c)) => Some(c),
            (None, None) => None,
        },
        _ => None,
    };

    let mut values = vec![TraitValue::Climate {
        mode: mode.clone(),
        current_temp_c,
        target_temp_c,
    }];
    if humidity_pct.is_some() || current_temp_c.is_some() {
        values.push(TraitValue::AirQuality {
            temp_c: current_temp_c,
            humidity_pct,
            co2_ppm: None,
            voc_ppb: None,
            pm25_ugm3: None,
        });
    }
    (values, quality, mode, eco_active)
}

pub fn sdm_mode_to_domus(mode: &str) -> &'static str {
    match mode.trim().to_ascii_uppercase().as_str() {
        "HEAT" => "heat",
        "COOL" => "cool",
        "HEATCOOL" => "heat_cool",
        _ => "off",
    }
}

pub fn domus_mode_to_sdm(mode: &str) -> Result<&'static str> {
    match mode.trim().to_ascii_lowercase().as_str() {
        "off" => Ok("OFF"),
        "heat" => Ok("HEAT"),
        "cool" => Ok("COOL"),
        "heat_cool" | "auto" => Ok("HEATCOOL"),
        other => bail!("unsupported Nest SDM thermostat mode '{other}'"),
    }
}

impl NestSdmCommandHandle {
    async fn access_token(&self, force_refresh: bool) -> Result<String> {
        let mut st = self.tokens.lock().await;
        if !force_refresh
            && let Some(ref tok) = st.access_token
            && let Some(exp) = st.expires_at
            && Instant::now() + Duration::from_secs(120) < exp
        {
            return Ok(tok.clone());
        }

        let form_body = encode_form_body(&[
            ("client_id", self.client_id.as_str()),
            ("client_secret", self.client_secret.as_str()),
            ("refresh_token", st.refresh_token.as_str()),
            ("grant_type", "refresh_token"),
        ]);
        let resp = self
            .http
            .post(GOOGLE_OAUTH_TOKEN_URL)
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body(form_body)
            .send()
            .await
            .context("refreshing Google OAuth access token")?;
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            if body.contains("invalid_grant") {
                bail!(
                    "OAuth refresh token expired or revoked (invalid_grant) — verify GCP OAuth consent screen is set to 'In Production' (not 'Testing') and re-authorize with 'domusctl nest-auth'"
                );
            }
            bail!("Google OAuth token refresh failed (HTTP {status}): {body}");
        }
        let parsed: OAuthTokenResponse =
            serde_json::from_str(&body).context("parsing Google OAuth refresh response")?;
        st.access_token = Some(parsed.access_token.clone());
        st.expires_at = Some(Instant::now() + Duration::from_secs(parsed.expires_in.max(60)));
        if let Some(new_rt) = parsed.refresh_token
            && !new_rt.is_empty()
            && new_rt != st.refresh_token
        {
            st.refresh_token = new_rt.clone();
            if let Some(ref path) = self.refresh_token_file
                && let Err(err) = std::fs::write(path, format!("{new_rt}\n"))
            {
                warn!(path = %path.display(), error = %err, "failed to persist rotated Nest refresh token");
            }
        }
        Ok(parsed.access_token)
    }

    async fn execute_command(&self, full_name: &str, command: &str, params: Value) -> Result<()> {
        let url = format!("{SDM_API_BASE}/{full_name}:executeCommand");
        let payload = json!({
            "command": command,
            "params": params,
        });

        for attempt in 0..2 {
            let token = self.access_token(attempt == 1).await?;
            let resp = self
                .http
                .post(&url)
                .bearer_auth(&token)
                .json(&payload)
                .send()
                .await
                .with_context(|| format!("sending SDM command {command}"))?;
            let status = resp.status();
            if status == reqwest::StatusCode::UNAUTHORIZED && attempt == 0 {
                debug!("Nest SDM returned 401 on executeCommand; forcing token refresh");
                continue;
            }
            if !status.is_success() {
                let text = resp.text().await.unwrap_or_default();
                bail!("SDM executeCommand {command} failed (HTTP {status}): {text}");
            }
            return Ok(());
        }
        bail!("SDM executeCommand {command} failed after token refresh")
    }

    /// Resolve a device selector (short device ID or full `enterprises/.../devices/...` name).
    async fn resolve_device(&self, external_device: &str) -> (String, Option<CachedDeviceMeta>) {
        let short = short_device_id(external_device);
        let meta = self.devices.read().await.get(short).cloned();
        let full_name = meta
            .as_ref()
            .map(|m| m.full_name.clone())
            .unwrap_or_else(|| {
                if external_device.starts_with("enterprises/") {
                    external_device.to_string()
                } else {
                    format!("enterprises/{}/devices/{short}", self.project_id)
                }
            });
        (full_name, meta)
    }

    /// Apply a desired `Climate` mode and/or target temperature in °C.
    pub async fn set_climate(
        &self,
        external_device: &str,
        mode: &str,
        target_temp_c: Option<f32>,
    ) -> Result<()> {
        let sdm_mode = domus_mode_to_sdm(mode)?;
        let (full_name, meta) = self.resolve_device(external_device).await;

        // If Eco mode is active and we're setting a non-off mode/setpoint, disable Eco first
        // so SDM doesn't reject SetHeat/SetCool with FAILED_PRECONDITION.
        if sdm_mode != "OFF" && meta.as_ref().is_some_and(|m| m.eco_active) {
            self.execute_command(
                &full_name,
                "sdm.devices.commands.ThermostatEco.SetMode",
                json!({ "mode": "OFF" }),
            )
            .await?;
        }

        let current_mode = meta.as_ref().map(|m| m.mode.as_str());
        let desired_domus_mode = sdm_mode_to_domus(sdm_mode);
        if current_mode != Some(desired_domus_mode) || sdm_mode == "OFF" {
            self.execute_command(
                &full_name,
                "sdm.devices.commands.ThermostatMode.SetMode",
                json!({ "mode": sdm_mode }),
            )
            .await?;
        }

        if let Some(temp) = target_temp_c.filter(|t| t.is_finite())
            && sdm_mode != "OFF"
        {
            let temp_c = f64::from(temp.clamp(9.0, 32.0));
            match sdm_mode {
                "HEAT" => {
                    self.execute_command(
                        &full_name,
                        "sdm.devices.commands.ThermostatTemperatureSetpoint.SetHeat",
                        json!({ "heatCelsius": temp_c }),
                    )
                    .await?;
                }
                "COOL" => {
                    self.execute_command(
                        &full_name,
                        "sdm.devices.commands.ThermostatTemperatureSetpoint.SetCool",
                        json!({ "coolCelsius": temp_c }),
                    )
                    .await?;
                }
                "HEATCOOL" => {
                    let heat_c = (temp_c - 1.5).clamp(9.0, 30.0);
                    let cool_c = (temp_c + 1.5).clamp(heat_c + 1.5, 32.0);
                    self.execute_command(
                        &full_name,
                        "sdm.devices.commands.ThermostatTemperatureSetpoint.SetRange",
                        json!({ "heatCelsius": heat_c, "coolCelsius": cool_c }),
                    )
                    .await?;
                }
                _ => {}
            }
        }

        self.poll_now.notify_one();
        Ok(())
    }
}

/// Spawn the background Google Nest SDM REST poller and return its command handle.
pub fn spawn_nest_sdm_driver(
    opts: NestSdmOptions,
    tx: mpsc::Sender<DriverEvent>,
) -> (tokio::task::JoinHandle<()>, NestSdmCommandHandle) {
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap_or_default();
    let poll_now = Arc::new(Notify::new());
    let handle = NestSdmCommandHandle {
        http,
        project_id: opts.project_id.clone(),
        client_id: opts.client_id.clone(),
        client_secret: opts.client_secret.clone(),
        refresh_token_file: opts.refresh_token_file.clone(),
        tokens: Arc::new(Mutex::new(TokenState {
            access_token: None,
            expires_at: None,
            refresh_token: opts.refresh_token.clone(),
        })),
        devices: Arc::new(RwLock::new(HashMap::new())),
        poll_now: poll_now.clone(),
    };

    let poller = handle.clone();
    let poll_interval = Duration::from_secs(opts.poll_interval_secs.max(15));
    let task = tokio::spawn(async move {
        let mut ticker = tokio::time::interval(poll_interval);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        loop {
            let poll_res: Result<Vec<SdmDevice>> = async {
                for attempt in 0..2 {
                    let token = poller.access_token(attempt == 1).await?;
                    match sdm_list_devices(&poller.http, &poller.project_id, &token).await {
                        Ok(devs) => return Ok(devs),
                        Err(err) if attempt == 0 && err.to_string().contains("HTTP 401") => {
                            debug!("Nest SDM list_devices returned 401; forcing token refresh");
                            continue;
                        }
                        Err(err) => return Err(err),
                    }
                }
                bail!("SDM devices list failed after token refresh")
            }
            .await;

            match poll_res {
                Ok(devs) => {
                    let now = Utc::now();
                    let mut count = 0usize;
                    let mut cache = poller.devices.write().await;
                    for dev in &devs {
                        if !dev.device_type.ends_with("THERMOSTAT") {
                            continue;
                        }
                        count += 1;
                        let short_id = short_device_id(&dev.name).to_string();
                        let custom_name = dev
                            .traits
                            .get("sdm.devices.traits.Info")
                            .and_then(|t| t.get("customName"))
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty());
                        let room_name = dev
                            .parent_relations
                            .first()
                            .and_then(|r| r.display_name.as_deref())
                            .map(str::trim)
                            .filter(|s| !s.is_empty());
                        let display_name = match (room_name, custom_name) {
                            (Some(r), Some(c)) if !c.eq_ignore_ascii_case(r) => {
                                format!("{r} {c}")
                            }
                            (_, Some(c)) => c.to_string(),
                            (Some(r), None) => format!("{r} Thermostat"),
                            (None, None) => format!("Nest Thermostat {short_id}"),
                        };

                        let (values, quality, mode, eco_active) = parse_sdm_thermostat(dev);
                        cache.insert(
                            short_id.clone(),
                            CachedDeviceMeta {
                                full_name: dev.name.clone(),
                                mode,
                                eco_active,
                            },
                        );

                        let _ = tx
                            .send(DriverEvent::Discovery(DiscoveredDevice {
                                driver: "nest_sdm".to_string(),
                                external_id: short_id.clone(),
                                name: display_name,
                                manufacturer: Some("Google Nest".to_string()),
                                model: Some("Nest Thermostat (SDM)".to_string()),
                                suggested_traits: vec![TraitKind::Climate, TraitKind::AirQuality],
                                first_seen: now,
                                last_seen: now,
                            }))
                            .await;

                        let _ = tx
                            .send(DriverEvent::Observation {
                                driver: "nest_sdm".to_string(),
                                external_device: short_id,
                                values,
                                quality,
                            })
                            .await;
                    }
                    drop(cache);
                    info!(thermostats = count, "Nest SDM poll complete");
                    let _ = tx
                        .send(DriverEvent::Health(DriverHealth {
                            driver: "nest_sdm".to_string(),
                            status: DriverStatus::Healthy,
                            message: Some(format!("{count} thermostat(s) online")),
                            last_seen: Utc::now(),
                        }))
                        .await;
                }
                Err(err) => {
                    warn!(error = %err, "Nest SDM poll failed");
                    let _ = tx
                        .send(DriverEvent::Health(DriverHealth {
                            driver: "nest_sdm".to_string(),
                            status: DriverStatus::Degraded,
                            message: Some(err.to_string()),
                            last_seen: Utc::now(),
                        }))
                        .await;
                }
            }

            tokio::select! {
                _ = ticker.tick() => {}
                _ = poll_now.notified() => {
                    // Brief pause so Google SDM reflects the just-applied command.
                    tokio::time::sleep(Duration::from_millis(800)).await;
                }
            }
        }
    });

    (task, handle)
}

fn encode_form_body(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", percent_encode(k), percent_encode(v)))
        .collect::<Vec<_>>()
        .join("&")
}

fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(hex_str) = std::str::from_utf8(&bytes[i + 1..i + 3])
            && let Ok(val) = u8::from_str_radix(hex_str, 16)
        {
            out.push(val);
            i += 3;
            continue;
        }
        if bytes[i] == b'+' {
            out.push(b' ');
        } else {
            out.push(bytes[i]);
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sdm_thermostat_climate_and_humidity() {
        let dev: SdmDevice = serde_json::from_value(json!({
            "name": "enterprises/proj-123/devices/AVPHwEu-device-1",
            "type": "sdm.devices.types.THERMOSTAT",
            "traits": {
                "sdm.devices.traits.Connectivity": { "status": "ONLINE" },
                "sdm.devices.traits.Temperature": { "ambientTemperatureCelsius": 21.5 },
                "sdm.devices.traits.Humidity": { "ambientHumidityPercent": 46.0 },
                "sdm.devices.traits.ThermostatMode": { "mode": "HEAT" },
                "sdm.devices.traits.ThermostatEco": { "mode": "OFF" },
                "sdm.devices.traits.ThermostatTemperatureSetpoint": { "heatCelsius": 20.0 }
            }
        }))
        .unwrap();

        assert_eq!(short_device_id(&dev.name), "AVPHwEu-device-1");
        let (values, quality, mode, eco) = parse_sdm_thermostat(&dev);
        assert_eq!(quality, ValueQuality::Ok);
        assert_eq!(mode, "heat");
        assert!(!eco);
        assert_eq!(
            values[0],
            TraitValue::Climate {
                mode: "heat".to_string(),
                current_temp_c: Some(21.5),
                target_temp_c: Some(20.0),
            }
        );
        assert_eq!(
            values[1],
            TraitValue::AirQuality {
                temp_c: Some(21.5),
                humidity_pct: Some(46.0),
                co2_ppm: None,
                voc_ppb: None,
                pm25_ugm3: None,
            }
        );
    }

    #[test]
    fn extracts_oauth_code_from_redirect_url_or_bare_code() {
        assert_eq!(
            extract_oauth_code("https://www.google.com/?state=xyz&code=4%2F0AbCdEf&scope=sdm")
                .unwrap(),
            "4/0AbCdEf"
        );
        assert_eq!(extract_oauth_code("4/0PlainCode").unwrap(), "4/0PlainCode");
    }

    #[test]
    fn builds_authorize_url_with_offline_consent() {
        let url = nest_oauth_authorize_url("proj-1", "cid.apps", "https://www.google.com");
        assert!(url.contains("partnerconnections/proj-1/auth"));
        assert!(url.contains("access_type=offline"));
        assert!(url.contains("prompt=consent"));
    }
}
