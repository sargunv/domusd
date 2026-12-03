//! Native local LG webOS TV SSAP WebSocket driver (`ws://<host>:3000`) with
//! Wake-on-LAN power-on support.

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
use serde_json::{Value, json};
use tokio::net::UdpSocket;
use tokio::sync::mpsc;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;
use tracing::info;

use crate::DriverEvent;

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

pub fn spawn_webos_drivers(
    targets: Vec<WebOsDeviceTarget>,
    tx: mpsc::Sender<DriverEvent>,
) -> (
    Vec<tokio::task::JoinHandle<()>>,
    HashMap<String, WebOsCommandHandle>,
) {
    let mut handles = Vec::with_capacity(targets.len());
    let mut cmd_handles = HashMap::with_capacity(targets.len());

    for target in targets {
        let tx = tx.clone();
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
            let url = format!("ws://{}:3000", target.host.trim_end_matches('/'));
            let req_seq = AtomicU64::new(10);

            loop {
                match connect_async(&url).await {
                    Ok((mut ws, _)) => {
                        let reg = build_register_payload(target.client_key.as_deref());
                        if ws.send(Message::Text(reg.to_string().into())).await.is_err() {
                            tokio::time::sleep(Duration::from_secs(15)).await;
                            continue;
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

                        loop {
                            tokio::select! {
                                Some(cmd) = cmd_rx.recv() => {
                                    let seq = req_seq.fetch_add(1, Ordering::Relaxed);
                                    let payload = build_ssap_command(seq, &cmd);
                                    if ws.send(Message::Text(payload.to_string().into())).await.is_err() {
                                        break;
                                    }
                                }
                                frame = ws.next() => {
                                    let Some(frame) = frame else { break };
                                    let msg = match frame {
                                        Ok(m) => m,
                                        Err(_) => break,
                                    };
                                    let txt = match msg {
                                        Message::Text(t) => t,
                                        Message::Ping(payload) => {
                                            if ws.send(Message::Pong(payload)).await.is_err() {
                                                break;
                                            }
                                            continue;
                                        }
                                        Message::Pong(_) | Message::Binary(_) | Message::Frame(_) => {
                                            continue;
                                        }
                                        Message::Close(_) => break,
                                    };
                                    let Ok(val) = serde_json::from_str::<Value>(&txt) else {
                                        continue;
                                    };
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
                                            let sub = json!({
                                                "id": "fg-app",
                                                "type": "subscribe",
                                                "uri": "ssap://com.webos.applicationManager/getForegroundAppInfo"
                                            });
                                            if ws
                                                .send(Message::Text(sub.to_string().into()))
                                                .await
                                                .is_err()
                                            {
                                                break;
                                            }
                                            let _ = tx
                                                .send(DriverEvent::Health(DriverHealth {
                                                    driver: driver_name.clone(),
                                                    status: DriverStatus::Healthy,
                                                    message: Some("registered".to_string()),
                                                    last_seen: Utc::now(),
                                                }))
                                                .await;
                                        }
                                        Some("error") => {
                                            let err_msg = val
                                                .get("error")
                                                .and_then(Value::as_str)
                                                .unwrap_or("SSAP error")
                                                .to_string();
                                            let _ = tx
                                                .send(DriverEvent::Health(DriverHealth {
                                                    driver: driver_name.clone(),
                                                    status: DriverStatus::Degraded,
                                                    message: Some(err_msg),
                                                    last_seen: Utc::now(),
                                                }))
                                                .await;
                                        }
                                        Some("response") => {
                                            if let Some(app_id) = val
                                                .get("payload")
                                                .and_then(|p| p.get("appId"))
                                                .and_then(Value::as_str)
                                            {
                                                let _ = tx
                                                    .send(DriverEvent::Observation {
                                                        driver: "webos".to_string(),
                                                        external_device: target.id.clone(),
                                                        values: vec![TraitValue::MediaPlayer {
                                                            state: MediaPlaybackState::Playing,
                                                            volume: None,
                                                            title: Some(app_id.to_string()),
                                                            content_id: Some(app_id.to_string()),
                                                            repeat: None,
                                                            group_members: Vec::new(),
                                                        }],
                                                        quality: ValueQuality::Ok,
                                                    })
                                                    .await;
                                            }
                                        }
                                        _ => {}
                                    }
                                }
                            }
                        }
                        connected.store(false, Ordering::Relaxed);
                    }
                    Err(_) => {
                        connected.store(false, Ordering::Relaxed);
                        // Drain stale queued commands while TV is off so reconnecting doesn't replay old clicks.
                        while cmd_rx.try_recv().is_ok() {}
                        // TV is powered off on LAN; report MediaPlaybackState::Off cleanly.
                        let _ = tx
                            .send(DriverEvent::Observation {
                                driver: "webos".to_string(),
                                external_device: target.id.clone(),
                                values: vec![TraitValue::MediaPlayer {
                                    state: MediaPlaybackState::Off,
                                    volume: None,
                                    title: None,
                                    content_id: None,
                                    repeat: None,
                                    group_members: Vec::new(),
                                }],
                                quality: ValueQuality::Ok,
                            })
                            .await;
                        let _ = tx
                            .send(DriverEvent::Health(DriverHealth {
                                driver: driver_name.clone(),
                                status: DriverStatus::Healthy,
                                message: Some("standby / powered off".to_string()),
                                last_seen: Utc::now(),
                            }))
                            .await;
                    }
                }
                tokio::time::sleep(Duration::from_secs(15)).await;
            }
        }));
    }

    (handles, cmd_handles)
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

pub fn build_register_payload(client_key: Option<&str>) -> Value {
    let mut payload = json!({
        "forcePairing": false,
        "pairingType": "PROMPT",
        "manifest": {
            "manifestVersion": 1,
            "appVersion": "1.0",
            "permissions": [
                "LAUNCH",
                "CONTROL_POWER",
                "CONTROL_AUDIO",
                "CONTROL_INPUT_MEDIA_PLAYBACK",
                "READ_RUNNING_APPS",
                "READ_CURRENT_CHANNEL",
                "READ_INPUT_DEVICE_LIST"
            ]
        }
    });
    if let Some(key) = client_key
        && let Some(obj) = payload.as_object_mut()
    {
        obj.insert("client-key".to_string(), json!(key));
    }
    json!({
        "id": "register-1",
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
}
