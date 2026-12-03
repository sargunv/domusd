//! Native local Sonos UPnP/SOAP LAN driver (port 1400, zero cloud).

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use domus_core::{
    DiscoveredDevice, DriverHealth, DriverStatus, MediaPlaybackState, TraitKind, TraitValue,
    ValueQuality,
};
use tokio::sync::{Notify, mpsc};
use tracing::warn;

use crate::DriverEvent;

#[derive(Debug, Clone)]
pub struct SonosDeviceTarget {
    pub id: String,
    pub host: String,
    pub poll_interval_secs: u64,
}

pub fn spawn_sonos_drivers(
    targets: Vec<SonosDeviceTarget>,
    tx: mpsc::Sender<DriverEvent>,
) -> (
    Vec<tokio::task::JoinHandle<()>>,
    HashMap<String, Arc<Notify>>,
) {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap_or_default();

    let mut handles = Vec::with_capacity(targets.len());
    let mut notifies = HashMap::with_capacity(targets.len());

    for target in targets {
        let client = client.clone();
        let tx = tx.clone();
        let notify = Arc::new(Notify::new());
        notifies.insert(target.id.clone(), notify.clone());
        handles.push(tokio::spawn(async move {
            let driver_name = format!("sonos:{}", target.id);
            let interval = Duration::from_secs(target.poll_interval_secs.max(5));
            let mut ticker = tokio::time::interval(interval);

            loop {
                tokio::select! {
                    _ = ticker.tick() => {}
                    _ = notify.notified() => {}
                }
                match poll_sonos_speaker(&client, &target.host).await {
                    Ok(state) => {
                        let now = Utc::now();
                        let _ = tx
                            .send(DriverEvent::Discovery(DiscoveredDevice {
                                driver: "sonos".to_string(),
                                external_id: target.id.clone(),
                                name: state
                                    .room_name
                                    .clone()
                                    .unwrap_or_else(|| format!("Sonos {}", target.id)),
                                manufacturer: Some("Sonos".to_string()),
                                model: state.model_name.clone(),
                                suggested_traits: vec![TraitKind::MediaPlayer],
                                first_seen: now,
                                last_seen: now,
                            }))
                            .await;
                        let _ = tx
                            .send(DriverEvent::Observation {
                                driver: "sonos".to_string(),
                                external_device: target.id.clone(),
                                values: vec![TraitValue::MediaPlayer {
                                    state: state.playback,
                                    volume: state.volume,
                                    title: state.title,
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
                                message: Some(target.host.clone()),
                                last_seen: now,
                            }))
                            .await;
                    }
                    Err(err) => {
                        warn!(host = %target.host, error = %err, "Sonos poll failed");
                        let _ = tx
                            .send(DriverEvent::Health(DriverHealth {
                                driver: driver_name.clone(),
                                status: DriverStatus::Degraded,
                                message: Some(err.to_string()),
                                last_seen: Utc::now(),
                            }))
                            .await;
                    }
                }
            }
        }));
    }

    (handles, notifies)
}

struct SonosPollState {
    room_name: Option<String>,
    model_name: Option<String>,
    playback: MediaPlaybackState,
    volume: Option<f32>,
    title: Option<String>,
}

async fn poll_sonos_speaker(
    client: &reqwest::Client,
    host: &str,
) -> anyhow::Result<SonosPollState> {
    let base = format!("http://{}:1400", host.trim_end_matches('/'));

    let desc_xml = client
        .get(format!("{base}/xml/device_description.xml"))
        .send()
        .await?
        .error_for_status()?
        .text()
        .await?;
    let room_name = extract_xml_tag(&desc_xml, "roomName");
    let model_name = extract_xml_tag(&desc_xml, "modelName");

    let transport_xml = soap_call(
        client,
        &format!("{base}/MediaRenderer/AVTransport/Control"),
        "urn:schemas-upnp-org:service:AVTransport:1#GetTransportInfo",
        r#"<u:GetTransportInfo xmlns:u="urn:schemas-upnp-org:service:AVTransport:1"><InstanceID>0</InstanceID></u:GetTransportInfo>"#,
    )
    .await?;
    let playback = match extract_xml_tag(&transport_xml, "CurrentTransportState")
        .as_deref()
        .unwrap_or("")
    {
        "PLAYING" => MediaPlaybackState::Playing,
        "PAUSED_PLAYBACK" => MediaPlaybackState::Paused,
        "TRANSITIONING" => MediaPlaybackState::Buffering,
        "STOPPED" => MediaPlaybackState::Idle,
        _ => MediaPlaybackState::Unknown,
    };

    let vol_xml = soap_call(
        client,
        &format!("{base}/MediaRenderer/RenderingControl/Control"),
        "urn:schemas-upnp-org:service:RenderingControl:1#GetVolume",
        r#"<u:GetVolume xmlns:u="urn:schemas-upnp-org:service:RenderingControl:1"><InstanceID>0</InstanceID><Channel>Master</Channel></u:GetVolume>"#,
    )
    .await
    .ok();
    let volume = vol_xml
        .as_deref()
        .and_then(|xml| extract_xml_tag(xml, "CurrentVolume"))
        .and_then(|v| v.parse::<f32>().ok())
        .filter(|v| v.is_finite())
        .map(|v| (v / 100.0).clamp(0.0, 1.0));

    let pos_xml = soap_call(
        client,
        &format!("{base}/MediaRenderer/AVTransport/Control"),
        "urn:schemas-upnp-org:service:AVTransport:1#GetPositionInfo",
        r#"<u:GetPositionInfo xmlns:u="urn:schemas-upnp-org:service:AVTransport:1"><InstanceID>0</InstanceID></u:GetPositionInfo>"#,
    )
    .await
    .ok();
    let title = pos_xml
        .as_deref()
        .and_then(|xml| extract_xml_tag(xml, "TrackMetaData"))
        .and_then(|meta| extract_xml_tag(&unescape_xml(&meta), "dc:title"));

    Ok(SonosPollState {
        room_name,
        model_name,
        playback,
        volume,
        title,
    })
}

/// Dispatch Play, Pause, Stop, and/or SetVolume via local Sonos UPnP SOAP.
pub async fn sonos_apply_media_player(
    host: &str,
    state: MediaPlaybackState,
    volume: Option<f32>,
) -> anyhow::Result<()> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let base = format!("http://{}:1400", host.trim_end_matches('/'));

    if let Some(vol) = volume.filter(|v| v.is_finite()) {
        let vol_0_100 = (vol.clamp(0.0, 1.0) * 100.0).round() as u8;
        let body = format!(
            r#"<u:SetVolume xmlns:u="urn:schemas-upnp-org:service:RenderingControl:1"><InstanceID>0</InstanceID><Channel>Master</Channel><DesiredVolume>{vol_0_100}</DesiredVolume></u:SetVolume>"#
        );
        soap_call(
            &client,
            &format!("{base}/MediaRenderer/RenderingControl/Control"),
            "urn:schemas-upnp-org:service:RenderingControl:1#SetVolume",
            &body,
        )
        .await?;
    }

    match state {
        MediaPlaybackState::Playing => {
            soap_call(
                &client,
                &format!("{base}/MediaRenderer/AVTransport/Control"),
                "urn:schemas-upnp-org:service:AVTransport:1#Play",
                r#"<u:Play xmlns:u="urn:schemas-upnp-org:service:AVTransport:1"><InstanceID>0</InstanceID><Speed>1</Speed></u:Play>"#,
            )
            .await?;
        }
        MediaPlaybackState::Paused => {
            soap_call(
                &client,
                &format!("{base}/MediaRenderer/AVTransport/Control"),
                "urn:schemas-upnp-org:service:AVTransport:1#Pause",
                r#"<u:Pause xmlns:u="urn:schemas-upnp-org:service:AVTransport:1"><InstanceID>0</InstanceID></u:Pause>"#,
            )
            .await?;
        }
        MediaPlaybackState::Idle | MediaPlaybackState::Off => {
            soap_call(
                &client,
                &format!("{base}/MediaRenderer/AVTransport/Control"),
                "urn:schemas-upnp-org:service:AVTransport:1#Stop",
                r#"<u:Stop xmlns:u="urn:schemas-upnp-org:service:AVTransport:1"><InstanceID>0</InstanceID></u:Stop>"#,
            )
            .await?;
        }
        _ => {}
    }

    Ok(())
}

async fn soap_call(
    client: &reqwest::Client,
    url: &str,
    soap_action: &str,
    inner_body: &str,
) -> anyhow::Result<String> {
    let envelope = format!(
        r#"<?xml version="1.0" encoding="utf-8"?><s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/" s:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/"><s:Body>{inner_body}</s:Body></s:Envelope>"#
    );
    let text = client
        .post(url)
        .header("Content-Type", "text/xml; charset=\"utf-8\"")
        .header("SOAPACTION", format!("\"{soap_action}\""))
        .body(envelope)
        .send()
        .await?
        .error_for_status()?
        .text()
        .await?;
    Ok(text)
}

fn extract_xml_tag(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)? + start;
    let val = xml[start..end].trim();
    if val.is_empty() {
        None
    } else {
        Some(val.to_string())
    }
}

fn unescape_xml(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_sonos_xml_tags() {
        let xml = "<root><device><roomName>Living Room</roomName><modelName>Sonos Arc</modelName></device></root>";
        assert_eq!(
            extract_xml_tag(xml, "roomName").as_deref(),
            Some("Living Room")
        );
        assert_eq!(
            extract_xml_tag(xml, "modelName").as_deref(),
            Some("Sonos Arc")
        );
    }
}
