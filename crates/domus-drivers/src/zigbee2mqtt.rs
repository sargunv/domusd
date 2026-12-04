//! Native Zigbee2MQTT local MQTT driver (`rumqttc`).

use std::time::Duration;

use chrono::Utc;
use domus_core::{
    ButtonPress, DiscoveredDevice, DriverHealth, DriverStatus, TraitKind, TraitValue, ValueQuality,
};
use rumqttc::{AsyncClient, Event, Incoming, MqttOptions, QoS};
use serde_json::Value;
use tokio::sync::mpsc;
use tracing::{info, warn};

use crate::DriverEvent;

#[derive(Debug, Clone)]
pub struct Zigbee2MqttOptions {
    pub broker_host: String,
    pub broker_port: u16,
    pub base_topic: String,
    pub username: Option<String>,
    pub password: Option<String>,
}

#[derive(Clone)]
pub struct Z2mCommandHandle {
    client: AsyncClient,
    base_topic: String,
}

impl Z2mCommandHandle {
    pub async fn apply_trait(
        &self,
        external_device: &str,
        desired: &TraitValue,
    ) -> anyhow::Result<()> {
        let payload = match desired {
            TraitValue::Switchable { on } => {
                serde_json::json!({ "state": if *on { "ON" } else { "OFF" } })
            }
            TraitValue::Dimmable { brightness_pct } => {
                let b = ((brightness_pct.clamp(0.0, 100.0) / 100.0) * 254.0).round() as u8;
                serde_json::json!({ "state": if b > 0 { "ON" } else { "OFF" }, "brightness": b })
            }
            TraitValue::ColorTemp { kelvin } => {
                let mired = (1_000_000u32 / u32::from((*kelvin).clamp(1500, 9000))) as u16;
                serde_json::json!({ "color_temp": mired })
            }
            _ => anyhow::bail!("zigbee2mqtt does not support actuating {desired:?}"),
        };
        let topic = format!("{}/{}/set", self.base_topic, external_device);
        self.client
            .publish(topic, QoS::AtLeastOnce, false, payload.to_string())
            .await?;
        Ok(())
    }
}

pub fn spawn_zigbee2mqtt_driver(
    opts: Zigbee2MqttOptions,
    tx: mpsc::Sender<DriverEvent>,
) -> (tokio::task::JoinHandle<()>, Z2mCommandHandle) {
    let mut mqtt = MqttOptions::new("domusd-z2m", &opts.broker_host, opts.broker_port);
    mqtt.set_keep_alive(Duration::from_secs(30));
    // Zigbee2MQTT's retained `bridge/devices` payload routinely exceeds rumqttc's
    // 10 KiB default once even a handful of devices are paired.
    mqtt.set_max_packet_size(4 * 1024 * 1024, 256 * 1024);
    if let Some(user) = &opts.username {
        mqtt.set_credentials(user, opts.password.as_deref().unwrap_or(""));
    }

    let (client, mut eventloop) = AsyncClient::new(mqtt, 128);
    let base = opts.base_topic.trim_end_matches('/').to_string();
    let cmd_handle = Z2mCommandHandle {
        client: client.clone(),
        base_topic: base.clone(),
    };

    let handle = tokio::spawn(async move {
        let devices_topic = format!("{base}/bridge/devices");
        let state_filter = format!("{base}/+");
        let avail_filter = format!("{base}/+/availability");
        let action_filter = format!("{base}/+/action");

        loop {
            match eventloop.poll().await {
                Ok(Event::Incoming(Incoming::ConnAck(_))) => {
                    info!(host = %opts.broker_host, port = opts.broker_port, "connected to Zigbee2MQTT broker");
                    let sub_ok = client
                        .subscribe(&devices_topic, QoS::AtLeastOnce)
                        .await
                        .is_ok()
                        && client
                            .subscribe(&state_filter, QoS::AtMostOnce)
                            .await
                            .is_ok()
                        && client
                            .subscribe(&avail_filter, QoS::AtLeastOnce)
                            .await
                            .is_ok()
                        && client
                            .subscribe(&action_filter, QoS::AtMostOnce)
                            .await
                            .is_ok();
                    let _ = tx
                        .send(DriverEvent::Health(DriverHealth {
                            driver: "zigbee2mqtt".to_string(),
                            status: if sub_ok {
                                DriverStatus::Healthy
                            } else {
                                DriverStatus::Degraded
                            },
                            message: Some(format!("{}:{}", opts.broker_host, opts.broker_port)),
                            last_seen: Utc::now(),
                        }))
                        .await;
                }
                Ok(Event::Incoming(Incoming::Publish(p))) => {
                    if p.topic == devices_topic {
                        for dev in parse_z2m_devices_payload(&p.payload) {
                            let _ = tx.send(DriverEvent::Discovery(dev)).await;
                        }
                    } else if let Some(rest) = p.topic.strip_prefix(&format!("{base}/")) {
                        if let Some(dev_name) = rest.strip_suffix("/availability") {
                            let avail = std::str::from_utf8(&p.payload).unwrap_or("").trim();
                            let quality = if avail.eq_ignore_ascii_case("offline")
                                || avail.contains("\"offline\"")
                            {
                                ValueQuality::Unavailable
                            } else {
                                ValueQuality::Ok
                            };
                            let _ = tx
                                .send(DriverEvent::Observation {
                                    driver: "zigbee2mqtt".to_string(),
                                    external_device: dev_name.to_string(),
                                    values: Vec::new(),
                                    quality,
                                })
                                .await;
                        } else if let Some(dev_name) = rest.strip_suffix("/action") {
                            let action = std::str::from_utf8(&p.payload).unwrap_or("").trim();
                            if !action.is_empty() && !dev_name.starts_with("bridge") {
                                let _ = tx
                                    .send(DriverEvent::Observation {
                                        driver: "zigbee2mqtt".to_string(),
                                        external_device: dev_name.to_string(),
                                        values: vec![parse_z2m_button_action(action)],
                                        quality: ValueQuality::Ok,
                                    })
                                    .await;
                            }
                        } else if !rest.starts_with("bridge")
                            && !rest.contains('/')
                            && let Some(values) = parse_z2m_state_payload(&p.payload)
                            && !values.is_empty()
                        {
                            let _ = tx
                                .send(DriverEvent::Observation {
                                    driver: "zigbee2mqtt".to_string(),
                                    external_device: rest.to_string(),
                                    values,
                                    quality: ValueQuality::Ok,
                                })
                                .await;
                        }
                    }
                }
                Ok(_) => {}
                Err(err) => {
                    warn!(error = %err, "Zigbee2MQTT connection error; retrying");
                    let _ = tx
                        .send(DriverEvent::Health(DriverHealth {
                            driver: "zigbee2mqtt".to_string(),
                            status: DriverStatus::Degraded,
                            message: Some(err.to_string()),
                            last_seen: Utc::now(),
                        }))
                        .await;
                    tokio::time::sleep(Duration::from_secs(5)).await;
                }
            }
        }
    });
    (handle, cmd_handle)
}

pub fn parse_z2m_devices_payload(bytes: &[u8]) -> Vec<DiscoveredDevice> {
    let Ok(Value::Array(items)) = serde_json::from_slice::<Value>(bytes) else {
        return Vec::new();
    };
    let now = Utc::now();
    let mut out = Vec::new();
    for item in items {
        let Some(friendly) = item.get("friendly_name").and_then(Value::as_str) else {
            continue;
        };
        if item.get("type").and_then(Value::as_str) == Some("Coordinator") {
            continue;
        }
        let def = item.get("definition");
        let manufacturer = def
            .and_then(|d| d.get("vendor"))
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let model = def
            .and_then(|d| d.get("model"))
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let mut traits = Vec::new();
        if let Some(exposes) = def.and_then(|d| d.get("exposes")).and_then(Value::as_array) {
            for ex in exposes {
                let kind = ex.get("type").and_then(Value::as_str).unwrap_or("");
                let name = ex.get("name").and_then(Value::as_str).unwrap_or("");
                match (kind, name) {
                    ("light", _) => {
                        traits.push(TraitKind::Switchable);
                        traits.push(TraitKind::Dimmable);
                    }
                    ("switch", _) => traits.push(TraitKind::Switchable),
                    (_, "contact") => traits.push(TraitKind::ContactSensor),
                    (_, "action") => traits.push(TraitKind::Button),
                    (_, "power" | "energy") => traits.push(TraitKind::EnergyMeter),
                    (_, "temperature" | "humidity" | "co2") => traits.push(TraitKind::AirQuality),
                    _ => {}
                }
            }
        }
        traits.sort();
        traits.dedup();
        out.push(DiscoveredDevice {
            driver: "zigbee2mqtt".to_string(),
            external_id: friendly.to_string(),
            name: friendly.to_string(),
            manufacturer,
            model,
            suggested_traits: traits,
            first_seen: now,
            last_seen: now,
        });
    }
    out
}

fn parse_z2m_button_action(action: &str) -> TraitValue {
    let lower = action.to_ascii_lowercase();
    let press = if lower.contains("double") {
        ButtonPress::Double
    } else if lower.contains("hold") || lower.contains("long") {
        ButtonPress::Long
    } else if lower.contains("release") {
        ButtonPress::Release
    } else {
        ButtonPress::Short
    };
    TraitValue::Button {
        button_id: action.to_string(),
        press,
    }
}

pub fn parse_z2m_state_payload(bytes: &[u8]) -> Option<Vec<TraitValue>> {
    let Value::Object(map) = serde_json::from_slice::<Value>(bytes).ok()? else {
        return None;
    };
    let mut out = Vec::new();
    if let Some(st) = map.get("state").and_then(Value::as_str) {
        if st.eq_ignore_ascii_case("ON") {
            out.push(TraitValue::Switchable { on: true });
        } else if st.eq_ignore_ascii_case("OFF") {
            out.push(TraitValue::Switchable { on: false });
        }
    }
    if let Some(b) = map.get("brightness").and_then(Value::as_f64)
        && b.is_finite()
    {
        out.push(TraitValue::Dimmable {
            brightness_pct: ((b / 254.0) * 100.0).clamp(0.0, 100.0) as f32,
        });
    }
    if let Some(mired) = map.get("color_temp").and_then(Value::as_f64)
        && mired.is_finite()
        && mired > 0.0
    {
        let kelvin = (1_000_000.0 / mired).round().clamp(1500.0, 9000.0) as u16;
        out.push(TraitValue::ColorTemp { kelvin });
    }
    if let Some(contact) = map.get("contact").and_then(Value::as_bool) {
        // Zigbee2MQTT: contact=true means closed; our ContactSensor uses open=true for open.
        out.push(TraitValue::ContactSensor { open: !contact });
    }
    if let Some(action) = map
        .get("action")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        out.push(parse_z2m_button_action(action));
    }
    let power_w = map
        .get("power")
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite());
    let energy_kwh = map
        .get("energy")
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite());
    if power_w.is_some() || energy_kwh.is_some() {
        out.push(TraitValue::EnergyMeter {
            power_w,
            energy_kwh,
        });
    }
    let temp_c = map
        .get("temperature")
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite())
        .map(|v| v as f32);
    let humidity_pct = map
        .get("humidity")
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite())
        .map(|v| v as f32);
    let co2_ppm = map
        .get("co2")
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite())
        .map(|v| v as f32);
    if temp_c.is_some() || humidity_pct.is_some() || co2_ppm.is_some() {
        out.push(TraitValue::AirQuality {
            temp_c,
            humidity_pct,
            co2_ppm,
            voc_ppb: None,
            pm25_ugm3: None,
        });
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_z2m_contact_and_button_payloads() {
        let contact_json = br#"{"contact": false, "battery": 87}"#;
        let vals = parse_z2m_state_payload(contact_json).unwrap();
        assert_eq!(vals, vec![TraitValue::ContactSensor { open: true }]);

        let btn_json = br#"{"action": "double", "state": "ON", "brightness": 127}"#;
        let vals = parse_z2m_state_payload(btn_json).unwrap();
        assert!(vals.contains(&TraitValue::Switchable { on: true }));
        assert!(vals.contains(&TraitValue::Button {
            button_id: "double".to_string(),
            press: ButtonPress::Double,
        }));
        let plug_json = br#"{"state": "ON", "power": 24.5, "energy": 12.34}"#;
        let vals = parse_z2m_state_payload(plug_json).unwrap();
        assert!(vals.contains(&TraitValue::Switchable { on: true }));
        assert!(vals.contains(&TraitValue::EnergyMeter {
            power_w: Some(24.5),
            energy_kwh: Some(12.34),
        }));

        let devices_json = br#"[{"friendly_name": "grow_plug", "type": "Router", "definition": {"vendor": "Third Reality", "model": "3RSP02028BZ", "exposes": [{"type": "switch"}, {"type": "numeric", "name": "power"}, {"type": "numeric", "name": "energy"}]}}]"#;
        let devs = parse_z2m_devices_payload(devices_json);
        assert_eq!(devs.len(), 1);
        assert!(devs[0].suggested_traits.contains(&TraitKind::Switchable));
        assert!(devs[0].suggested_traits.contains(&TraitKind::EnergyMeter));
    }
}
