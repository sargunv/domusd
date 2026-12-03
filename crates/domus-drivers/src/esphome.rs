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
