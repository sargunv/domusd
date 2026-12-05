//! GE Profile / SmartHQ cloud WebSocket & ERD driver for ovens and appliances.
//!
//! Connects to GE Appliances' Brillion SmartHQ WebSocket (`wss://`) using a
//! durable OAuth 2.0 `refresh_token`, subscribes to live `/appliance/*/erd/*`
//! push events, decodes oven ERD hex registers (cook mode, state, display/raw/
//! probe temperatures, cook time remaining, kitchen timer, remote enable, door,
//! light), and supports writing oven cook settings & light state over the
//! WebSocket API.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use base64::Engine as _;
use chrono::Utc;
use domus_core::{
    DiscoveredDevice, DriverHealth, DriverStatus, TraitKind, TraitValue, ValueQuality,
};
use futures_util::{SinkExt, StreamExt};
use reqwest::header::{COOKIE, LOCATION, SET_COOKIE};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::{Mutex, RwLock, mpsc};
use tokio_tungstenite::{connect_async, tungstenite::Message};
use tracing::{debug, info, warn};

use crate::DriverEvent;

// Public SmartHQ mobile OAuth2 client parameters (matching gehomesdk).
const OAUTH2_CLIENT_ID: &str = "564c31616c4f7474434b307435412b4d2f6e7672";
const OAUTH2_CLIENT_SECRET: &str =
    "6476512b5246446d452f697154444941387052645938466e5671746e5847593d";
const OAUTH2_REDIRECT_URI: &str =
    "brillion.4e617a766474657344444e562b5935566e51324a://oauth/redirect";
const LOGIN_URL: &str = "https://accounts.brillion.geappliances.com";
const API_URL: &str = "https://api.brillion.geappliances.com";
const API_HOST: &str = "api.brillion.geappliances.com";

const MFA_OPTIONS_PATH: &str = "/account/active/security/verify/options";
const MFA_SENDTOTP_PATH: &str = "/account/active/security/verify/sendtotp";
const MFA_SENDTOTP_PROCESS_PATH: &str =
    "/account/active/security/verify/sendtotp/process?emailType=MFA_VERIFICATION";
const MFA_VERIFY_PATH: &str = "/account/active/security/verify/totpcode/process";

// Oven ERD hex codes (upper/single cavity 0x51xx, lower cavity 0x52xx).
pub const ERD_UPPER_OVEN_COOK_MODE: u16 = 0x5100;
pub const ERD_UPPER_OVEN_CURRENT_STATE: u16 = 0x5101;
pub const ERD_UPPER_OVEN_PROBE_TEMP: u16 = 0x5103;
pub const ERD_UPPER_OVEN_COOK_TIME_REMAINING: u16 = 0x5104;
pub const ERD_UPPER_OVEN_KITCHEN_TIMER: u16 = 0x5105;
pub const ERD_UPPER_OVEN_PROBE_PRESENT: u16 = 0x5107;
pub const ERD_UPPER_OVEN_DISPLAY_TEMP: u16 = 0x5109;
pub const ERD_UPPER_OVEN_REMOTE_ENABLED: u16 = 0x510A;
pub const ERD_UPPER_OVEN_RAW_TEMP: u16 = 0x510D;
pub const ERD_UPPER_OVEN_DOOR_STATE: u16 = 0x5110;
pub const ERD_UPPER_OVEN_LIGHT: u16 = 0x5111;

pub const ERD_LOWER_OVEN_COOK_MODE: u16 = 0x5200;
pub const ERD_LOWER_OVEN_CURRENT_STATE: u16 = 0x5201;
pub const ERD_LOWER_OVEN_PROBE_TEMP: u16 = 0x5203;
pub const ERD_LOWER_OVEN_COOK_TIME_REMAINING: u16 = 0x5204;
pub const ERD_LOWER_OVEN_KITCHEN_TIMER: u16 = 0x5205;
pub const ERD_LOWER_OVEN_PROBE_PRESENT: u16 = 0x5207;
pub const ERD_LOWER_OVEN_DISPLAY_TEMP: u16 = 0x5209;
pub const ERD_LOWER_OVEN_REMOTE_ENABLED: u16 = 0x520A;
pub const ERD_LOWER_OVEN_RAW_TEMP: u16 = 0x520D;
pub const ERD_LOWER_OVEN_DOOR_STATE: u16 = 0x5210;
pub const ERD_LOWER_OVEN_LIGHT: u16 = 0x5211;

/// Async callback invoked whenever SmartHQ rotates its single-use OAuth2 refresh token.
pub type TokenRotateCallback = Arc<
    dyn Fn(String) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> + Send + Sync,
>;

/// Configuration for the SmartHQ bridge.
#[derive(Clone)]
pub struct SmartHqOptions {
    pub region: String,
    pub refresh_token: String,
    pub refresh_token_file: Option<PathBuf>,
    /// Optional saved `(email, password)` for automatic silent re-login when GE
    /// rejects the refresh token (`invalid_grant`). Never triggers MFA emails in
    /// the background: if GE challenges with MFA, the driver reports `AuthExpired`.
    pub credentials: Option<(String, String)>,
    /// Optional freshly minted `(access_token, expires_at)` seeded from interactive login/MFA.
    pub initial_access_token: Option<(String, Instant)>,
    pub on_refresh_token_rotated: Option<TokenRotateCallback>,
}

impl std::fmt::Debug for SmartHqOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SmartHqOptions")
            .field("region", &self.region)
            .field("refresh_token_file", &self.refresh_token_file)
            .field("has_credentials", &self.credentials.is_some())
            .field(
                "has_rotate_callback",
                &self.on_refresh_token_rotated.is_some(),
            )
            .finish_non_exhaustive()
    }
}

/// OAuth2 token bundle returned by SmartHQ login or refresh.
#[derive(Debug, Clone, Deserialize)]
pub struct SmartHqToken {
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default = "default_smarthq_expires")]
    pub expires_in: u64,
}

fn default_smarthq_expires() -> u64 {
    3600
}

#[derive(Debug, Deserialize)]
struct WssCredentials {
    endpoint: String,
    #[serde(rename = "userId", default)]
    user_id: String,
}

// ---------------------------------------------------------------------------
// Interactive OAuth2 + MFA Login Flow (used by `domusctl smarthq-auth`)
// ---------------------------------------------------------------------------

/// Result of submitting SmartHQ username & password.
pub enum SmartHqLoginOutcome {
    Authenticated(SmartHqToken),
    MfaRequired {
        session: SmartHqMfaSession,
        methods: Vec<String>,
    },
}

/// Stateful SmartHQ MFA session holding server cookies and CSRF token between
/// `send_code` and `submit_code`.
pub struct SmartHqMfaSession {
    http: reqwest::Client,
    cookies: HashMap<String, String>,
    csrf: String,
    mfa_type: String,
}

impl SmartHqMfaSession {
    /// Request SmartHQ to deliver a one-time verification code via `method` (e.g. `"email"` or `"sms"`).
    pub async fn send_code(&mut self, method: &str) -> Result<()> {
        self.mfa_type = method.to_string();
        let body1 = encode_form(&[("mfaType", method), ("_csrf", &self.csrf)]);
        let (st1, html1, _) = http_post_form(
            &self.http,
            &mut self.cookies,
            &format!("{LOGIN_URL}{MFA_SENDTOTP_PATH}"),
            &body1,
        )
        .await?;
        if st1 >= 400 {
            bail!("SmartHQ MFA sendtotp page failed (HTTP {st1})");
        }
        if let Some(c) = extract_csrf_token(&html1) {
            self.csrf = c;
        }

        let body2 = encode_form(&[("mfaType", method), ("_csrf", &self.csrf)]);
        let (st2, html2, _) = http_post_form(
            &self.http,
            &mut self.cookies,
            &format!("{LOGIN_URL}{MFA_SENDTOTP_PROCESS_PATH}"),
            &body2,
        )
        .await?;
        if st2 >= 400 {
            bail!("SmartHQ MFA sendtotp/process failed (HTTP {st2})");
        }
        if let Some(c) = extract_csrf_token(&html2) {
            self.csrf = c;
        }
        Ok(())
    }

    /// Submit the one-time MFA verification code and exchange for OAuth tokens.
    pub async fn submit_code(&mut self, code: &str) -> Result<SmartHqToken> {
        let body = encode_form(&[
            ("mfaType", &self.mfa_type),
            ("totpCode", code.trim()),
            ("_csrf", &self.csrf),
        ]);
        let (status, html, location) = http_post_form(
            &self.http,
            &mut self.cookies,
            &format!("{LOGIN_URL}{MFA_VERIFY_PATH}"),
            &body,
        )
        .await?;
        if status == 200 {
            if let Some(c) = extract_csrf_token(&html) {
                self.csrf = c;
            }
            bail!("Invalid or expired SmartHQ MFA verification code");
        }
        if status >= 400 {
            bail!("SmartHQ MFA verify failed (HTTP {status})");
        }
        let auth_code = follow_login_flow(&self.http, &mut self.cookies, status, html, location, 0)
            .await?
            .into_code()?;
        smarthq_exchange_code(&self.http, &auth_code).await
    }
}

enum FlowOutcome {
    Code(String),
    Mfa { csrf: String, methods: Vec<String> },
}

impl FlowOutcome {
    fn into_code(self) -> Result<String> {
        match self {
            Self::Code(c) => Ok(c),
            Self::Mfa { .. } => bail!("unexpected second MFA challenge during SmartHQ login"),
        }
    }
}

/// Start an interactive SmartHQ OAuth2 login with email/password (supports MFA).
pub async fn smarthq_login_start(
    username: &str,
    password: &str,
    region: &str,
) -> Result<SmartHqLoginOutcome> {
    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(15))
        .build()?;
    let mut cookies = HashMap::new();
    let region_val = if region.eq_ignore_ascii_case("EU") {
        "eu-west-1"
    } else {
        "us-east-1"
    };
    cookies.insert("abgea_region".to_string(), region_val.to_string());

    let auth_url = format!(
        "{LOGIN_URL}/oauth2/auth?client_id={}&response_type=code&access_type=offline&redirect_uri={}",
        percent_encode(OAUTH2_CLIENT_ID),
        percent_encode(OAUTH2_REDIRECT_URI),
    );
    let (st, login_html, _) = http_get(&http, &mut cookies, &auth_url).await?;
    if st >= 400 {
        bail!("SmartHQ login page returned HTTP {st}");
    }

    let mut form = extract_form_inputs(&login_html, Some("frmsignin"));
    form.insert("username".to_string(), username.trim().to_string());
    form.insert("password".to_string(), password.to_string());

    let pairs: Vec<(&str, &str)> = form.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let body = encode_form(&pairs);
    let (st2, html2, loc2) = http_post_form(
        &http,
        &mut cookies,
        &format!("{LOGIN_URL}/oauth2/g_authenticate"),
        &body,
    )
    .await?;
    if st2 >= 400 {
        bail!("SmartHQ credential submit failed (HTTP {st2})");
    }

    match follow_login_flow(&http, &mut cookies, st2, html2, loc2, 0).await? {
        FlowOutcome::Code(code) => {
            let tok = smarthq_exchange_code(&http, &code).await?;
            Ok(SmartHqLoginOutcome::Authenticated(tok))
        }
        FlowOutcome::Mfa { csrf, methods } => Ok(SmartHqLoginOutcome::MfaRequired {
            session: SmartHqMfaSession {
                http,
                cookies,
                csrf,
                mfa_type: methods
                    .first()
                    .cloned()
                    .unwrap_or_else(|| "email".to_string()),
            },
            methods,
        }),
    }
}

async fn follow_login_flow(
    http: &reqwest::Client,
    cookies: &mut HashMap<String, String>,
    mut status: u16,
    mut html: String,
    mut location: Option<String>,
    mut depth: usize,
) -> Result<FlowOutcome> {
    loop {
        if depth > 12 {
            bail!("too many redirects during SmartHQ login");
        }
        depth += 1;

        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let loc = location
                .take()
                .ok_or_else(|| anyhow!("SmartHQ redirect missing Location header"))?;
            if let Some(code) = extract_code_from_location(&loc) {
                return Ok(FlowOutcome::Code(code));
            }
            let next_url = if loc.starts_with("http://") || loc.starts_with("https://") {
                loc
            } else {
                format!("{LOGIN_URL}{loc}")
            };
            let (ns, nh, nl) = http_get(http, cookies, &next_url).await?;
            status = ns;
            html = nh;
            location = nl;
            continue;
        }

        if status != 200 {
            bail!("unexpected HTTP {status} during SmartHQ login");
        }

        // 1. MFA verification challenge
        if html.contains(MFA_OPTIONS_PATH) || html.contains("verifyOptionForm") {
            let csrf = extract_csrf_token(&html)
                .ok_or_else(|| anyhow!("SmartHQ MFA page missing _csrf token"))?;
            let methods = extract_mfa_methods(&html);
            return Ok(FlowOutcome::Mfa {
                csrf,
                methods: if methods.is_empty() {
                    vec!["email".to_string()]
                } else {
                    methods
                },
            });
        }

        // 2. MFA enrollment nudge (skip automatically if addMfaForm present)
        if html.contains("addMfaForm") || html.contains("/account/active/security/add/mfamethod") {
            let form = extract_form_inputs(&html, Some("addMfaForm"));
            if form.is_empty() {
                bail!(
                    "SmartHQ requires MFA enrollment at https://accounts.brillion.geappliances.com"
                );
            }
            let pairs: Vec<(&str, &str)> =
                form.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
            let (ns, nh, nl) = http_post_form(
                http,
                cookies,
                &format!("{LOGIN_URL}/account/active/redirect"),
                &encode_form(&pairs),
            )
            .await?;
            status = ns;
            html = nh;
            location = nl;
            continue;
        }

        // 3. Terms acceptance
        if html.contains("/oauth2/terms/accept") {
            let mut form = extract_form_inputs(&html, None);
            form.insert("developerTerms".to_string(), "on".to_string());
            form.insert("connected_terms".to_string(), "on".to_string());
            let pairs: Vec<(&str, &str)> =
                form.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
            let (ns, nh, nl) = http_post_form(
                http,
                cookies,
                &format!("{LOGIN_URL}/oauth2/terms/accept"),
                &encode_form(&pairs),
            )
            .await?;
            status = ns;
            html = nh;
            location = nl;
            continue;
        }

        // 4. App authorization consent
        let mut form = extract_form_inputs(&html, Some("frmsignin"));
        if form.contains_key("authorized") {
            form.insert("authorized".to_string(), "yes".to_string());
            let pairs: Vec<(&str, &str)> =
                form.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
            let (ns, nh, nl) = http_post_form(
                http,
                cookies,
                &format!("{LOGIN_URL}/oauth2/code"),
                &encode_form(&pairs),
            )
            .await?;
            status = ns;
            html = nh;
            location = nl;
            continue;
        }

        bail!("SmartHQ authentication failed (invalid email/password or unexpected login page)");
    }
}

fn basic_auth_header() -> String {
    let raw = format!("{OAUTH2_CLIENT_ID}:{OAUTH2_CLIENT_SECRET}");
    format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(raw.as_bytes())
    )
}

async fn smarthq_exchange_code(http: &reqwest::Client, code: &str) -> Result<SmartHqToken> {
    let body = encode_form(&[
        ("code", code),
        ("client_id", OAUTH2_CLIENT_ID),
        ("client_secret", OAUTH2_CLIENT_SECRET),
        ("redirect_uri", OAUTH2_REDIRECT_URI),
        ("grant_type", "authorization_code"),
    ]);
    let resp = http
        .post(format!("{LOGIN_URL}/oauth2/token"))
        .header("Authorization", basic_auth_header())
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body(body)
        .send()
        .await
        .context("exchanging SmartHQ OAuth code")?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        bail!("SmartHQ OAuth code exchange failed (HTTP {status}): {text}");
    }
    serde_json::from_str(&text).context("parsing SmartHQ token response")
}

/// Refresh an OAuth2 access token using a SmartHQ `refresh_token`.
pub async fn smarthq_refresh_token(
    http: &reqwest::Client,
    refresh_token: &str,
) -> Result<SmartHqToken> {
    let body = encode_form(&[
        ("redirect_uri", OAUTH2_REDIRECT_URI),
        ("client_id", OAUTH2_CLIENT_ID),
        ("client_secret", OAUTH2_CLIENT_SECRET),
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh_token),
    ]);
    let resp = http
        .post(format!("{LOGIN_URL}/oauth2/token"))
        .header("Authorization", basic_auth_header())
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body(body)
        .send()
        .await
        .context("refreshing SmartHQ OAuth token")?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        warn!(
            http_status = %status,
            response_preview = %text.chars().take(200).collect::<String>(),
            "SmartHQ /oauth2/token refresh rejected"
        );
        if status == reqwest::StatusCode::BAD_REQUEST
            || status == reqwest::StatusCode::UNAUTHORIZED
            || text.contains("invalid_grant")
        {
            bail!(
                "SmartHQ session expired — reconnect GE Profile / SmartHQ in System → Integrations."
            );
        }
        bail!("SmartHQ OAuth refresh failed (HTTP {status}): {text}");
    }
    let parsed: SmartHqToken =
        serde_json::from_str(&text).context("parsing SmartHQ refresh token response")?;
    info!(
        expires_in = parsed.expires_in,
        rotated_refresh_token = parsed
            .refresh_token
            .as_deref()
            .is_some_and(|rt| !rt.is_empty() && rt != refresh_token),
        has_refresh_token_field = parsed.refresh_token.is_some(),
        "SmartHQ OAuth token refreshed"
    );
    Ok(parsed)
}

async fn fetch_wss_credentials(
    http: &reqwest::Client,
    access_token: &str,
) -> Result<WssCredentials> {
    let resp = http
        .get(format!("{API_URL}/v1/websocket"))
        .bearer_auth(access_token)
        .send()
        .await
        .context("fetching SmartHQ WebSocket endpoint")?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        bail!("SmartHQ /v1/websocket failed (HTTP {status}): {text}");
    }
    serde_json::from_str(&text).context("parsing SmartHQ WebSocket credentials")
}

/// Normalize a SmartHQ `wss://` endpoint so it always carries an explicit `/`
/// path before any query string (e.g. `wss://host?access_token=...` →
/// `wss://host/?access_token=...`) and omits explicit default port `:443`.
///
/// `tokio-tungstenite` / `http::Uri` otherwise emits `GET ?access_token=... HTTP/1.1`
/// when the path is empty, which AWS ELB rejects with `400 Bad Request`.
pub fn normalize_wss_endpoint(endpoint: &str) -> String {
    let trimmed = endpoint.trim();
    match reqwest::Url::parse(trimmed) {
        Ok(mut url) => {
            if url.path().is_empty() {
                url.set_path("/");
            }
            if (url.scheme() == "wss" && url.port() == Some(443))
                || (url.scheme() == "ws" && url.port() == Some(80))
            {
                let _ = url.set_port(None);
            }
            url.into()
        }
        Err(_) => trimmed.to_string(),
    }
}

// ---------------------------------------------------------------------------
// Oven ERD Decoders & Encoders
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct DecodedOvenCookMode {
    pub mode_code: u8,
    pub mode_name: &'static str,
    pub target_temp_f: u16,
    pub cook_time_mins: Option<u16>,
    pub probe_temp_f: u16,
}

pub fn fahrenheit_to_celsius(f: f32) -> f32 {
    (f - 32.0) * (5.0 / 9.0)
}

pub fn celsius_to_fahrenheit(c: f32) -> u16 {
    (c * 1.8 + 32.0).round().clamp(0.0, 999.0) as u16
}

pub fn decode_erd_u16(hex_str: &str) -> Option<u16> {
    let trimmed = hex_str
        .trim()
        .trim_start_matches("0x")
        .trim_start_matches("0X");
    u16::from_str_radix(trimmed, 16).ok()
}

pub fn decode_erd_timespan_mins(hex_str: &str) -> Option<u16> {
    let v = decode_erd_u16(hex_str)?;
    if v == 0xFFFF { None } else { Some(v) }
}

pub fn decode_oven_state(hex_str: &str) -> &'static str {
    let Some(code) = decode_erd_u16(hex_str) else {
        return "off";
    };
    match code {
        0 => "off",
        1 => "bake_preheat",
        2 => "conv_bake_preheat",
        3 => "conv_multi_bake_preheat",
        4 => "conv_roast_preheat",
        5 | 6 => "bake",
        7 | 8 => "conv_bake",
        9 | 10 => "conv_multi_bake",
        11 | 12 => "conv_roast",
        13 => "broil_low",
        14 => "broil_high",
        15 => "conv_broil_high",
        16 => "conv_broil_low",
        17 => "conv_broil_crisp",
        18 => "warm",
        19 => "proof",
        20 => "sabbath",
        21..=26 => "clean",
        27 => "delay",
        33..=35 | 38..=39 => "frozen_snacks",
        36..=37 | 40..=41 => "frozen_pizza",
        42..=43 => "baked_goods",
        90..=91 => "air_fry",
        _ => "off",
    }
}

pub fn decode_oven_cook_mode(hex_str: &str) -> Option<DecodedOvenCookMode> {
    let s = hex_str.trim();
    if s.len() < 14 {
        return None;
    }
    let mode_code = u8::from_str_radix(&s[0..2], 16).ok()?;
    let target_temp_f = u16::from_str_radix(&s[2..6], 16).ok()?;
    let cook_time_mins = decode_erd_timespan_mins(&s[6..10]);
    let probe_temp_f = u16::from_str_radix(&s[10..14], 16).ok()?;
    let mode_name = match mode_code {
        0 => "off",
        1..=9 => "bake",
        10 => "sabbath",
        11 => "broil_low",
        12 => "broil_high",
        13..=14 => "proof",
        15..=17 => "warm",
        18..=26 => "conv_bake",
        27..=35 => "conv_multi_bake",
        36..=44 => "conv_roast",
        45 => "conv_broil_low",
        46 => "conv_broil_high",
        47..=48 => "conv_broil_crisp",
        49..=52 => "clean",
        53 => "broil_low",
        54 => "broil_high",
        56..=57 | 61..=62 => "frozen_snacks",
        58..=59 | 63..=64 => "frozen_pizza",
        60 | 65 => "baked_goods",
        94 => "bake",
        158..=161 => "air_fry",
        _ => "off",
    };
    Some(DecodedOvenCookMode {
        mode_code,
        mode_name,
        target_temp_f,
        cook_time_mins,
        probe_temp_f,
    })
}

/// Encode a 13-byte (26 hex char) SmartHQ `OvenCookSetting` ERD payload (`0x5100` / `0x5200`).
pub fn encode_oven_cook_mode(mode: &str, target_temp_c: Option<f32>) -> Result<String> {
    let lower = mode.trim().to_ascii_lowercase();
    let (code, needs_temp): (u8, bool) = match lower.as_str() {
        "off" => (0, false),
        "bake" | "heat" => (1, true),
        "broil_low" => (11, false),
        "broil" | "broil_high" => (12, false),
        "proof" => (13, false),
        "warm" => (15, false),
        "conv_bake" => (18, true),
        "conv_multi_bake" => (27, true),
        "conv_roast" => (36, true),
        "air_fry" => (158, true),
        other => bail!("unsupported SmartHQ oven cook mode '{other}'"),
    };
    let temp_f: u16 = if code == 0 {
        0
    } else if needs_temp {
        let c = target_temp_c.unwrap_or(176.67); // default 350°F
        celsius_to_fahrenheit(c).clamp(170, 550)
    } else {
        target_temp_c
            .map(|c| celsius_to_fahrenheit(c).clamp(100, 550))
            .unwrap_or(0)
    };
    // Layout: mode(1B) + temp_f(2B) + cook_time(2B=0) + probe_temp(2B=0) + delay(2B=0) + two_temp(2B=0) + two_time(2B=0)
    Ok(format!("{code:02x}{temp_f:04x}00000000000000000000"))
}

// ---------------------------------------------------------------------------
// Driver State, Command Handle & Supervisor
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct SetErdCmd {
    mac_addr: String,
    erd_code: u16,
    value_hex: String,
}

/// Cloneable handle for sending SmartHQ ERD write commands over the live WebSocket.
#[derive(Clone)]
pub struct SmartHqCommandHandle {
    cmd_tx: mpsc::Sender<SetErdCmd>,
}

/// Parse `<APPLIANCE_ID>` or `<APPLIANCE_ID>:<cavity_or_sensor>`.
pub fn parse_smarthq_selector(device: &str) -> (String, Option<&str>) {
    match device.split_once(':') {
        Some((mac, sub)) => (mac.trim().to_ascii_uppercase(), Some(sub.trim())),
        None => (device.trim().to_ascii_uppercase(), None),
    }
}

impl SmartHqCommandHandle {
    pub async fn set_oven_climate(
        &self,
        external_device: &str,
        mode: &str,
        target_temp_c: Option<f32>,
    ) -> Result<()> {
        let (mac, sub) = parse_smarthq_selector(external_device);
        let erd_code = if sub.is_some_and(|s| s.eq_ignore_ascii_case("lower")) {
            ERD_LOWER_OVEN_COOK_MODE
        } else {
            ERD_UPPER_OVEN_COOK_MODE
        };
        let value_hex = encode_oven_cook_mode(mode, target_temp_c)?;
        self.cmd_tx
            .send(SetErdCmd {
                mac_addr: mac,
                erd_code,
                value_hex,
            })
            .await
            .map_err(|_| anyhow!("SmartHQ WebSocket command channel closed"))
    }

    pub async fn set_oven_light(&self, external_device: &str, on: bool) -> Result<()> {
        let (mac, sub) = parse_smarthq_selector(external_device);
        let erd_code = if sub.is_some_and(|s| s.to_ascii_lowercase().starts_with("lower")) {
            ERD_LOWER_OVEN_LIGHT
        } else {
            ERD_UPPER_OVEN_LIGHT
        };
        self.cmd_tx
            .send(SetErdCmd {
                mac_addr: mac,
                erd_code,
                value_hex: if on { "01" } else { "00" }.to_string(),
            })
            .await
            .map_err(|_| anyhow!("SmartHQ WebSocket command channel closed"))
    }
}

#[derive(Debug, Default, Clone)]
struct ApplianceCache {
    nickname: String,
    online: bool,
    erds: HashMap<u16, String>,
}

#[allow(clippy::too_many_arguments)]
async fn emit_oven_cavity(
    mac: &str,
    prefix: &str,
    online: bool,
    erds: &HashMap<u16, String>,
    cook_erd: u16,
    state_erd: u16,
    disp_temp_erd: u16,
    raw_temp_erd: u16,
    probe_temp_erd: u16,
    probe_present_erd: u16,
    cook_time_erd: u16,
    timer_erd: u16,
    remote_erd: u16,
    door_erd: u16,
    light_erd: u16,
    tx: &mpsc::Sender<DriverEvent>,
) {
    let quality = if online {
        ValueQuality::Ok
    } else {
        ValueQuality::Unavailable
    };

    let cook = erds.get(&cook_erd).and_then(|v| decode_oven_cook_mode(v));
    let state_str = erds.get(&state_erd).map(|v| decode_oven_state(v));
    let disp_temp_f = erds
        .get(&disp_temp_erd)
        .and_then(|v| decode_erd_u16(v))
        .filter(|&v| v > 0 && v < 1000);
    let raw_temp_f = erds
        .get(&raw_temp_erd)
        .and_then(|v| decode_erd_u16(v))
        .filter(|&v| v > 0 && v < 1000);

    // Emit cavity Climate trait if any primary oven ERD is present.
    if cook.is_some() || state_str.is_some() || disp_temp_f.is_some() {
        let mode = match state_str {
            Some(s) if s != "off" => s.to_string(),
            _ => cook
                .as_ref()
                .map(|c| c.mode_name.to_string())
                .unwrap_or_else(|| "off".to_string()),
        };
        let current_temp_c = disp_temp_f
            .or(raw_temp_f)
            .map(|f| fahrenheit_to_celsius(f32::from(f)));
        let target_temp_c = cook
            .as_ref()
            .filter(|c| c.target_temp_f > 0 && c.target_temp_f < 1000)
            .map(|c| fahrenheit_to_celsius(f32::from(c.target_temp_f)));

        let ext_id = if prefix.is_empty() {
            mac.to_string()
        } else {
            format!("{mac}:{prefix}")
        };
        let _ = tx
            .send(DriverEvent::Observation {
                driver: "smarthq".to_string(),
                external_device: ext_id,
                values: vec![TraitValue::Climate {
                    mode,
                    current_temp_c,
                    target_temp_c,
                }],
                quality,
            })
            .await;
    }

    let sub_id = |name: &str| {
        if prefix.is_empty() {
            format!("{mac}:{name}")
        } else {
            format!("{mac}:{prefix}_{name}")
        }
    };

    if let Some(f) = disp_temp_f {
        let _ = tx
            .send(DriverEvent::Observation {
                driver: "smarthq".to_string(),
                external_device: sub_id("display_temp"),
                values: vec![TraitValue::Sensor {
                    value: f64::from(fahrenheit_to_celsius(f32::from(f))),
                    unit: "C".to_string(),
                }],
                quality,
            })
            .await;
    }
    if let Some(f) = raw_temp_f {
        let _ = tx
            .send(DriverEvent::Observation {
                driver: "smarthq".to_string(),
                external_device: sub_id("raw_temp"),
                values: vec![TraitValue::Sensor {
                    value: f64::from(fahrenheit_to_celsius(f32::from(f))),
                    unit: "C".to_string(),
                }],
                quality,
            })
            .await;
    }
    if let Some(raw_probe) = erds.get(&probe_temp_erd).and_then(|v| decode_erd_u16(v))
        && raw_probe > 0
        && raw_probe < 1000
    {
        let _ = tx
            .send(DriverEvent::Observation {
                driver: "smarthq".to_string(),
                external_device: sub_id("probe_temp"),
                values: vec![TraitValue::Sensor {
                    value: f64::from(fahrenheit_to_celsius(f32::from(raw_probe))),
                    unit: "C".to_string(),
                }],
                quality,
            })
            .await;
    }
    if let Some(v) = erds.get(&probe_present_erd).and_then(|v| decode_erd_u16(v)) {
        let _ = tx
            .send(DriverEvent::Observation {
                driver: "smarthq".to_string(),
                external_device: sub_id("probe_present"),
                values: vec![TraitValue::BinarySensor { active: v != 0 }],
                quality,
            })
            .await;
    }
    if let Some(raw_ct) = erds.get(&cook_time_erd) {
        let mins = decode_erd_timespan_mins(raw_ct).unwrap_or(0);
        let _ = tx
            .send(DriverEvent::Observation {
                driver: "smarthq".to_string(),
                external_device: sub_id("cook_time_remaining"),
                values: vec![TraitValue::Sensor {
                    value: f64::from(mins),
                    unit: "min".to_string(),
                }],
                quality,
            })
            .await;
    }
    if let Some(raw_kt) = erds.get(&timer_erd) {
        let mins = decode_erd_timespan_mins(raw_kt).unwrap_or(0);
        let _ = tx
            .send(DriverEvent::Observation {
                driver: "smarthq".to_string(),
                external_device: sub_id("kitchen_timer"),
                values: vec![TraitValue::Sensor {
                    value: f64::from(mins),
                    unit: "min".to_string(),
                }],
                quality,
            })
            .await;
    }
    if let Some(v) = erds.get(&remote_erd).and_then(|v| decode_erd_u16(v)) {
        let _ = tx
            .send(DriverEvent::Observation {
                driver: "smarthq".to_string(),
                external_device: sub_id("remote_enabled"),
                values: vec![TraitValue::BinarySensor { active: v != 0 }],
                quality,
            })
            .await;
    }
    if let Some(v) = erds.get(&door_erd).and_then(|v| decode_erd_u16(v)) {
        let _ = tx
            .send(DriverEvent::Observation {
                driver: "smarthq".to_string(),
                external_device: sub_id("door_open"),
                values: vec![TraitValue::BinarySensor { active: v != 0 }],
                quality,
            })
            .await;
    }
    if let Some(v) = erds.get(&light_erd).and_then(|v| decode_erd_u16(v)) {
        let _ = tx
            .send(DriverEvent::Observation {
                driver: "smarthq".to_string(),
                external_device: sub_id("light"),
                values: vec![TraitValue::Switchable { on: v != 0 }],
                quality,
            })
            .await;
    }
}

async fn emit_appliance_observations(
    mac: &str,
    cache: &ApplianceCache,
    tx: &mpsc::Sender<DriverEvent>,
) {
    // Upper / single cavity
    emit_oven_cavity(
        mac,
        "",
        cache.online,
        &cache.erds,
        ERD_UPPER_OVEN_COOK_MODE,
        ERD_UPPER_OVEN_CURRENT_STATE,
        ERD_UPPER_OVEN_DISPLAY_TEMP,
        ERD_UPPER_OVEN_RAW_TEMP,
        ERD_UPPER_OVEN_PROBE_TEMP,
        ERD_UPPER_OVEN_PROBE_PRESENT,
        ERD_UPPER_OVEN_COOK_TIME_REMAINING,
        ERD_UPPER_OVEN_KITCHEN_TIMER,
        ERD_UPPER_OVEN_REMOTE_ENABLED,
        ERD_UPPER_OVEN_DOOR_STATE,
        ERD_UPPER_OVEN_LIGHT,
        tx,
    )
    .await;

    // Lower cavity (for double ovens)
    if cache.erds.contains_key(&ERD_LOWER_OVEN_COOK_MODE)
        || cache.erds.contains_key(&ERD_LOWER_OVEN_CURRENT_STATE)
        || cache.erds.contains_key(&ERD_LOWER_OVEN_DISPLAY_TEMP)
    {
        emit_oven_cavity(
            mac,
            "lower",
            cache.online,
            &cache.erds,
            ERD_LOWER_OVEN_COOK_MODE,
            ERD_LOWER_OVEN_CURRENT_STATE,
            ERD_LOWER_OVEN_DISPLAY_TEMP,
            ERD_LOWER_OVEN_RAW_TEMP,
            ERD_LOWER_OVEN_PROBE_TEMP,
            ERD_LOWER_OVEN_PROBE_PRESENT,
            ERD_LOWER_OVEN_COOK_TIME_REMAINING,
            ERD_LOWER_OVEN_KITCHEN_TIMER,
            ERD_LOWER_OVEN_REMOTE_ENABLED,
            ERD_LOWER_OVEN_DOOR_STATE,
            ERD_LOWER_OVEN_LIGHT,
            tx,
        )
        .await;
    }
}

/// Spawn the SmartHQ WebSocket supervisor and return its command handle.
pub fn spawn_smarthq_driver(
    opts: SmartHqOptions,
    tx: mpsc::Sender<DriverEvent>,
) -> (tokio::task::JoinHandle<()>, SmartHqCommandHandle) {
    let (cmd_tx, mut cmd_rx) = mpsc::channel::<SetErdCmd>(32);
    let handle = SmartHqCommandHandle { cmd_tx };

    let task = tokio::spawn(async move {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .build()
            .unwrap_or_default();
        let refresh_token = Arc::new(Mutex::new(opts.refresh_token.clone()));
        let appliances: Arc<RwLock<HashMap<String, ApplianceCache>>> =
            Arc::new(RwLock::new(HashMap::new()));
        let mut cached_token: Option<(SmartHqToken, Instant)> = opts
            .initial_access_token
            .filter(|(_, exp)| Instant::now() < *exp)
            .map(|(access_token, exp)| {
                let remaining = exp.saturating_duration_since(Instant::now()).as_secs();
                (
                    SmartHqToken {
                        access_token,
                        refresh_token: Some(opts.refresh_token.clone()),
                        expires_in: remaining,
                    },
                    exp,
                )
            });
        let mut backoff = Duration::from_secs(2);
        let mut mfa_blocked = false;

        loop {
            let (token, expires_at) = match cached_token.as_ref() {
                Some((t, exp)) if Instant::now() < *exp => (t.clone(), *exp),
                _ => {
                    let current_rt = refresh_token.lock().await.clone();
                    let refreshed = match smarthq_refresh_token(&http, &current_rt).await {
                        Ok(t) => Ok(t),
                        Err(err) => {
                            let msg = err.to_string();
                            let is_auth_expired =
                                msg.contains("session expired") || msg.contains("invalid_grant");
                            if is_auth_expired
                                && !mfa_blocked
                                && let Some((ref email, ref password)) = opts.credentials
                            {
                                info!(
                                    "SmartHQ refresh token rejected; attempting silent re-login with saved credentials"
                                );
                                match smarthq_login_start(email, password, &opts.region).await {
                                    Ok(SmartHqLoginOutcome::Authenticated(new_tok)) => {
                                        info!("SmartHQ silent re-login succeeded");
                                        backoff = Duration::from_secs(2);
                                        Ok(new_tok)
                                    }
                                    Ok(SmartHqLoginOutcome::MfaRequired { .. }) => {
                                        warn!(
                                            "SmartHQ silent re-login requires MFA; pausing automatic retries until user reconnects"
                                        );
                                        mfa_blocked = true;
                                        Err((
                                            DriverStatus::AuthExpired,
                                            "SmartHQ session expired (MFA required) — reconnect GE Profile / SmartHQ in System → Integrations.".to_string(),
                                        ))
                                    }
                                    Err(login_err) => {
                                        warn!(
                                            error = %login_err,
                                            "SmartHQ silent re-login failed"
                                        );
                                        Err((DriverStatus::AuthExpired, msg))
                                    }
                                }
                            } else {
                                warn!(error = %err, "SmartHQ OAuth token refresh failed");
                                let status = if is_auth_expired {
                                    DriverStatus::AuthExpired
                                } else {
                                    DriverStatus::Degraded
                                };
                                Err((status, msg))
                            }
                        }
                    };
                    let t = match refreshed {
                        Ok(t) => {
                            mfa_blocked = false;
                            if let Some(ref new_rt) = t.refresh_token
                                && !new_rt.is_empty()
                                && new_rt != &current_rt
                            {
                                *refresh_token.lock().await = new_rt.clone();
                                if let Some(ref path) = opts.refresh_token_file
                                    && let Err(err) = std::fs::write(path, format!("{new_rt}\n"))
                                {
                                    warn!(
                                        path = %path.display(),
                                        error = %err,
                                        "failed to persist rotated SmartHQ refresh token"
                                    );
                                }
                                if let Some(ref on_rotated) = opts.on_refresh_token_rotated {
                                    on_rotated(new_rt.clone()).await;
                                }
                            }
                            t
                        }
                        Err((status, msg)) => {
                            let _ = tx
                                .send(DriverEvent::Health(DriverHealth {
                                    driver: "smarthq".to_string(),
                                    status,
                                    message: Some(msg),
                                    last_seen: Utc::now(),
                                }))
                                .await;
                            let max_backoff = if status == DriverStatus::AuthExpired {
                                Duration::from_secs(900)
                            } else {
                                Duration::from_secs(60)
                            };
                            if mfa_blocked {
                                backoff = max_backoff;
                            }
                            tokio::time::sleep(backoff).await;
                            backoff = (backoff * 2).min(max_backoff);
                            continue;
                        }
                    };
                    let exp = Instant::now()
                        + Duration::from_secs(t.expires_in.saturating_sub(120).max(60));
                    cached_token = Some((t.clone(), exp));
                    (t, exp)
                }
            };

            let wss = match fetch_wss_credentials(&http, &token.access_token).await {
                Ok(w) => w,
                Err(err) => {
                    let msg = err.to_string();
                    if msg.contains("HTTP 401") || msg.contains("HTTP 403") {
                        cached_token = None;
                    }
                    warn!(error = %msg, "SmartHQ /v1/websocket lookup failed");
                    let _ = tx
                        .send(DriverEvent::Health(DriverHealth {
                            driver: "smarthq".to_string(),
                            status: DriverStatus::Degraded,
                            message: Some(msg),
                            last_seen: Utc::now(),
                        }))
                        .await;
                    tokio::time::sleep(backoff).await;
                    backoff = (backoff * 2).min(Duration::from_secs(60));
                    continue;
                }
            };

            let ws_url = normalize_wss_endpoint(&wss.endpoint);
            match connect_async(&ws_url).await {
                Ok((mut ws, _)) => {
                    backoff = Duration::from_secs(2);
                    info!(region = %opts.region, "SmartHQ WebSocket connected");

                    let sub = json!({
                        "kind": "websocket#subscribe",
                        "action": "subscribe",
                        "resources": ["/appliance/*/erd/*"],
                    });
                    let list = json!({
                        "kind": "websocket#api",
                        "action": "api",
                        "host": API_HOST,
                        "method": "GET",
                        "path": "/v1/appliance",
                        "id": "List-appliances",
                    });
                    if ws
                        .send(Message::Text(sub.to_string().into()))
                        .await
                        .is_err()
                        || ws
                            .send(Message::Text(list.to_string().into()))
                            .await
                            .is_err()
                    {
                        continue;
                    }

                    let _ = tx
                        .send(DriverEvent::Health(DriverHealth {
                            driver: "smarthq".to_string(),
                            status: DriverStatus::Healthy,
                            message: Some("connected (WebSocket)".to_string()),
                            last_seen: Utc::now(),
                        }))
                        .await;

                    let mut ping_ticker = tokio::time::interval(Duration::from_secs(30));
                    ping_ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                    ping_ticker.tick().await;

                    let mut list_ticker = tokio::time::interval(Duration::from_secs(600));
                    list_ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                    list_ticker.tick().await;

                    loop {
                        tokio::select! {
                            maybe_msg = ws.next() => {
                                let Some(Ok(msg)) = maybe_msg else {
                                    warn!("SmartHQ WebSocket stream closed; reconnecting");
                                    break;
                                };
                                let text = match msg {
                                    Message::Text(t) => t.to_string(),
                                    Message::Binary(b) => String::from_utf8_lossy(&b).into_owned(),
                                    Message::Ping(p) => {
                                        let _ = ws.send(Message::Pong(p)).await;
                                        continue;
                                    }
                                    Message::Close(_) => break,
                                    _ => continue,
                                };
                                let Ok(val) = serde_json::from_str::<Value>(&text) else {
                                    continue;
                                };
                                if val.get("code").and_then(Value::as_u64).is_some_and(|c| c == 401 || c == 403)
                                    || val.get("reason").and_then(Value::as_str) == Some("Access token expired")
                                {
                                    info!("SmartHQ access token expired on socket; rotating session");
                                    cached_token = None;
                                    break;
                                }
                                let kind = val.get("kind").and_then(Value::as_str).unwrap_or("").to_ascii_lowercase();
                                if kind == "publish#erd" {
                                    if let Some(item) = val.get("item")
                                        && let Some(mac) = item.get("applianceId").and_then(Value::as_str)
                                        && let Some(erd_s) = item.get("erd").and_then(Value::as_str)
                                        && let Some(val_s) = item.get("value").and_then(Value::as_str)
                                        && let Some(erd_u16) = decode_erd_u16(erd_s)
                                    {
                                        let mac_u = mac.to_ascii_uppercase();
                                        let snapshot = {
                                            let mut map = appliances.write().await;
                                            let entry = map.entry(mac_u.clone()).or_insert_with(|| ApplianceCache {
                                                nickname: format!("SmartHQ {mac_u}"),
                                                online: true,
                                                erds: HashMap::new(),
                                            });
                                            entry.erds.insert(erd_u16, val_s.to_string());
                                            entry.clone()
                                        };
                                        emit_appliance_observations(&mac_u, &snapshot, &tx).await;
                                    }
                                } else if kind == "websocket#api" {
                                    let msg_id = val.get("id").and_then(Value::as_str).unwrap_or("");
                                    let Some(body) = val.get("body") else {
                                        continue;
                                    };
                                    if msg_id == "List-appliances" {
                                        if let Some(items) = body.get("items").and_then(Value::as_array) {
                                            let mut to_query = Vec::new();
                                            {
                                                let mut map = appliances.write().await;
                                                for item in items {
                                                    let Some(mac) = item.get("applianceId").and_then(Value::as_str) else {
                                                        continue;
                                                    };
                                                    let mac_u = mac.to_ascii_uppercase();
                                                    let nickname = item
                                                        .get("nickname")
                                                        .and_then(Value::as_str)
                                                        .filter(|s| !s.trim().is_empty())
                                                        .map(str::to_string)
                                                        .unwrap_or_else(|| format!("SmartHQ {mac_u}"));
                                                    let online = item
                                                        .get("online")
                                                        .and_then(Value::as_str)
                                                        .is_some_and(|s| s.eq_ignore_ascii_case("ONLINE"));
                                                    let entry = map.entry(mac_u.clone()).or_default();
                                                    entry.nickname = nickname;
                                                    entry.online = online;
                                                    to_query.push(mac_u);
                                                }
                                            }
                                            for mac_u in to_query {
                                                let req = json!({
                                                    "kind": "websocket#api",
                                                    "action": "api",
                                                    "host": API_HOST,
                                                    "method": "GET",
                                                    "path": format!("/v1/appliance/{mac_u}/erd"),
                                                    "id": format!("{mac_u}-allErd"),
                                                });
                                                let _ = ws.send(Message::Text(req.to_string().into())).await;
                                            }
                                            let count = appliances.read().await.len();
                                            let _ = tx
                                                .send(DriverEvent::Health(DriverHealth {
                                                    driver: "smarthq".to_string(),
                                                    status: DriverStatus::Healthy,
                                                    message: Some(format!("{count} appliance(s) connected")),
                                                    last_seen: Utc::now(),
                                                }))
                                                .await;
                                        }
                                    } else if msg_id.ends_with("-allErd")
                                        && let Some(mac) = body.get("applianceId").and_then(Value::as_str)
                                        && let Some(items) = body.get("items").and_then(Value::as_array)
                                    {
                                        let mac_u = mac.to_ascii_uppercase();
                                        let snapshot = {
                                            let mut map = appliances.write().await;
                                            let entry = map.entry(mac_u.clone()).or_insert_with(|| ApplianceCache {
                                                nickname: format!("SmartHQ {mac_u}"),
                                                online: true,
                                                erds: HashMap::new(),
                                            });
                                            for item in items {
                                                if let Some(erd_s) = item.get("erd").and_then(Value::as_str)
                                                    && let Some(val_s) = item.get("value").and_then(Value::as_str)
                                                    && let Some(erd_u16) = decode_erd_u16(erd_s)
                                                {
                                                    entry.erds.insert(erd_u16, val_s.to_string());
                                                }
                                            }
                                            entry.clone()
                                        };
                                        emit_appliance_observations(&mac_u, &snapshot, &tx).await;
                                        let now = Utc::now();
                                        let has_upper_oven = snapshot.erds.contains_key(&ERD_UPPER_OVEN_COOK_MODE)
                                            || snapshot.erds.contains_key(&ERD_UPPER_OVEN_CURRENT_STATE)
                                            || snapshot.erds.contains_key(&ERD_UPPER_OVEN_DISPLAY_TEMP);
                                        if has_upper_oven {
                                            let _ = tx
                                                .send(DriverEvent::Discovery(DiscoveredDevice {
                                                    driver: "smarthq".to_string(),
                                                    external_id: mac_u.clone(),
                                                    name: snapshot.nickname.clone(),
                                                    manufacturer: Some("GE Appliances".to_string()),
                                                    model: Some("SmartHQ Oven".to_string()),
                                                    suggested_traits: vec![TraitKind::Climate],
                                                    first_seen: now,
                                                    last_seen: now,
                                                }))
                                                .await;
                                        }
                                        if snapshot.erds.contains_key(&ERD_UPPER_OVEN_LIGHT) {
                                            let _ = tx
                                                .send(DriverEvent::Discovery(DiscoveredDevice {
                                                    driver: "smarthq".to_string(),
                                                    external_id: format!("{mac_u}:light"),
                                                    name: format!("{} Light", snapshot.nickname),
                                                    manufacturer: Some("GE Appliances".to_string()),
                                                    model: Some("SmartHQ Oven Light".to_string()),
                                                    suggested_traits: vec![TraitKind::Switchable],
                                                    first_seen: now,
                                                    last_seen: now,
                                                }))
                                                .await;
                                        }
                                        if snapshot.erds.contains_key(&ERD_UPPER_OVEN_DOOR_STATE) {
                                            let _ = tx
                                                .send(DriverEvent::Discovery(DiscoveredDevice {
                                                    driver: "smarthq".to_string(),
                                                    external_id: format!("{mac_u}:door_open"),
                                                    name: format!("{} Door", snapshot.nickname),
                                                    manufacturer: Some("GE Appliances".to_string()),
                                                    model: Some("SmartHQ Oven Door".to_string()),
                                                    suggested_traits: vec![TraitKind::BinarySensor],
                                                    first_seen: now,
                                                    last_seen: now,
                                                }))
                                                .await;
                                        }
                                        let has_lower_oven = snapshot.erds.contains_key(&ERD_LOWER_OVEN_COOK_MODE)
                                            || snapshot.erds.contains_key(&ERD_LOWER_OVEN_CURRENT_STATE)
                                            || snapshot.erds.contains_key(&ERD_LOWER_OVEN_DISPLAY_TEMP);
                                        if has_lower_oven {
                                            let _ = tx
                                                .send(DriverEvent::Discovery(DiscoveredDevice {
                                                    driver: "smarthq".to_string(),
                                                    external_id: format!("{mac_u}:lower"),
                                                    name: format!("{} Lower", snapshot.nickname),
                                                    manufacturer: Some("GE Appliances".to_string()),
                                                    model: Some("SmartHQ Lower Oven".to_string()),
                                                    suggested_traits: vec![TraitKind::Climate],
                                                    first_seen: now,
                                                    last_seen: now,
                                                }))
                                                .await;
                                        }
                                        if snapshot.erds.contains_key(&ERD_LOWER_OVEN_LIGHT) {
                                            let _ = tx
                                                .send(DriverEvent::Discovery(DiscoveredDevice {
                                                    driver: "smarthq".to_string(),
                                                    external_id: format!("{mac_u}:lower_light"),
                                                    name: format!("{} Lower Light", snapshot.nickname),
                                                    manufacturer: Some("GE Appliances".to_string()),
                                                    model: Some("SmartHQ Oven Light".to_string()),
                                                    suggested_traits: vec![TraitKind::Switchable],
                                                    first_seen: now,
                                                    last_seen: now,
                                                }))
                                                .await;
                                        }
                                        if snapshot.erds.contains_key(&ERD_LOWER_OVEN_DOOR_STATE) {
                                            let _ = tx
                                                .send(DriverEvent::Discovery(DiscoveredDevice {
                                                    driver: "smarthq".to_string(),
                                                    external_id: format!("{mac_u}:lower_door_open"),
                                                    name: format!("{} Lower Door", snapshot.nickname),
                                                    manufacturer: Some("GE Appliances".to_string()),
                                                    model: Some("SmartHQ Oven Door".to_string()),
                                                    suggested_traits: vec![TraitKind::BinarySensor],
                                                    first_seen: now,
                                                    last_seen: now,
                                                }))
                                                .await;
                                        }
                                    }
                                }
                            }
                            maybe_cmd = cmd_rx.recv() => {
                                let Some(cmd) = maybe_cmd else {
                                    return;
                                };
                                let erd_str = format!("0x{:04X}", cmd.erd_code);
                                let req = json!({
                                    "kind": "websocket#api",
                                    "action": "api",
                                    "host": API_HOST,
                                    "method": "POST",
                                    "path": format!("/v1/appliance/{}/erd/{erd_str}", cmd.mac_addr),
                                    "id": format!("{}-setErd-{erd_str}", cmd.mac_addr),
                                    "body": {
                                        "kind": "appliance#erdListEntry",
                                        "userId": wss.user_id,
                                        "applianceId": cmd.mac_addr,
                                        "erd": erd_str,
                                        "value": cmd.value_hex,
                                        "ackTimeout": 10,
                                        "delay": 0,
                                    }
                                });
                                if let Err(err) = ws.send(Message::Text(req.to_string().into())).await {
                                    warn!(error = %err, "SmartHQ WebSocket command send failed");
                                    break;
                                }
                            }
                            _ = ping_ticker.tick() => {
                                if Instant::now() >= expires_at {
                                    debug!("proactively rotating SmartHQ WebSocket before access token expiry");
                                    cached_token = None;
                                    break;
                                }
                                let ping = json!({
                                    "kind": "websocket#ping",
                                    "id": "keepalive-ping",
                                    "action": "ping",
                                });
                                if ws.send(Message::Text(ping.to_string().into())).await.is_err() {
                                    break;
                                }
                            }
                            _ = list_ticker.tick() => {
                                let list = json!({
                                    "kind": "websocket#api",
                                    "action": "api",
                                    "host": API_HOST,
                                    "method": "GET",
                                    "path": "/v1/appliance",
                                    "id": "List-appliances",
                                });
                                let _ = ws.send(Message::Text(list.to_string().into())).await;
                            }
                        }
                    }
                }
                Err(err) => {
                    if let tokio_tungstenite::tungstenite::Error::Http(ref resp) = err
                        && (resp.status() == 401 || resp.status() == 403)
                    {
                        cached_token = None;
                    }
                    warn!(error = %err, "SmartHQ WebSocket connect failed");
                    let _ = tx
                        .send(DriverEvent::Health(DriverHealth {
                            driver: "smarthq".to_string(),
                            status: DriverStatus::Degraded,
                            message: Some(err.to_string()),
                            last_seen: Utc::now(),
                        }))
                        .await;
                }
            }

            tokio::time::sleep(backoff).await;
            backoff = (backoff * 2).min(Duration::from_secs(60));
        }
    });

    (task, handle)
}

// ---------------------------------------------------------------------------
// Minimal Cookie-Aware HTTP + HTML Form Helpers (for interactive login)
// ---------------------------------------------------------------------------

fn cookie_header(cookies: &HashMap<String, String>) -> String {
    cookies
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("; ")
}

fn absorb_set_cookies(cookies: &mut HashMap<String, String>, headers: &reqwest::header::HeaderMap) {
    for val in headers.get_all(SET_COOKIE) {
        if let Ok(s) = val.to_str()
            && let Some(first) = s.split(';').next()
            && let Some((k, v)) = first.split_once('=')
        {
            cookies.insert(k.trim().to_string(), v.trim().to_string());
        }
    }
}

async fn http_get(
    http: &reqwest::Client,
    cookies: &mut HashMap<String, String>,
    url: &str,
) -> Result<(u16, String, Option<String>)> {
    let mut req = http.get(url);
    if !cookies.is_empty() {
        req = req.header(COOKIE, cookie_header(cookies));
    }
    let resp = req.send().await?;
    let status = resp.status().as_u16();
    absorb_set_cookies(cookies, resp.headers());
    let loc = resp
        .headers()
        .get(LOCATION)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let body = resp.text().await.unwrap_or_default();
    Ok((status, body, loc))
}

async fn http_post_form(
    http: &reqwest::Client,
    cookies: &mut HashMap<String, String>,
    url: &str,
    form_body: &str,
) -> Result<(u16, String, Option<String>)> {
    let mut req = http
        .post(url)
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body(form_body.to_string());
    if !cookies.is_empty() {
        req = req.header(COOKIE, cookie_header(cookies));
    }
    let resp = req.send().await?;
    let status = resp.status().as_u16();
    absorb_set_cookies(cookies, resp.headers());
    let loc = resp
        .headers()
        .get(LOCATION)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let body = resp.text().await.unwrap_or_default();
    Ok((status, body, loc))
}

fn extract_attr(tag: &str, attr: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let needle = format!("{attr}=");
    let pos = lower.find(&needle)?;
    let rest = &tag[pos + needle.len()..];
    let mut chars = rest.chars();
    let quote = chars.next()?;
    if quote == '"' || quote == '\'' {
        let end = rest[1..].find(quote)?;
        Some(rest[1..1 + end].to_string())
    } else {
        let end = rest
            .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
            .unwrap_or(rest.len());
        Some(rest[..end].to_string())
    }
}

fn extract_form_inputs(html: &str, form_id: Option<&str>) -> HashMap<String, String> {
    let section = if let Some(fid) = form_id {
        let needle1 = format!("id=\"{fid}\"");
        let needle2 = format!("id='{fid}'");
        if let Some(start) = html.find(&needle1).or_else(|| html.find(&needle2)) {
            let tail = &html[start..];
            let end = tail
                .to_ascii_lowercase()
                .find("</form>")
                .unwrap_or(tail.len());
            &tail[..end]
        } else {
            return HashMap::new();
        }
    } else {
        html
    };

    let mut out = HashMap::new();
    let mut rest = section;
    while let Some(pos) = rest.to_ascii_lowercase().find("<input") {
        let tag_start = &rest[pos..];
        let Some(end) = tag_start.find('>') else {
            break;
        };
        let tag = &tag_start[..=end];
        if let Some(name) = extract_attr(tag, "name")
            && !name.is_empty()
        {
            let value = extract_attr(tag, "value").unwrap_or_default();
            out.insert(name, value);
        }
        rest = &tag_start[end + 1..];
    }
    out
}

fn extract_csrf_token(html: &str) -> Option<String> {
    let inputs = extract_form_inputs(html, None);
    if let Some(v) = inputs.get("_csrf").filter(|v| !v.is_empty()) {
        return Some(v.clone());
    }
    let mut rest = html;
    while let Some(pos) = rest.to_ascii_lowercase().find("<meta") {
        let tag_start = &rest[pos..];
        let Some(end) = tag_start.find('>') else {
            break;
        };
        let tag = &tag_start[..=end];
        if extract_attr(tag, "name").as_deref() == Some("_csrf")
            && let Some(content) = extract_attr(tag, "content").filter(|v| !v.is_empty())
        {
            return Some(content);
        }
        rest = &tag_start[end + 1..];
    }
    None
}

fn extract_mfa_methods(html: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = html;
    while let Some(pos) = rest.to_ascii_lowercase().find("<button") {
        let tag_start = &rest[pos..];
        let Some(end) = tag_start.find('>') else {
            break;
        };
        let tag = &tag_start[..=end];
        if let Some(name) = extract_attr(tag, "name")
            && name.ends_with("_btn")
            && let Some(val) = extract_attr(tag, "value").filter(|v| !v.is_empty())
        {
            out.push(val);
        }
        rest = &tag_start[end + 1..];
    }
    out
}

fn extract_code_from_location(loc: &str) -> Option<String> {
    let query = loc.split_once('?')?.1.split('#').next()?;
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=')
            && k == "code"
            && !v.is_empty()
        {
            return Some(v.to_string());
        }
    }
    None
}

fn encode_form(pairs: &[(&str, &str)]) -> String {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_and_decodes_oven_cook_mode_and_temp() {
        // 350°F = 176.67°C -> 0x015E
        let encoded = encode_oven_cook_mode("bake", Some(fahrenheit_to_celsius(350.0))).unwrap();
        assert_eq!(encoded, "01015e00000000000000000000");
        let decoded = decode_oven_cook_mode(&encoded).unwrap();
        assert_eq!(decoded.mode_code, 1);
        assert_eq!(decoded.mode_name, "bake");
        assert_eq!(decoded.target_temp_f, 350);

        let off = encode_oven_cook_mode("off", None).unwrap();
        assert_eq!(off, "00000000000000000000000000");
        assert_eq!(decode_oven_cook_mode(&off).unwrap().mode_name, "off");
    }

    #[test]
    fn decodes_oven_display_temp_state_and_timespans() {
        assert_eq!(decode_erd_u16("019A"), Some(410));
        assert_eq!(decode_oven_state("01"), "bake_preheat");
        assert_eq!(decode_oven_state("05"), "bake");
        assert_eq!(decode_oven_state("5A"), "air_fry");
        assert_eq!(decode_erd_timespan_mins("002D"), Some(45));
        assert_eq!(decode_erd_timespan_mins("FFFF"), None);
    }

    #[test]
    fn extracts_form_inputs_and_csrf_from_html() {
        let html = r#"<form id="frmsignin"><input type="hidden" name="_csrf" value="abc123"/><input name="authorized" value="no"/></form>"#;
        let form = extract_form_inputs(html, Some("frmsignin"));
        assert_eq!(form.get("_csrf").map(String::as_str), Some("abc123"));
        assert_eq!(form.get("authorized").map(String::as_str), Some("no"));
        assert_eq!(extract_csrf_token(html).as_deref(), Some("abc123"));
    }

    #[test]
    fn normalizes_wss_endpoint_path_and_default_port() {
        assert_eq!(
            normalize_wss_endpoint("wss://ws-us-east-1.brillion.geappliances.com?access_token=abc"),
            "wss://ws-us-east-1.brillion.geappliances.com/?access_token=abc",
        );
        assert_eq!(
            normalize_wss_endpoint(
                "wss://ws-us-east-1.brillion.geappliances.com:443?access_token=abc"
            ),
            "wss://ws-us-east-1.brillion.geappliances.com/?access_token=abc",
        );
        assert_eq!(
            normalize_wss_endpoint(
                "wss://ws-us-east-1.brillion.geappliances.com/?access_token=abc"
            ),
            "wss://ws-us-east-1.brillion.geappliances.com/?access_token=abc",
        );
    }
}
