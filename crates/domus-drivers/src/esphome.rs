//! Native local ESPHome HTTP/SSE driver (`GET http://<host>/events`).

use std::time::Duration;

use chrono::Utc;
use domus_core::{
    DiscoveredDevice, DriverHealth, DriverStatus, TraitKind, TraitValue, ValueQuality,
};
use futures_util::StreamExt;
use serde::Deserialize;
use tokio::sync::mpsc;
use tracing::warn;

use crate::DriverEvent;

#[derive(Debug, Clone)]
pub struct EspHomeDeviceTarget {
    pub id: String,
    pub host: String,
    pub poll_interval_secs: u64,
}

#[derive(Debug, Deserialize)]
struct EspHomeStateEvent {
    id: String,
    name: Option<String>,
    state: Option<String>,
    value: Option<serde_json::Value>,
    mode: Option<String>,
    current_temperature: Option<f32>,
    target_temperature: Option<f32>,
}

pub fn spawn_esphome_drivers(
    targets: Vec<EspHomeDeviceTarget>,
    tx: mpsc::Sender<DriverEvent>,
) -> Vec<tokio::task::JoinHandle<()>> {
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .build()
        .unwrap_or_default();

    targets
        .into_iter()
        .map(|target| {
            let client = client.clone();
            let tx = tx.clone();
            tokio::spawn(async move {
                let driver_name = format!("esphome:{}", target.id);
                let url = format!("http://{}/events", target.host.trim_end_matches('/'));
                let retry = Duration::from_secs(target.poll_interval_secs.max(5));

                loop {
                    match client.get(&url).send().await {
                        Ok(resp) if resp.status().is_success() => {
                            let _ = tx
                                .send(DriverEvent::Health(DriverHealth {
                                    driver: driver_name.clone(),
                                    status: DriverStatus::Healthy,
                                    message: Some(target.host.clone()),
                                    last_seen: Utc::now(),
                                }))
                                .await;
                            let mut stream = resp.bytes_stream();
                            let mut buf: Vec<u8> = Vec::new();
                            const MAX_SSE_LINE_BYTES: usize = 65_536;
                            while let Some(chunk) = stream.next().await {
                                let Ok(bytes) = chunk else { break };
                                if buf.len().saturating_add(bytes.len()) > MAX_SSE_LINE_BYTES * 2 {
                                    warn!(host = %target.host, "ESPHome SSE line exceeded buffer limit; reconnecting");
                                    break;
                                }
                                buf.extend_from_slice(&bytes);
                                while let Some(idx) = buf.iter().position(|&b| b == b'\n') {
                                    let raw_line: Vec<u8> = buf.drain(..=idx).collect();
                                    let line_str = String::from_utf8_lossy(&raw_line);
                                    let line = line_str.trim();
                                    if let Some(data) = line.strip_prefix("data:")
                                        && let Some((disc, obs)) =
                                            parse_esphome_event(&target.id, data.trim())
                                    {
                                        let _ = tx.send(DriverEvent::Discovery(disc)).await;
                                        if let Some(o) = obs {
                                            let _ = tx.send(o).await;
                                        }
                                    }
                                }
                            }
                        }
                        Ok(resp) => {
                            let _ = tx
                                .send(DriverEvent::Health(DriverHealth {
                                    driver: driver_name.clone(),
                                    status: DriverStatus::Degraded,
                                    message: Some(format!("HTTP {}", resp.status())),
                                    last_seen: Utc::now(),
                                }))
                                .await;
                        }
                        Err(err) => {
                            warn!(host = %target.host, error = %err, "ESPHome SSE connection failed");
                            let _ = tx
                                .send(DriverEvent::Health(DriverHealth {
                                    driver: driver_name.clone(),
                                    status: DriverStatus::Unreachable,
                                    message: Some(err.to_string()),
                                    last_seen: Utc::now(),
                                }))
                                .await;
                        }
                    }
                    tokio::time::sleep(retry).await;
                }
            })
        })
        .collect()
}

/// Press a local ESPHome button entity (`POST http://<host>/button/<object_id>/press`).
pub async fn esphome_press_button(host: &str, object_id: &str) -> anyhow::Result<()> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()?;
    let url = format!(
        "http://{}/button/{}/press",
        host.trim_end_matches('/'),
        object_id.trim_start_matches('/')
    );
    client.post(&url).send().await?.error_for_status()?;
    Ok(())
}

/// Toggle a local ESPHome switch or light entity (`POST http://<host>/<domain>/<object_id>/turn_on|turn_off`).
pub async fn esphome_set_switch(
    host: &str,
    domain: &str,
    object_id: &str,
    on: bool,
) -> anyhow::Result<()> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()?;
    let action = if on { "turn_on" } else { "turn_off" };
    let url = format!(
        "http://{}/{}/{}/{}",
        host.trim_end_matches('/'),
        domain,
        object_id.trim_start_matches('/'),
        action
    );
    client.post(&url).send().await?.error_for_status()?;
    Ok(())
}

/// Control a local ESPHome climate entity (`POST http://<host>/climate/<object_id>/set?mode=...&target_temperature=...`).
pub async fn esphome_set_climate(
    host: &str,
    object_id: &str,
    mode: &str,
    target_temp_c: Option<f32>,
) -> anyhow::Result<()> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()?;
    let url = build_climate_set_url(host, object_id, mode, target_temp_c)?;
    client.post(&url).send().await?.error_for_status()?;
    Ok(())
}

fn build_climate_set_url(
    host: &str,
    object_id: &str,
    mode: &str,
    target_temp_c: Option<f32>,
) -> anyhow::Result<String> {
    let mut parts = Vec::with_capacity(2);
    let normalized = mode.trim().to_ascii_lowercase();
    if !normalized.is_empty() {
        if !normalized
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            anyhow::bail!("invalid ESPHome climate mode '{mode}'");
        }
        parts.push(format!("mode={normalized}"));
    }
    if let Some(temp) = target_temp_c.filter(|t| t.is_finite()) {
        parts.push(format!("target_temperature={temp:.1}"));
    }
    let base = format!(
        "http://{}/climate/{}/set",
        host.trim_end_matches('/'),
        object_id.trim_start_matches('/')
    );
    if parts.is_empty() {
        Ok(base)
    } else {
        Ok(format!("{base}?{}", parts.join("&")))
    }
}

pub fn parse_esphome_event(
    node_id: &str,
    data: &str,
) -> Option<(DiscoveredDevice, Option<DriverEvent>)> {
    let ev: EspHomeStateEvent = serde_json::from_str(data).ok()?;
    let now = Utc::now();
    let external_id = format!("{node_id}:{}", ev.id);
    let name = ev.name.unwrap_or_else(|| ev.id.clone());

    let (traits, obs_val) = if ev.id.starts_with("switch-") || ev.id.starts_with("light-") {
        let on = ev
            .value
            .as_ref()
            .and_then(|v| v.as_bool())
            .or_else(|| ev.state.as_deref().map(|s| s.eq_ignore_ascii_case("ON")));
        (
            vec![TraitKind::Switchable],
            on.map(|on| TraitValue::Switchable { on }),
        )
    } else if ev.id.starts_with("binary_sensor-") {
        let open = ev
            .value
            .as_ref()
            .and_then(|v| v.as_bool())
            .or_else(|| ev.state.as_deref().map(|s| s.eq_ignore_ascii_case("ON")));
        (
            vec![TraitKind::ContactSensor],
            open.map(|open| TraitValue::ContactSensor { open }),
        )
    } else if ev.id.starts_with("climate-") {
        let mode = ev
            .mode
            .as_deref()
            .or(ev.state.as_deref())
            .unwrap_or("off")
            .trim()
            .to_ascii_lowercase();
        (
            vec![TraitKind::Climate],
            Some(TraitValue::Climate {
                mode,
                current_temp_c: ev.current_temperature.filter(|t| t.is_finite()),
                target_temp_c: ev.target_temperature.filter(|t| t.is_finite()),
            }),
        )
    } else if ev.id.starts_with("button-") {
        (vec![TraitKind::TriggerOnly], None)
    } else {
        return None;
    };

    let disc = DiscoveredDevice {
        driver: "esphome".to_string(),
        external_id: external_id.clone(),
        name,
        manufacturer: Some("ESPHome".to_string()),
        model: Some(node_id.to_string()),
        suggested_traits: traits,
        first_seen: now,
        last_seen: now,
    };
    let obs = obs_val.map(|v| DriverEvent::Observation {
        driver: "esphome".to_string(),
        external_device: external_id,
        values: vec![v],
        quality: ValueQuality::Ok,
    });
    Some((disc, obs))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_esphome_climate_sse_event() {
        let raw = r#"{"id":"climate-whynter_arc_14s","name":"Whynter Arc-14S","state":"COOL","mode":"COOL","current_temperature":23.5,"target_temperature":21.0}"#;
        let (disc, obs) = parse_esphome_event("ir1", raw).expect("parsed");
        assert_eq!(disc.external_id, "ir1:climate-whynter_arc_14s");
        assert_eq!(disc.suggested_traits, vec![TraitKind::Climate]);
        let Some(DriverEvent::Observation { values, .. }) = obs else {
            panic!("expected climate observation");
        };
        assert_eq!(
            values,
            vec![TraitValue::Climate {
                mode: "cool".to_string(),
                current_temp_c: Some(23.5),
                target_temp_c: Some(21.0),
            }]
        );
    }

    #[test]
    fn builds_climate_set_url() {
        assert_eq!(
            build_climate_set_url("192.0.2.5", "whynter_arc_14s", "COOL", Some(22.5)).unwrap(),
            "http://192.0.2.5/climate/whynter_arc_14s/set?mode=cool&target_temperature=22.5"
        );
        assert_eq!(
            build_climate_set_url("192.0.2.5", "whynter_arc_14s", "off", None).unwrap(),
            "http://192.0.2.5/climate/whynter_arc_14s/set?mode=off"
        );
        assert!(build_climate_set_url("192.0.2.5", "ac", "cool&bad=1", None).is_err());
    }
}
