use std::time::Duration;

use chrono::Utc;
use domus_core::{
    ButtonPress, DiscoveredDevice, DriverHealth, DriverStatus, MediaPlaybackState, TraitKind,
    TraitValue, ValueQuality,
};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use thiserror::Error;
use tokio::sync::mpsc;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;
use tracing::{debug, info, warn};

#[derive(Debug, Error)]
pub enum BridgeError {
    #[error("websocket error: {0}")]
    Ws(#[from] Box<tokio_tungstenite::tungstenite::Error>),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("authentication failed: {0}")]
    Auth(String),
    #[error("connection closed unexpectedly")]
    Closed,
}

#[derive(Debug, Clone)]
pub enum BridgeMessage {
    DriverHealth(DriverHealth),
    Discovery(DiscoveredDevice),
    Observation {
        driver: String,
        external_device: String,
        values: Vec<TraitValue>,
        quality: ValueQuality,
    },
    ButtonEvent {
        driver: String,
        external_device: String,
        button_id: String,
        press: ButtonPress,
    },
}

#[derive(Debug, Clone)]
pub struct HaBridgeOptions {
    pub url: String,
    pub token: String,
    pub read_only: bool,
}

pub fn spawn_ha_bridge(
    opts: HaBridgeOptions,
    tx: mpsc::Sender<BridgeMessage>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut backoff = Duration::from_secs(2);
        loop {
            match run_session(&opts, &tx).await {
                Ok(()) => {
                    backoff = Duration::from_secs(2);
                }
                Err(err) => {
                    warn!(error = %err, "home_assistant bridge disconnected");
                    let _ = tx
                        .send(BridgeMessage::DriverHealth(DriverHealth {
                            driver: "home_assistant".to_string(),
                            status: DriverStatus::Unreachable,
                            message: Some(err.to_string()),
                            last_seen: Utc::now(),
                        }))
                        .await;
                }
            }
            tokio::time::sleep(backoff).await;
            backoff = (backoff * 2).min(Duration::from_secs(30));
        }
    })
}

fn to_ws_url(base: &str) -> String {
    let trimmed = base.trim_end_matches('/');
    if let Some(rest) = trimmed.strip_prefix("https://") {
        format!("wss://{rest}/api/websocket")
    } else if let Some(rest) = trimmed.strip_prefix("http://") {
        format!("ws://{rest}/api/websocket")
    } else if trimmed.starts_with("ws://") || trimmed.starts_with("wss://") {
        format!("{trimmed}/api/websocket")
    } else {
        format!("ws://{trimmed}/api/websocket")
    }
}

async fn run_session(
    opts: &HaBridgeOptions,
    tx: &mpsc::Sender<BridgeMessage>,
) -> Result<(), BridgeError> {
    let ws_url = to_ws_url(&opts.url);
    info!(url = %ws_url, read_only = opts.read_only, "connecting to Home Assistant");
    let (mut ws, _) = connect_async(&ws_url).await.map_err(Box::new)?;

    // 1. Expect auth_required
    let _hello = next_json(&mut ws).await?;
    ws.send(Message::Text(
        json!({ "type": "auth", "access_token": opts.token })
            .to_string()
            .into(),
    ))
    .await
    .map_err(Box::new)?;

    let auth_resp = next_json(&mut ws).await?;
    if auth_resp.get("type").and_then(Value::as_str) != Some("auth_ok") {
        return Err(BridgeError::Auth(auth_resp.to_string()));
    }

    let _ = tx
        .send(BridgeMessage::DriverHealth(DriverHealth {
            driver: "home_assistant".to_string(),
            status: DriverStatus::Healthy,
            message: Some(if opts.read_only {
                "connected (read-only shadow mode)".to_string()
            } else {
                "connected".to_string()
            }),
            last_seen: Utc::now(),
        }))
        .await;

    // 2. Fetch initial states, config entries, and subscribe to events.
    send_json(&mut ws, json!({ "id": 1, "type": "get_states" })).await?;
    send_json(&mut ws, json!({ "id": 2, "type": "config_entries/get" })).await?;
    send_json(
        &mut ws,
        json!({ "id": 3, "type": "subscribe_events", "event_type": "state_changed" }),
    )
    .await?;
    send_json(
        &mut ws,
        json!({ "id": 4, "type": "subscribe_events", "event_type": "zha_event" }),
    )
    .await?;

    while let Some(frame) = ws.next().await {
        let msg = frame.map_err(Box::new)?;
        let text = match msg {
            Message::Text(t) => t,
            Message::Ping(p) => {
                let _ = ws.send(Message::Pong(p)).await;
                continue;
            }
            Message::Close(_) => return Err(BridgeError::Closed),
            _ => continue,
        };
        let val: Value = serde_json::from_str(&text)?;
        match val.get("type").and_then(Value::as_str) {
            Some("result") => {
                let id = val.get("id").and_then(Value::as_u64);
                if id == Some(1)
                    && let Some(states) = val.get("result").and_then(Value::as_array)
                {
                    info!(count = states.len(), "ingested initial HA states");
                    for st in states {
                        handle_ha_state(st, tx).await;
                    }
                } else if id == Some(2)
                    && let Some(entries) = val.get("result").and_then(Value::as_array)
                {
                    handle_config_entries(entries, tx).await;
                }
            }
            Some("event") => {
                if let Some(ev) = val.get("event") {
                    let ev_type = ev.get("event_type").and_then(Value::as_str);
                    if ev_type == Some("state_changed")
                        && let Some(new_state) = ev.get("data").and_then(|d| d.get("new_state"))
                    {
                        handle_ha_state(new_state, tx).await;
                    } else if ev_type == Some("zha_event")
                        && let Some(data) = ev.get("data")
                    {
                        handle_zha_event(data, tx).await;
                    }
                }
            }
            _ => {
                debug!(msg = %val, "ignoring HA ws frame");
            }
        }
    }

    Err(BridgeError::Closed)
}

async fn send_json<S>(ws: &mut S, val: Value) -> Result<(), BridgeError>
where
    S: SinkExt<Message, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    ws.send(Message::Text(val.to_string().into()))
        .await
        .map_err(Box::new)?;
    Ok(())
}

async fn next_json<S>(ws: &mut S) -> Result<Value, BridgeError>
where
    S: StreamExt<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
    while let Some(frame) = ws.next().await {
        let msg = frame.map_err(Box::new)?;
        if let Message::Text(t) = msg {
            return Ok(serde_json::from_str(&t)?);
        }
    }
    Err(BridgeError::Closed)
}

async fn handle_config_entries(entries: &[Value], tx: &mpsc::Sender<BridgeMessage>) {
    let now = Utc::now();
    for entry in entries {
        let domain = entry
            .get("domain")
            .and_then(Value::as_str)
            .unwrap_or("unknown");
        let state = entry.get("state").and_then(Value::as_str).unwrap_or("");
        let title = entry.get("title").and_then(Value::as_str).unwrap_or("");
        let status = match state {
            "loaded" => continue,
            "setup_error" | "setup_retry" | "failed_unload" => DriverStatus::AuthExpired,
            _ => continue,
        };
        let _ = tx
            .send(BridgeMessage::DriverHealth(DriverHealth {
                driver: format!("ha:{domain}"),
                status,
                message: Some(format!(
                    "Home Assistant integration '{domain}' ({title}) in state '{state}'"
                )),
                last_seen: now,
            }))
            .await;
    }
}

async fn handle_zha_event(data: &Value, tx: &mpsc::Sender<BridgeMessage>) {
    let device_ieee = data
        .get("device_ieee")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let command = data.get("command").and_then(Value::as_str).unwrap_or("");
    let press = match command {
        "toggle" | "on" | "off" | "short_press" | "single" | "press" => ButtonPress::Short,
        "double" | "double_press" => ButtonPress::Double,
        "hold" | "long_press" | "move_with_on_off" => ButtonPress::Long,
        "release" | "stop" => ButtonPress::Release,
        _ => return,
    };
    let _ = tx
        .send(BridgeMessage::ButtonEvent {
            driver: "home_assistant".to_string(),
            external_device: device_ieee.to_string(),
            button_id: command.to_string(),
            press,
        })
        .await;
}

async fn handle_ha_state(st: &Value, tx: &mpsc::Sender<BridgeMessage>) {
    let Some(entity_id) = st.get("entity_id").and_then(Value::as_str) else {
        return;
    };
    let state_str = st.get("state").and_then(Value::as_str).unwrap_or("");
    let attrs = st.get("attributes").and_then(Value::as_object);
    let friendly = attrs
        .and_then(|a| a.get("friendly_name"))
        .and_then(Value::as_str)
        .unwrap_or(entity_id);

    let quality = match state_str {
        "unavailable" => ValueQuality::Unavailable,
        "unknown" | "" => ValueQuality::Stale,
        _ => ValueQuality::Ok,
    };

    let domain = entity_id.split('.').next().unwrap_or("");
    let values = map_ha_traits(domain, state_str, attrs);
    let now = Utc::now();

    if !values.is_empty() {
        let suggested: Vec<TraitKind> = values.iter().map(TraitValue::kind).collect();
        let _ = tx
            .send(BridgeMessage::Discovery(DiscoveredDevice {
                driver: "home_assistant".to_string(),
                external_id: entity_id.to_string(),
                name: friendly.to_string(),
                manufacturer: None,
                model: Some(domain.to_string()),
                suggested_traits: suggested,
                first_seen: now,
                last_seen: now,
            }))
            .await;

        let _ = tx
            .send(BridgeMessage::Observation {
                driver: "home_assistant".to_string(),
                external_device: entity_id.to_string(),
                values,
                quality,
            })
            .await;
    } else if quality != ValueQuality::Ok {
        let _ = tx
            .send(BridgeMessage::Observation {
                driver: "home_assistant".to_string(),
                external_device: entity_id.to_string(),
                values: Vec::new(),
                quality,
            })
            .await;
    }
}

pub fn map_ha_traits(
    domain: &str,
    state_str: &str,
    attrs: Option<&serde_json::Map<String, Value>>,
) -> Vec<TraitValue> {
    let mut out = Vec::new();
    match domain {
        "light" => {
            out.push(TraitValue::Switchable {
                on: state_str == "on",
            });
            if let Some(b) = attrs
                .and_then(|a| a.get("brightness"))
                .and_then(Value::as_f64)
            {
                out.push(TraitValue::Dimmable {
                    brightness_pct: ((b / 255.0) * 100.0).clamp(0.0, 100.0) as f32,
                });
            }
            if let Some(k) = attrs
                .and_then(|a| a.get("color_temp_kelvin"))
                .and_then(Value::as_u64)
            {
                out.push(TraitValue::ColorTemp { kelvin: k as u16 });
            }
        }
        "switch" => {
            out.push(TraitValue::Switchable {
                on: state_str == "on",
            });
        }
        "binary_sensor" => {
            let dc = attrs
                .and_then(|a| a.get("device_class"))
                .and_then(Value::as_str);
            if matches!(dc, Some("door" | "window" | "opening" | "garage_door")) {
                out.push(TraitValue::ContactSensor {
                    open: state_str == "on",
                });
            } else {
                out.push(TraitValue::BinarySensor {
                    active: state_str == "on",
                });
            }
        }
        "sensor" | "input_number" => {
            if let Ok(v) = state_str.parse::<f64>()
                && v.is_finite()
            {
                let unit = attrs
                    .and_then(|a| a.get("unit_of_measurement"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let dc = attrs
                    .and_then(|a| a.get("device_class"))
                    .and_then(Value::as_str);
                if dc == Some("carbon_dioxide") {
                    out.push(TraitValue::AirQuality {
                        temp_c: None,
                        humidity_pct: None,
                        co2_ppm: Some(v as f32),
                        voc_ppb: None,
                        pm25_ugm3: None,
                    });
                } else if matches!(dc, Some("power" | "energy")) {
                    out.push(TraitValue::EnergyMeter {
                        power_w: (dc == Some("power")).then_some(v),
                        energy_kwh: (dc == Some("energy")).then_some(v),
                    });
                } else {
                    out.push(TraitValue::Sensor { value: v, unit });
                }
            }
        }
        "media_player" => {
            let mp_state = match state_str {
                "playing" => MediaPlaybackState::Playing,
                "paused" => MediaPlaybackState::Paused,
                "idle" => MediaPlaybackState::Idle,
                "off" | "standby" => MediaPlaybackState::Off,
                "buffering" => MediaPlaybackState::Buffering,
                _ => MediaPlaybackState::Unknown,
            };
            let volume = attrs
                .and_then(|a| a.get("volume_level"))
                .and_then(Value::as_f64)
                .map(|v| v as f32);
            let title = attrs
                .and_then(|a| a.get("media_title"))
                .and_then(Value::as_str)
                .map(ToString::to_string);
            let content_id = attrs
                .and_then(|a| a.get("media_content_id"))
                .and_then(Value::as_str)
                .map(ToString::to_string);
            let repeat = attrs
                .and_then(|a| a.get("repeat"))
                .and_then(Value::as_str)
                .map(ToString::to_string);
            let group_members = attrs
                .and_then(|a| a.get("group_members"))
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(ToString::to_string)
                        .collect()
                })
                .unwrap_or_default();
            out.push(TraitValue::MediaPlayer {
                state: mp_state,
                volume,
                title,
                content_id,
                repeat,
                group_members,
            });
        }
        "climate" => {
            let current = attrs
                .and_then(|a| a.get("current_temperature"))
                .and_then(Value::as_f64)
                .map(|v| v as f32);
            let target = attrs
                .and_then(|a| a.get("temperature"))
                .and_then(Value::as_f64)
                .map(|v| v as f32);
            out.push(TraitValue::Climate {
                mode: state_str.to_string(),
                current_temp_c: current,
                target_temp_c: target,
            });
        }
        "button" => {
            out.push(TraitValue::TriggerOnly { action: None });
        }
        _ => {}
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_light_with_brightness_and_kelvin() {
        let attrs: serde_json::Map<String, Value> = serde_json::from_value(json!({
            "brightness": 128,
            "color_temp_kelvin": 2700,
        }))
        .unwrap();
        let traits = map_ha_traits("light", "on", Some(&attrs));
        assert_eq!(traits.len(), 3);
        assert_eq!(traits[0], TraitValue::Switchable { on: true });
        assert_eq!(traits[2], TraitValue::ColorTemp { kelvin: 2700 });
    }
}
