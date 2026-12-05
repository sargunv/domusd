//! Native local Sonos UPnP/SOAP LAN driver (port 1400, zero cloud).

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use domus_core::{
    DiscoveredDevice, DriverHealth, DriverStatus, MediaPlaybackState, TraitKind, TraitValue,
    ValueQuality,
};
use tokio::sync::{Notify, RwLock, mpsc};
use tracing::warn;

use crate::DriverEvent;

#[derive(Debug, Clone)]
pub struct SonosDeviceTarget {
    pub id: String,
    pub host: String,
    pub poll_interval_secs: u64,
}

/// Shared runtime lookup from configured Sonos target ID -> discovered `RINCON_*` UUID.
pub type SonosUuidMap = Arc<RwLock<HashMap<String, String>>>;

pub fn spawn_sonos_drivers(
    targets: Vec<SonosDeviceTarget>,
    tx: mpsc::Sender<DriverEvent>,
) -> (
    Vec<tokio::task::JoinHandle<()>>,
    HashMap<String, Arc<Notify>>,
    SonosUuidMap,
) {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap_or_default();

    let mut handles = Vec::with_capacity(targets.len());
    let mut notifies = HashMap::with_capacity(targets.len());
    let uuids: SonosUuidMap = Arc::new(RwLock::new(HashMap::new()));

    for target in targets {
        let client = client.clone();
        let tx = tx.clone();
        let notify = Arc::new(Notify::new());
        let uuids = uuids.clone();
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
                        if let Some(ref uuid) = state.rincon_uuid {
                            uuids.write().await.insert(target.id.clone(), uuid.clone());
                        }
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
                                    content_id: state.content_id,
                                    repeat: state.repeat,
                                    group_members: state.group_members,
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

    (handles, notifies, uuids)
}

struct SonosPollState {
    rincon_uuid: Option<String>,
    room_name: Option<String>,
    model_name: Option<String>,
    playback: MediaPlaybackState,
    volume: Option<f32>,
    title: Option<String>,
    content_id: Option<String>,
    repeat: Option<String>,
    group_members: Vec<String>,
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
    let rincon_uuid = extract_xml_tag(&desc_xml, "UDN")
        .map(|udn| udn.strip_prefix("uuid:").unwrap_or(&udn).to_string());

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
    let content_id = pos_xml
        .as_deref()
        .and_then(|xml| extract_xml_tag(xml, "TrackURI"))
        .map(|uri| unescape_xml(&uri));

    let settings_xml = soap_call(
        client,
        &format!("{base}/MediaRenderer/AVTransport/Control"),
        "urn:schemas-upnp-org:service:AVTransport:1#GetTransportSettings",
        r#"<u:GetTransportSettings xmlns:u="urn:schemas-upnp-org:service:AVTransport:1"><InstanceID>0</InstanceID></u:GetTransportSettings>"#,
    )
    .await
    .ok();
    let repeat = settings_xml
        .as_deref()
        .and_then(|xml| extract_xml_tag(xml, "PlayMode"))
        .map(|mode| map_sonos_play_mode(&mode).to_string());

    let group_members = if let Some(ref uuid) = rincon_uuid {
        soap_call(
            client,
            &format!("{base}/ZoneGroupTopology/Control"),
            "urn:schemas-upnp-org:service:ZoneGroupTopology:1#GetZoneGroupState",
            r#"<u:GetZoneGroupState xmlns:u="urn:schemas-upnp-org:service:ZoneGroupTopology:1"></u:GetZoneGroupState>"#,
        )
        .await
        .ok()
        .map(|xml| parse_zone_group_members(&xml, uuid))
        .unwrap_or_default()
    } else {
        Vec::new()
    };

    Ok(SonosPollState {
        rincon_uuid,
        room_name,
        model_name,
        playback,
        volume,
        title,
        content_id,
        repeat,
        group_members,
    })
}

/// Optional parameters for full Sonos UPnP control.
#[derive(Debug, Clone, Default)]
pub struct SonosMediaCommand<'a> {
    pub state: Option<MediaPlaybackState>,
    pub volume: Option<f32>,
    pub content_id: Option<&'a str>,
    pub repeat: Option<&'a str>,
    pub group_members: &'a [String],
}

/// Resolve a `content_id` against configured `media_presets` or return as-is if already a URI.
pub fn resolve_media_uri<'a>(
    content_id: &'a str,
    presets: &'a BTreeMap<String, String>,
) -> &'a str {
    presets
        .get(content_id)
        .map(String::as_str)
        .unwrap_or(content_id)
}

/// Dispatch Volume, SetAVTransportURI, SetPlayMode, Play/Pause/Stop, and speaker grouping via
/// local Sonos UPnP SOAP.
pub async fn sonos_apply_media_player(
    host: &str,
    cmd: SonosMediaCommand<'_>,
    presets: &BTreeMap<String, String>,
    coordinator_uuid: Option<&str>,
    member_hosts: &[(String, String)],
) -> anyhow::Result<()> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let base = format!("http://{}:1400", host.trim_end_matches('/'));

    // Set volume first so playback never bursts at a previous high volume.
    if let Some(vol) = cmd.volume.filter(|v| v.is_finite()) {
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

    // Load stream / audio URI when specified alongside an active playback intent.
    if let Some(raw_content) = cmd.content_id.map(str::trim).filter(|s| !s.is_empty()) {
        let uri = resolve_media_uri(raw_content, presets);
        let escaped_uri = escape_xml(uri);
        let body = format!(
            r#"<u:SetAVTransportURI xmlns:u="urn:schemas-upnp-org:service:AVTransport:1"><InstanceID>0</InstanceID><CurrentURI>{escaped_uri}</CurrentURI><CurrentURIMetaData></CurrentURIMetaData></u:SetAVTransportURI>"#
        );
        soap_call(
            &client,
            &format!("{base}/MediaRenderer/AVTransport/Control"),
            "urn:schemas-upnp-org:service:AVTransport:1#SetAVTransportURI",
            &body,
        )
        .await?;
    }

    if let Some(rep) = cmd.repeat {
        let mode = to_sonos_play_mode(rep);
        let body = format!(
            r#"<u:SetPlayMode xmlns:u="urn:schemas-upnp-org:service:AVTransport:1"><InstanceID>0</InstanceID><NewPlayMode>{mode}</NewPlayMode></u:SetPlayMode>"#
        );
        soap_call(
            &client,
            &format!("{base}/MediaRenderer/AVTransport/Control"),
            "urn:schemas-upnp-org:service:AVTransport:1#SetPlayMode",
            &body,
        )
        .await?;
    }

    // Join requested member speakers to this coordinator if a RINCON UUID is known.
    if !cmd.group_members.is_empty()
        && let Some(uuid) = coordinator_uuid
    {
        let rincon_uri = escape_xml(&format!("x-rincon:{uuid}"));
        let join_body = format!(
            r#"<u:SetAVTransportURI xmlns:u="urn:schemas-upnp-org:service:AVTransport:1"><InstanceID>0</InstanceID><CurrentURI>{rincon_uri}</CurrentURI><CurrentURIMetaData></CurrentURIMetaData></u:SetAVTransportURI>"#
        );
        for (member_id, member_host) in member_hosts {
            if cmd.group_members.iter().any(|m| m == member_id) && member_host != host {
                let member_base = format!("http://{}:1400", member_host.trim_end_matches('/'));
                soap_call(
                    &client,
                    &format!("{member_base}/MediaRenderer/AVTransport/Control"),
                    "urn:schemas-upnp-org:service:AVTransport:1#SetAVTransportURI",
                    &join_body,
                )
                .await?;
            }
        }
    }

    if let Some(state) = cmd.state {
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
    }

    Ok(())
}

/// Dispatch one-shot Sonos transport/topology actions (`play_pause`, `next`, `previous`,
/// `volume_up`, `volume_down`, `unjoin`, `join:all`).
pub async fn sonos_transport_action(
    host: &str,
    action: &str,
    coordinator_uuid: Option<&str>,
    member_hosts: &[(String, String)],
) -> anyhow::Result<()> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let base = format!("http://{}:1400", host.trim_end_matches('/'));
    let av_url = format!("{base}/MediaRenderer/AVTransport/Control");
    let rc_url = format!("{base}/MediaRenderer/RenderingControl/Control");

    match action.trim().to_ascii_lowercase().as_str() {
        "play_pause" | "toggle" => {
            let info_xml = soap_call(
                &client,
                &av_url,
                "urn:schemas-upnp-org:service:AVTransport:1#GetTransportInfo",
                r#"<u:GetTransportInfo xmlns:u="urn:schemas-upnp-org:service:AVTransport:1"><InstanceID>0</InstanceID></u:GetTransportInfo>"#,
            )
            .await?;
            let state = extract_xml_tag(&info_xml, "CurrentTransportState").unwrap_or_default();
            if state.eq_ignore_ascii_case("PLAYING") {
                soap_call(
                    &client,
                    &av_url,
                    "urn:schemas-upnp-org:service:AVTransport:1#Pause",
                    r#"<u:Pause xmlns:u="urn:schemas-upnp-org:service:AVTransport:1"><InstanceID>0</InstanceID></u:Pause>"#,
                )
                .await?;
            } else {
                soap_call(
                    &client,
                    &av_url,
                    "urn:schemas-upnp-org:service:AVTransport:1#Play",
                    r#"<u:Play xmlns:u="urn:schemas-upnp-org:service:AVTransport:1"><InstanceID>0</InstanceID><Speed>1</Speed></u:Play>"#,
                )
                .await?;
            }
        }
        "next" => {
            soap_call(
                &client,
                &av_url,
                "urn:schemas-upnp-org:service:AVTransport:1#Next",
                r#"<u:Next xmlns:u="urn:schemas-upnp-org:service:AVTransport:1"><InstanceID>0</InstanceID></u:Next>"#,
            )
            .await?;
        }
        "previous" | "prev" => {
            soap_call(
                &client,
                &av_url,
                "urn:schemas-upnp-org:service:AVTransport:1#Previous",
                r#"<u:Previous xmlns:u="urn:schemas-upnp-org:service:AVTransport:1"><InstanceID>0</InstanceID></u:Previous>"#,
            )
            .await?;
        }
        "volume_up" => {
            soap_call(
                &client,
                &rc_url,
                "urn:schemas-upnp-org:service:RenderingControl:1#SetRelativeVolume",
                r#"<u:SetRelativeVolume xmlns:u="urn:schemas-upnp-org:service:RenderingControl:1"><InstanceID>0</InstanceID><Channel>Master</Channel><Adjustment>5</Adjustment></u:SetRelativeVolume>"#,
            )
            .await?;
        }
        "volume_down" => {
            soap_call(
                &client,
                &rc_url,
                "urn:schemas-upnp-org:service:RenderingControl:1#SetRelativeVolume",
                r#"<u:SetRelativeVolume xmlns:u="urn:schemas-upnp-org:service:RenderingControl:1"><InstanceID>0</InstanceID><Channel>Master</Channel><Adjustment>-5</Adjustment></u:SetRelativeVolume>"#,
            )
            .await?;
        }
        "unjoin" | "leave_group" => {
            soap_call(
                &client,
                &av_url,
                "urn:schemas-upnp-org:service:AVTransport:1#BecomeCoordinatorOfStandaloneGroup",
                r#"<u:BecomeCoordinatorOfStandaloneGroup xmlns:u="urn:schemas-upnp-org:service:AVTransport:1"><InstanceID>0</InstanceID></u:BecomeCoordinatorOfStandaloneGroup>"#,
            )
            .await?;
        }
        "join_all" | "join:all" => {
            let Some(uuid) = coordinator_uuid else {
                anyhow::bail!("cannot join Sonos speakers: coordinator UUID unknown");
            };
            let rincon_uri = escape_xml(&format!("x-rincon:{uuid}"));
            let join_body = format!(
                r#"<u:SetAVTransportURI xmlns:u="urn:schemas-upnp-org:service:AVTransport:1"><InstanceID>0</InstanceID><CurrentURI>{rincon_uri}</CurrentURI><CurrentURIMetaData></CurrentURIMetaData></u:SetAVTransportURI>"#
            );
            for (_member_id, member_host) in member_hosts {
                if member_host != host {
                    let member_base = format!("http://{}:1400", member_host.trim_end_matches('/'));
                    soap_call(
                        &client,
                        &format!("{member_base}/MediaRenderer/AVTransport/Control"),
                        "urn:schemas-upnp-org:service:AVTransport:1#SetAVTransportURI",
                        &join_body,
                    )
                    .await?;
                }
            }
        }
        other => anyhow::bail!("unsupported Sonos transport action '{other}'"),
    }
    Ok(())
}

fn map_sonos_play_mode(mode: &str) -> &'static str {
    match mode.trim().to_ascii_uppercase().as_str() {
        "REPEAT_ONE" | "SHUFFLE_REPEAT_ONE" => "one",
        "REPEAT_ALL" | "SHUFFLE" => "all",
        _ => "off",
    }
}

fn to_sonos_play_mode(repeat: &str) -> &'static str {
    match repeat.trim().to_ascii_lowercase().as_str() {
        "one" | "repeat_one" => "REPEAT_ONE",
        "all" | "repeat_all" => "REPEAT_ALL",
        "shuffle" => "SHUFFLE",
        "shuffle_norepeat" => "SHUFFLE_NOREPEAT",
        _ => "NORMAL",
    }
}

/// Extracts member `ZoneName` values for the `ZoneGroup` containing `self_uuid`.
pub fn parse_zone_group_members(soap_xml: &str, self_uuid: &str) -> Vec<String> {
    let Some(raw_state) = extract_xml_tag(soap_xml, "ZoneGroupState") else {
        return Vec::new();
    };
    let decoded = unescape_xml(&raw_state);
    let mut rest = decoded.as_str();
    while let Some(start) = rest.find("<ZoneGroup ") {
        let after_start = &rest[start..];
        let Some(end) = after_start.find("</ZoneGroup>") else {
            break;
        };
        let group_xml = &after_start[..end];
        if group_xml.contains(self_uuid) {
            let mut members = Vec::new();
            let mut mrest = group_xml;
            while let Some(mpos) = mrest.find("<ZoneGroupMember ") {
                let slice = &mrest[mpos..];
                let Some(tag_end) = slice.find('>') else {
                    break;
                };
                let tag = &slice[..tag_end];
                if let Some(name) = extract_xml_attr(tag, "ZoneName") {
                    members.push(name);
                }
                mrest = &slice[tag_end + 1..];
            }
            return members;
        }
        rest = &after_start[end + "</ZoneGroup>".len()..];
    }
    Vec::new()
}

fn extract_xml_attr(tag: &str, attr: &str) -> Option<String> {
    let needle = format!("{attr}=\"");
    let start = tag.find(&needle)? + needle.len();
    let end = tag[start..].find('"')? + start;
    let val = tag[start..end].trim();
    if val.is_empty() {
        None
    } else {
        Some(unescape_xml(val))
    }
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

fn escape_xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn unescape_xml(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_sonos_xml_tags_and_escapes_uris() {
        let xml = "<root><device><roomName>Living Room</roomName><modelName>Sonos Arc</modelName><UDN>uuid:RINCON_12345</UDN></device></root>";
        assert_eq!(
            extract_xml_tag(xml, "roomName").as_deref(),
            Some("Living Room")
        );
        assert_eq!(
            extract_xml_tag(xml, "modelName").as_deref(),
            Some("Sonos Arc")
        );
        assert_eq!(
            extract_xml_tag(xml, "UDN")
                .as_deref()
                .and_then(|u| u.strip_prefix("uuid:")),
            Some("RINCON_12345")
        );
        assert_eq!(
            escape_xml("http://192.0.2.1/rain.mp3?a=1&b=2"),
            "http://192.0.2.1/rain.mp3?a=1&amp;b=2"
        );
    }

    #[test]
    fn maps_play_modes_both_directions() {
        assert_eq!(map_sonos_play_mode("NORMAL"), "off");
        assert_eq!(map_sonos_play_mode("REPEAT_ONE"), "one");
        assert_eq!(map_sonos_play_mode("REPEAT_ALL"), "all");
        assert_eq!(to_sonos_play_mode("one"), "REPEAT_ONE");
        assert_eq!(to_sonos_play_mode("all"), "REPEAT_ALL");
        assert_eq!(to_sonos_play_mode("off"), "NORMAL");
    }

    #[test]
    fn parses_zone_group_members_for_matching_uuid() {
        let soap = concat!(
            "<ZoneGroupState>&lt;ZoneGroups&gt;",
            "&lt;ZoneGroup Coordinator=&quot;RINCON_AAA&quot;&gt;",
            "&lt;ZoneGroupMember UUID=&quot;RINCON_AAA&quot; ZoneName=&quot;Living Room&quot;/&gt;",
            "&lt;ZoneGroupMember UUID=&quot;RINCON_BBB&quot; ZoneName=&quot;Kitchen&quot;/&gt;",
            "&lt;/ZoneGroup&gt;",
            "&lt;ZoneGroup Coordinator=&quot;RINCON_CCC&quot;&gt;",
            "&lt;ZoneGroupMember UUID=&quot;RINCON_CCC&quot; ZoneName=&quot;Bedroom&quot;/&gt;",
            "&lt;/ZoneGroup&gt;",
            "&lt;/ZoneGroups&gt;</ZoneGroupState>",
        );
        assert_eq!(
            parse_zone_group_members(soap, "RINCON_BBB"),
            vec!["Living Room".to_string(), "Kitchen".to_string()]
        );
        assert_eq!(
            parse_zone_group_members(soap, "RINCON_CCC"),
            vec!["Bedroom".to_string()]
        );
    }

    #[test]
    fn resolves_media_preset_or_passthrough_uri() {
        let mut presets = BTreeMap::new();
        presets.insert(
            "rain_sleep".to_string(),
            "http://192.0.2.10:8007/stream/default".to_string(),
        );
        assert_eq!(
            resolve_media_uri("rain_sleep", &presets),
            "http://192.0.2.10:8007/stream/default"
        );
        assert_eq!(
            resolve_media_uri("http://192.0.2.10/custom.mp3", &presets),
            "http://192.0.2.10/custom.mp3"
        );
    }
}
