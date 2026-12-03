//! Native local LG webOS TV SSAP WebSocket driver (`ws://<host>:3000`).

use std::time::Duration;

use chrono::Utc;
use domus_core::{
    DiscoveredDevice, DriverHealth, DriverStatus, MediaPlaybackState, TraitKind, TraitValue,
    ValueQuality,
};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;

use crate::DriverEvent;

#[derive(Debug, Clone)]
pub struct WebOsDeviceTarget {
    pub id: String,
    pub host: String,
    pub client_key: Option<String>,
}

pub fn spawn_webos_drivers(
    targets: Vec<WebOsDeviceTarget>,
    tx: mpsc::Sender<DriverEvent>,
) -> Vec<tokio::task::JoinHandle<()>> {
    targets
        .into_iter()
        .map(|target| {
            let tx = tx.clone();
            tokio::spawn(async move {
                let driver_name = format!("webos:{}", target.id);
                let url = format!("ws://{}:3000", target.host.trim_end_matches('/'));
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

                            while let Some(frame) = ws.next().await {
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
                        Err(_) => {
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
            })
        })
        .collect()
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
