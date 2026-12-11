//! Native local LG webOS TV SSAP WebSocket driver with Wake-on-LAN power-on
//! support.
//!
//! Connects over `wss://<host>:3001` first and falls back to `ws://<host>:3000`,
//! like `aiowebostv`: newer firmware still accepts TCP on port 3000 but never
//! answers the WebSocket handshake there, while older webOS only serves
//! `ws://`. The scheme that connected last is tried first on reconnect.

use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use chrono::Utc;
use domus_core::{
    DiscoveredDevice, DriverHealth, DriverStatus, MediaPlaybackState, TraitKind, TraitValue,
    ValueQuality,
};
use futures_util::{SinkExt, StreamExt};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, verify_tls12_signature, verify_tls13_signature};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct, Error as TlsError, SignatureScheme};
use serde_json::{Value, json};
use tokio::net::{TcpStream, UdpSocket};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{
    Connector, MaybeTlsStream, WebSocketStream, connect_async_tls_with_config,
};
use tracing::{debug, info};

use crate::DriverEvent;

const WS_PORT: u16 = 3000;
const WSS_PORT: u16 = 3001;
/// Port 3000 on newer firmware accepts TCP and then hangs, so bound each attempt.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const RECONNECT_DELAY: Duration = Duration::from_secs(15);

const REGISTER_ID: &str = "register-1";
const FOREGROUND_APP_ID: &str = "fg-app";
const POWER_STATE_ID: &str = "power-state";

type SsapStream = WebSocketStream<MaybeTlsStream<TcpStream>>;

#[derive(Debug, Clone)]
pub struct WebOsDeviceTarget {
    pub id: String,
    pub host: String,
    pub mac: Option<String>,
    pub client_key: Option<String>,
}

/// Outbound command queued for a connected LG webOS TV.
#[derive(Debug, Clone)]
pub enum WebOsCommand {
    PowerOff,
    SetVolume(u8),
    LaunchApp(String),
    MediaPlay,
    MediaPause,
    MediaStop,
}

/// Handle used by `DriverDispatcher` to control a webOS TV.
#[derive(Clone)]
pub struct WebOsCommandHandle {
    tx: mpsc::UnboundedSender<WebOsCommand>,
    connected: Arc<AtomicBool>,
    mac: Option<String>,
}

impl WebOsCommandHandle {
    pub fn is_connected(&self) -> bool {
        self.connected.load(Ordering::Relaxed)
    }

    pub fn send(&self, cmd: WebOsCommand) -> anyhow::Result<()> {
        self.tx
            .send(cmd)
            .map_err(|_| anyhow::anyhow!("webOS driver channel closed"))
    }

    pub async fn wake_on_lan(&self) -> anyhow::Result<()> {
        let mac = self.mac.as_deref().ok_or_else(|| {
            anyhow::anyhow!("webOS target has no `mac` configured for Wake-on-LAN")
        })?;
        send_wake_on_lan(mac).await
    }
}

/// TV state assembled from the power-state and foreground-app subscriptions.
#[derive(Debug, Default, Clone, PartialEq)]
struct TvState {
    /// `getPowerState` `state`, e.g. `Active`, `Screen Saver`, `Active Standby`.
    power: Option<String>,
    foreground_app: Option<String>,
}

impl TvState {
    fn playback_state(&self) -> MediaPlaybackState {
        match self.power.as_deref() {
            // Quick Start+ keeps SSAP reachable while the TV is in standby.
            Some("Active Standby" | "Suspend" | "Power Off") => MediaPlaybackState::Off,
            // The TV is on but shows nothing: no input signal or screen blanked.
            Some("Screen Saver" | "Screen Off") => MediaPlaybackState::Idle,
            _ if self.app().is_some() => MediaPlaybackState::Playing,
            _ => MediaPlaybackState::Idle,
        }
    }

    fn app(&self) -> Option<&str> {
        self.foreground_app.as_deref().filter(|app| !app.is_empty())
    }

    fn media_player(&self) -> TraitValue {
        let state = self.playback_state();
        let app = (state != MediaPlaybackState::Off)
            .then(|| self.app().map(ToString::to_string))
            .flatten();
        TraitValue::MediaPlayer {
            state,
            volume: None,
            title: app.clone(),
            content_id: app,
            repeat: None,
            group_members: Vec::new(),
        }
    }
}

pub fn spawn_webos_drivers(
    targets: Vec<WebOsDeviceTarget>,
    tx: mpsc::Sender<DriverEvent>,
) -> (
    Vec<tokio::task::JoinHandle<()>>,
    HashMap<String, WebOsCommandHandle>,
) {
    let mut handles = Vec::with_capacity(targets.len());
    let mut cmd_handles = HashMap::with_capacity(targets.len());
    let tls = webos_tls_config();

    for target in targets {
        let tx = tx.clone();
        let tls = tls.clone();
        let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel::<WebOsCommand>();
        let connected = Arc::new(AtomicBool::new(false));
        let handle = WebOsCommandHandle {
            tx: cmd_tx,
            connected: connected.clone(),
            mac: target.mac.clone(),
        };
        cmd_handles.insert(target.id.clone(), handle);

        handles.push(tokio::spawn(async move {
            let driver_name = format!("webos:{}", target.id);
            let mut prefer_wss = true;
            let mut signed_manifest = true;

            loop {
                match connect_ssap(&target.host, &tls, prefer_wss).await {
                    Ok((ws, used_wss)) => {
                        prefer_wss = used_wss;
                        run_session(
                            ws,
                            &target,
                            &driver_name,
                            &tx,
                            &mut cmd_rx,
                            &connected,
                            &mut signed_manifest,
                        )
                        .await;
                        connected.store(false, Ordering::Relaxed);
                    }
                    Err(err) => {
                        debug!(target_id = %target.id, error = %err, "webOS TV unreachable");
                        connected.store(false, Ordering::Relaxed);
                        // Drain stale queued commands while TV is off so reconnecting doesn't replay old clicks.
                        while cmd_rx.try_recv().is_ok() {}
                        // TV is powered off on LAN; report MediaPlaybackState::Off cleanly.
                        let off = TvState {
                            power: Some("Power Off".to_string()),
                            foreground_app: None,
                        };
                        send_observation(&tx, &target.id, &off).await;
                        send_health(
                            &tx,
                            &driver_name,
                            DriverStatus::Healthy,
                            "standby / powered off",
                        )
                        .await;
                    }
                }
                tokio::time::sleep(RECONNECT_DELAY).await;
            }
        }));
    }

    (handles, cmd_handles)
}

/// Runs one registered SSAP session until the socket closes or errors.
///
/// `signed_manifest` persists across sessions: registration starts with the
/// manifest that last worked and switches to the other one once on rejection.
#[allow(clippy::too_many_arguments)]
async fn run_session(
    mut ws: SsapStream,
    target: &WebOsDeviceTarget,
    driver_name: &str,
    tx: &mpsc::Sender<DriverEvent>,
    cmd_rx: &mut mpsc::UnboundedReceiver<WebOsCommand>,
    connected: &AtomicBool,
    signed_manifest: &mut bool,
) {
    let mut retried_registration = false;
    let reg = build_register_payload(target.client_key.as_deref(), *signed_manifest);
    if ws
        .send(Message::Text(reg.to_string().into()))
        .await
        .is_err()
    {
        return;
    }
    let now = Utc::now();
    let _ = tx
        .send(DriverEvent::Discovery(DiscoveredDevice {
            driver: "webos".to_string(),
            external_id: target.id.clone(),
            name: format!("LG webOS {}", target.id),
            manufacturer: Some("LG".to_string()),
            model: Some("webOS TV".to_string()),
            suggested_traits: vec![TraitKind::MediaPlayer],
            first_seen: now,
            last_seen: now,
        }))
        .await;

    let req_seq = AtomicU64::new(10);
    let mut state = TvState::default();

    loop {
        tokio::select! {
            Some(cmd) = cmd_rx.recv() => {
                let seq = req_seq.fetch_add(1, Ordering::Relaxed);
                let payload = build_ssap_command(seq, &cmd);
                if ws.send(Message::Text(payload.to_string().into())).await.is_err() {
                    return;
                }
            }
            frame = ws.next() => {
                let Some(Ok(msg)) = frame else { return };
                let txt = match msg {
                    Message::Text(t) => t,
                    Message::Ping(payload) => {
                        if ws.send(Message::Pong(payload)).await.is_err() {
                            return;
                        }
                        continue;
                    }
                    Message::Close(_) => return,
                    _ => continue,
                };
                let Ok(val) = serde_json::from_str::<Value>(&txt) else {
                    continue;
                };
                let id = val.get("id").and_then(Value::as_str).unwrap_or_default();
                match val.get("type").and_then(Value::as_str) {
                    Some("registered") => {
                        connected.store(true, Ordering::Relaxed);
                        if target.client_key.is_none()
                            && let Some(new_key) = val
                                .get("payload")
                                .and_then(|p| p.get("client-key"))
                                .and_then(Value::as_str)
                        {
                            info!(
                                target_id = %target.id,
                                client_key = %new_key,
                                "LG webOS TV paired; save client_key in domusd.toml"
                            );
                        }
                        for sub in [
                            subscribe_message(FOREGROUND_APP_ID, "ssap://com.webos.applicationManager/getForegroundAppInfo"),
                            subscribe_message(POWER_STATE_ID, "ssap://com.webos.service.tvpower/power/getPowerState"),
                        ] {
                            if ws.send(Message::Text(sub.to_string().into())).await.is_err() {
                                return;
                            }
                        }
                        send_health(tx, driver_name, DriverStatus::Healthy, "registered").await;
                    }
                    Some("error") if id == REGISTER_ID => {
                        let err_msg = val
                            .get("error")
                            .and_then(Value::as_str)
                            .unwrap_or("SSAP error");
                        // Newer firmware rejects the signed manifest ("blacklisted
                        // certificate"); older firmware needs it. Try the other one once.
                        *signed_manifest = !*signed_manifest;
                        if !retried_registration {
                            retried_registration = true;
                            debug!(target_id = %target.id, error = err_msg, signed = *signed_manifest, "webOS registration rejected, retrying with the other manifest");
                            let reg = build_register_payload(target.client_key.as_deref(), *signed_manifest);
                            if ws.send(Message::Text(reg.to_string().into())).await.is_err() {
                                return;
                            }
                            continue;
                        }
                        send_health(tx, driver_name, DriverStatus::Degraded, err_msg).await;
                    }
                    Some("error") => {
                        // Older webOS lacks the tvpower service; app reporting still works.
                        debug!(target_id = %target.id, id, error = ?val.get("error"), "webOS request failed");
                    }
                    Some("response") => {
                        let Some(payload) = val.get("payload") else { continue };
                        let mut next = state.clone();
                        match id {
                            FOREGROUND_APP_ID => {
                                next.foreground_app = payload
                                    .get("appId")
                                    .and_then(Value::as_str)
                                    .map(ToString::to_string);
                            }
                            POWER_STATE_ID => {
                                let Some(power) = payload.get("state").and_then(Value::as_str) else {
                                    continue;
                                };
                                next.power = Some(power.to_string());
                                send_health(tx, driver_name, DriverStatus::Healthy, &format!("registered; power state {power}")).await;
                            }
                            _ => continue,
                        }
                        if next != state {
                            state = next;
                            send_observation(tx, &target.id, &state).await;
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

fn subscribe_message(id: &str, uri: &str) -> Value {
    json!({ "id": id, "type": "subscribe", "uri": uri })
}

async fn send_observation(tx: &mpsc::Sender<DriverEvent>, target_id: &str, state: &TvState) {
    let _ = tx
        .send(DriverEvent::Observation {
            driver: "webos".to_string(),
            external_device: target_id.to_string(),
            values: vec![state.media_player()],
            quality: ValueQuality::Ok,
        })
        .await;
}

async fn send_health(
    tx: &mpsc::Sender<DriverEvent>,
    driver_name: &str,
    status: DriverStatus,
    message: &str,
) {
    let _ = tx
        .send(DriverEvent::Health(DriverHealth {
            driver: driver_name.to_string(),
            status,
            message: Some(message.to_string()),
            last_seen: Utc::now(),
        }))
        .await;
}

/// Tries the preferred scheme, then the other one. Returns the stream and
/// whether it is `wss://`.
async fn connect_ssap(
    host: &str,
    tls: &Arc<ClientConfig>,
    prefer_wss: bool,
) -> anyhow::Result<(SsapStream, bool)> {
    let host = host.trim_end_matches('/');
    let wss = format!("wss://{host}:{WSS_PORT}");
    let ws = format!("ws://{host}:{WS_PORT}");
    let (first, second) = if prefer_wss { (wss, ws) } else { (ws, wss) };
    match connect_one(&first, tls).await {
        Ok(stream) => return Ok((stream, prefer_wss)),
        Err(err) => debug!(url = %first, error = %err, "webOS connect failed, trying other scheme"),
    }
    let stream = connect_one(&second, tls).await?;
    Ok((stream, !prefer_wss))
}

async fn connect_one(url: &str, tls: &Arc<ClientConfig>) -> anyhow::Result<SsapStream> {
    let connector = Connector::Rustls(tls.clone());
    let (stream, _) = tokio::time::timeout(
        CONNECT_TIMEOUT,
        connect_async_tls_with_config(url, None, false, Some(connector)),
    )
    .await
    .map_err(|_| anyhow::anyhow!("timed out connecting to {url}"))??;
    Ok(stream)
}

/// TLS config for the TV's SSAP port. webOS TVs present a certificate chained
/// to LG's private CA without the TV's IP in its SANs, so, like `aiowebostv`
/// and the LG mobile apps, accept any certificate while still checking the
/// handshake signatures.
fn webos_tls_config() -> Arc<ClientConfig> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let verifier = Arc::new(AnyWebOsCertVerifier {
        provider: provider.clone(),
    });
    let cfg = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("ring provider supports the default TLS versions")
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth();
    Arc::new(cfg)
}

#[derive(Debug)]
struct AnyWebOsCertVerifier {
    provider: Arc<CryptoProvider>,
}

impl ServerCertVerifier for AnyWebOsCertVerifier {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, TlsError> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, TlsError> {
        verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

pub fn build_ssap_command(seq: u64, cmd: &WebOsCommand) -> Value {
    let id = format!("cmd-{seq}");
    match cmd {
        WebOsCommand::PowerOff => json!({
            "id": id,
            "type": "request",
            "uri": "ssap://system/turnOff"
        }),
        WebOsCommand::SetVolume(vol) => json!({
            "id": id,
            "type": "request",
            "uri": "ssap://audio/setVolume",
            "payload": { "volume": (*vol).min(100) }
        }),
        WebOsCommand::LaunchApp(app_id) => json!({
            "id": id,
            "type": "request",
            "uri": "ssap://system.launcher/launch",
            "payload": { "id": app_id }
        }),
        WebOsCommand::MediaPlay => json!({
            "id": id,
            "type": "request",
            "uri": "ssap://media.controls/play"
        }),
        WebOsCommand::MediaPause => json!({
            "id": id,
            "type": "request",
            "uri": "ssap://media.controls/pause"
        }),
        WebOsCommand::MediaStop => json!({
            "id": id,
            "type": "request",
            "uri": "ssap://media.controls/stop"
        }),
    }
}

/// Build a 102-byte Wake-on-LAN magic packet (`6×0xFF` + `16×MAC`).
pub fn build_wol_packet(mac: &str) -> anyhow::Result<[u8; 102]> {
    let bytes = crate::parse_mac_bytes(mac)
        .ok_or_else(|| anyhow::anyhow!("invalid MAC address '{mac}' for Wake-on-LAN"))?;
    let mut packet = [0u8; 102];
    packet[..6].fill(0xFF);
    for i in 0..16 {
        let offset = 6 + i * 6;
        packet[offset..offset + 6].copy_from_slice(&bytes);
    }
    Ok(packet)
}

/// Broadcast a Wake-on-LAN magic packet on UDP port 9.
pub async fn send_wake_on_lan(mac: &str) -> anyhow::Result<()> {
    let packet = build_wol_packet(mac)?;
    let sock = UdpSocket::bind(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0)).await?;
    sock.set_broadcast(true)?;
    sock.send_to(&packet, SocketAddrV4::new(Ipv4Addr::BROADCAST, 9))
        .await?;
    Ok(())
}

/// Signature of LG's "LG Remote App" manifest below. Every common webOS client
/// (`aiowebostv`, `lgtv2`, `PyWebOSTV`) registers with this manifest. Older
/// firmware requires it; newer firmware rejects it as a blacklisted
/// certificate and accepts the same manifest unsigned.
const LG_REMOTE_APP_SIGNATURE: &str = concat!(
    "eyJhbGdvcml0aG0iOiJSU0EtU0hBMjU2Iiwia2V5SWQiOiJ0ZXN0LXNpZ25pbm",
    "ctY2VydCIsInNpZ25hdHVyZVZlcnNpb24iOjF9.hrVRgjCwXVvE2OOSpDZ58hR",
    "+59aFNwYDyjQgKk3auukd7pcegmE2CzPCa0bJ0ZsRAcKkCTJrWo5iDzNhMBWRy",
    "aMOv5zWSrthlf7G128qvIlpMT0YNY+n/FaOHE73uLrS/g7swl3/qH/BGFG2Hu4",
    "RlL48eb3lLKqTt2xKHdCs6Cd4RMfJPYnzgvI4BNrFUKsjkcu+WD4OO2A27Pq1n",
    "50cMchmcaXadJhGrOqH5YmHdOCj5NSHzJYrsW0HPlpuAx/ECMeIZYDh6RMqaFM",
    "2DXzdKX9NmmyqzJ3o/0lkk/N97gfVRLW5hA29yeAwaCViZNCP8iC9aO0q9fQoj",
    "oa7NQnAtw==",
);

/// Builds the SSAP `register` message. Without `signed`, sends the manifest
/// unsigned with its signed permissions merged in, as `aiowebostv` does.
pub fn build_register_payload(client_key: Option<&str>, signed: bool) -> Value {
    let mut payload = json!({
        "forcePairing": false,
        "pairingType": "PROMPT",
        "manifest": {
            "manifestVersion": 1,
            "appVersion": "1.1",
            "permissions": [
                "LAUNCH",
                "LAUNCH_WEBAPP",
                "APP_TO_APP",
                "CLOSE",
                "TEST_OPEN",
                "TEST_PROTECTED",
                "CONTROL_AUDIO",
                "CONTROL_DISPLAY",
                "CONTROL_INPUT_JOYSTICK",
                "CONTROL_INPUT_MEDIA_RECORDING",
                "CONTROL_INPUT_MEDIA_PLAYBACK",
                "CONTROL_INPUT_TV",
                "CONTROL_POWER",
                "CONTROL_TV_SCREEN",
                "READ_APP_STATUS",
                "READ_CURRENT_CHANNEL",
                "READ_INPUT_DEVICE_LIST",
                "READ_NETWORK_STATE",
                "READ_RUNNING_APPS",
                "READ_TV_CHANNEL_LIST",
                "WRITE_NOTIFICATION_TOAST",
                "READ_POWER_STATE",
                "READ_COUNTRY_INFO",
                "CONTROL_INPUT_TEXT",
                "CONTROL_MOUSE_AND_KEYBOARD",
                "READ_INSTALLED_APPS",
                "READ_SETTINGS"
            ],
            "signatures": [
                { "signature": LG_REMOTE_APP_SIGNATURE, "signatureVersion": 1 }
            ],
            "signed": {
                "appId": "com.lge.test",
                "created": "20140509",
                "localizedAppNames": {
                    "": "LG Remote App",
                    "ko-KR": "리모컨 앱",
                    "zxx-XX": "ЛГ Rэмotэ AПП"
                },
                "localizedVendorNames": { "": "LG Electronics" },
                "permissions": [
                    "TEST_SECURE",
                    "CONTROL_INPUT_TEXT",
                    "CONTROL_MOUSE_AND_KEYBOARD",
                    "READ_INSTALLED_APPS",
                    "READ_LGE_SDX",
                    "READ_NOTIFICATIONS",
                    "SEARCH",
                    "WRITE_SETTINGS",
                    "WRITE_NOTIFICATION_ALERT",
                    "CONTROL_POWER",
                    "READ_CURRENT_CHANNEL",
                    "READ_RUNNING_APPS",
                    "READ_UPDATE_INFO",
                    "UPDATE_FROM_REMOTE_APP",
                    "READ_LGE_TV_INPUT_EVENTS",
                    "READ_TV_CURRENT_TIME"
                ],
                "serial": "2f930e2d2cfe083771f68e4fe7bb07",
                "vendorId": "com.lge"
            }
        }
    });
    if !signed && let Some(manifest) = payload["manifest"].as_object_mut() {
        manifest.remove("signatures");
        let mut permissions: Vec<Value> = manifest
            .remove("signed")
            .and_then(|signed| signed.get("permissions").cloned())
            .and_then(|p| p.as_array().cloned())
            .unwrap_or_default();
        if let Some(Value::Array(base)) = manifest.get("permissions") {
            permissions.extend(base.iter().cloned());
        }
        let mut permissions: Vec<String> = permissions
            .into_iter()
            .filter_map(|p| p.as_str().map(ToString::to_string))
            .collect();
        permissions.sort();
        permissions.dedup();
        manifest.insert("permissions".to_string(), json!(permissions));
    }
    if let Some(key) = client_key
        && let Some(obj) = payload.as_object_mut()
    {
        obj.insert("client-key".to_string(), json!(key));
    }
    json!({
        "id": REGISTER_ID,
        "type": "register",
        "payload": payload
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_valid_wol_magic_packet() {
        let pkt = build_wol_packet("aa:bb:cc:dd:ee:ff").unwrap();
        assert_eq!(&pkt[..6], &[0xFF; 6]);
        for i in 0..16 {
            assert_eq!(
                &pkt[6 + i * 6..12 + i * 6],
                &[0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF]
            );
        }
    }

    #[test]
    fn builds_ssap_commands() {
        let off = build_ssap_command(11, &WebOsCommand::PowerOff);
        assert_eq!(off["uri"], "ssap://system/turnOff");
        let vol = build_ssap_command(12, &WebOsCommand::SetVolume(42));
        assert_eq!(vol["uri"], "ssap://audio/setVolume");
        assert_eq!(vol["payload"]["volume"], 42);
        let launch = build_ssap_command(13, &WebOsCommand::LaunchApp("netflix".into()));
        assert_eq!(launch["uri"], "ssap://system.launcher/launch");
        assert_eq!(launch["payload"]["id"], "netflix");
    }

    #[test]
    fn register_payload_uses_signed_manifest_and_client_key() {
        let reg = build_register_payload(Some("abc"), true);
        assert_eq!(reg["id"], REGISTER_ID);
        assert_eq!(reg["payload"]["client-key"], "abc");
        let manifest = &reg["payload"]["manifest"];
        assert_eq!(manifest["signed"]["appId"], "com.lge.test");
        assert_eq!(
            manifest["signatures"][0]["signature"],
            LG_REMOTE_APP_SIGNATURE
        );
        assert!(
            manifest["permissions"]
                .as_array()
                .unwrap()
                .contains(&json!("READ_POWER_STATE"))
        );
        assert!(
            build_register_payload(None, true)["payload"]
                .get("client-key")
                .is_none()
        );
    }

    #[test]
    fn unsigned_register_payload_merges_signed_permissions() {
        let reg = build_register_payload(Some("abc"), false);
        assert_eq!(reg["payload"]["client-key"], "abc");
        let manifest = &reg["payload"]["manifest"];
        assert!(manifest.get("signatures").is_none());
        assert!(manifest.get("signed").is_none());
        let permissions: Vec<&str> = manifest["permissions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p.as_str().unwrap())
            .collect();
        // From the base list, from the signed list, and in both (deduplicated).
        for p in [
            "READ_POWER_STATE",
            "READ_LGE_TV_INPUT_EVENTS",
            "CONTROL_POWER",
        ] {
            assert_eq!(permissions.iter().filter(|x| **x == p).count(), 1, "{p}");
        }
        assert!(permissions.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn maps_power_state_to_playback_state() {
        let state = |power: Option<&str>, app: Option<&str>| TvState {
            power: power.map(ToString::to_string),
            foreground_app: app.map(ToString::to_string),
        };
        let hdmi = Some("com.webos.app.hdmi3");
        assert_eq!(
            state(Some("Active"), hdmi).playback_state(),
            MediaPlaybackState::Playing
        );
        assert_eq!(
            state(Some("Screen Saver"), hdmi).playback_state(),
            MediaPlaybackState::Idle
        );
        assert_eq!(
            state(Some("Screen Off"), hdmi).playback_state(),
            MediaPlaybackState::Idle
        );
        assert_eq!(
            state(Some("Active Standby"), hdmi).playback_state(),
            MediaPlaybackState::Off
        );
        // Older webOS without the tvpower service reports only the app.
        assert_eq!(
            state(None, hdmi).playback_state(),
            MediaPlaybackState::Playing
        );
        assert_eq!(
            state(None, Some("")).playback_state(),
            MediaPlaybackState::Idle
        );

        let TraitValue::MediaPlayer { title, .. } = state(Some("Suspend"), hdmi).media_player()
        else {
            panic!("expected media player");
        };
        assert_eq!(title, None);
    }
}
