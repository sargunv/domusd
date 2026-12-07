//! Native local-first hardware drivers for `domusd`.
//!
//! Ships zero-cloud LAN drivers:
//! - **Awair Element** local HTTP pollers (`GET http://<host>/air-data/latest`).
//! - **LIFX LAN** UDP binary protocol (port 56700).
//! - **Zigbee2MQTT** MQTT broker client (`rumqttc`).
//! - **ESPHome** local HTTP/SSE event stream (`GET http://<host>/events`).
//! - **LG webOS** local SSAP WebSocket (`ws://<host>:3000`).
//! - **Lutron Caseta LEAP** mTLS client & protocol framing (port 8081).
//! - **Sonos** local UPnP/SOAP LAN client (port 1400).
//! - **Spotify** playback on Sonos through Spotify Soloist, served as a local live MP3 stream.
//! - **Tuya** local LAN encrypted DPS client (TCP port 6668, v3.3 / v3.4 / v3.5).
//! - **Apple TV** local LAN Companion Link + AirPlay 2/MRP client (`atv`).
//! - **Nest SDM** Google Smart Device Management REST driver for Nest thermostats.
//! - **SmartHQ** GE Appliances / GE Profile cloud WebSocket & ERD driver (ovens).

pub mod apple_tv;
pub mod dispatcher;
pub mod esphome;
pub mod esphome_api;
pub mod leap;
pub mod nest_sdm;
pub mod smarthq;
pub mod sonos;
pub mod spotify;
pub mod tuya;
pub mod webos;
pub mod zigbee2mqtt;

pub use apple_tv::{AppleTvCommandHandle, AppleTvDeviceTarget, spawn_apple_tv_driver};
pub use atv::HapCredentials as AppleTvCredentials;
pub use dispatcher::DriverDispatcher;
pub use esphome::{
    EspHomeDeviceTarget, esphome_press_button, esphome_set_climate, esphome_set_switch,
    spawn_esphome_drivers,
};
pub use esphome_api::{
    EspHomeNativeHandle, EspHomeNativeTarget, decode_noise_psk, spawn_esphome_native_driver,
};
pub use leap::{
    LeapCommandHandle, LeapEvent, LeapZoneCommand, LutronLeapOptions, leap_read_zones,
    leap_set_zone_level, parse_leap_frame, spawn_lutron_leap_driver,
};
pub use nest_sdm::{
    NestSdmCommandHandle, NestSdmOptions, extract_oauth_code, nest_oauth_authorize_url,
    nest_oauth_exchange_code, sdm_list_devices, short_device_id, spawn_nest_sdm_driver,
};
pub use smarthq::{
    SmartHqCommandHandle, SmartHqLoginOutcome, SmartHqMfaSession, SmartHqOptions, SmartHqToken,
    TokenRotateCallback, smarthq_login_start, smarthq_refresh_token, spawn_smarthq_driver,
};
pub use sonos::{
    SonosDeviceTarget, SonosMediaCommand, SonosUuidMap, as_radio_uri, resolve_media_uri,
    sonos_apply_media_player, sonos_transport_action, spawn_sonos_drivers,
};
pub use spotify::{SOLOIST_API_KEY_ENV, SpotifySettings, SpotifyStream, SpotifyStreamer};
pub use tuya::{
    TuyaCommandHandle, TuyaDeviceTarget, TuyaVersion, TuyaVersionPref, parse_tuya_device_selector,
    parse_tuya_local_key, spawn_tuya_driver,
};
pub use webos::{
    WebOsCommand, WebOsCommandHandle, WebOsDeviceTarget, build_wol_packet, send_wake_on_lan,
    spawn_webos_drivers,
};
pub use zigbee2mqtt::{Z2mCommandHandle, Zigbee2MqttOptions, spawn_zigbee2mqtt_driver};

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use domus_core::{
    DiscoveredDevice, DriverHealth, DriverStatus, TraitKind, TraitValue, ValueQuality,
};
use serde::Deserialize;
use tokio::net::UdpSocket;
use tokio::sync::{Notify, RwLock, mpsc};
use tracing::{info, warn};

/// Normalized event emitted by native LAN drivers into the kernel loop.
#[derive(Debug, Clone)]
pub enum DriverEvent {
    Health(DriverHealth),
    Discovery(DiscoveredDevice),
    Observation {
        driver: String,
        external_device: String,
        values: Vec<TraitValue>,
        quality: ValueQuality,
    },
}

// ---------------------------------------------------------------------------
// Awair Element local HTTP driver
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct AwairDeviceTarget {
    pub id: String,
    pub host: String,
    pub poll_interval_secs: u64,
}

#[derive(Debug, Deserialize)]
struct AwairReading {
    temp: Option<f32>,
    humid: Option<f32>,
    co2: Option<f32>,
    voc: Option<f32>,
    pm25: Option<f32>,
}

pub fn spawn_awair_pollers(
    targets: Vec<AwairDeviceTarget>,
    tx: mpsc::Sender<DriverEvent>,
) -> Vec<tokio::task::JoinHandle<()>> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap_or_default();

    targets
        .into_iter()
        .map(|target| {
            let client = client.clone();
            let tx = tx.clone();
            tokio::spawn(async move {
                let interval_secs = target.poll_interval_secs.max(5);
                let mut ticker = tokio::time::interval(Duration::from_secs(interval_secs));
                let driver_name = format!("awair:{}", target.id);
                loop {
                    ticker.tick().await;
                    let url = format!(
                        "http://{}/air-data/latest",
                        target.host.trim_end_matches('/')
                    );
                    let mut err_msg: Option<String> = None;
                    match client.get(&url).send().await {
                        Ok(resp) if resp.status().is_success() => {
                            match resp.json::<AwairReading>().await {
                                Ok(r) => {
                                    let now = Utc::now();
                                    let _ = tx
                                        .send(DriverEvent::Discovery(DiscoveredDevice {
                                            driver: "awair".to_string(),
                                            external_id: target.id.clone(),
                                            name: format!("Awair {}", target.id),
                                            manufacturer: Some("Awair".to_string()),
                                            model: Some("Awair Element".to_string()),
                                            suggested_traits: vec![TraitKind::AirQuality],
                                            first_seen: now,
                                            last_seen: now,
                                        }))
                                        .await;
                                    let _ = tx
                                        .send(DriverEvent::Observation {
                                            driver: "awair".to_string(),
                                            external_device: target.id.clone(),
                                            values: vec![TraitValue::AirQuality {
                                                temp_c: r.temp.filter(|v| v.is_finite()),
                                                humidity_pct: r.humid.filter(|v| v.is_finite()),
                                                co2_ppm: r.co2.filter(|v| v.is_finite()),
                                                voc_ppb: r.voc.filter(|v| v.is_finite()),
                                                pm25_ugm3: r.pm25.filter(|v| v.is_finite()),
                                            }],
                                            quality: ValueQuality::Ok,
                                        })
                                        .await;
                                }
                                Err(err) => {
                                    err_msg = Some(err.to_string());
                                }
                            }
                        }
                        Ok(resp) => {
                            err_msg = Some(format!("HTTP {}", resp.status()));
                        }
                        Err(err) => {
                            err_msg = Some(err.to_string());
                        }
                    }
                    let _ = tx
                        .send(DriverEvent::Health(DriverHealth {
                            driver: driver_name.clone(),
                            status: if err_msg.is_some() {
                                DriverStatus::Degraded
                            } else {
                                DriverStatus::Healthy
                            },
                            message: err_msg,
                            last_seen: Utc::now(),
                        }))
                        .await;
                }
            })
        })
        .collect()
}

// ---------------------------------------------------------------------------
// LIFX LAN UDP protocol (port 56700)
// Reference: https://lan.developer.lifx.com/docs/packet-contents
// ---------------------------------------------------------------------------

pub const LIFX_PORT: u16 = 56700;
pub const LIFX_SOURCE_ID: u32 = 0x444F_4D55;
const LIFX_PROTOCOL: u16 = 1024;
const LIFX_MSG_GET_COLOR: u16 = 101;
const LIFX_MSG_SET_COLOR: u16 = 102;
const LIFX_MSG_LIGHT_STATE: u16 = 107;
const LIFX_MSG_SET_LIGHT_POWER: u16 = 117;

/// Encode a 36-byte LIFX LAN header + payload.
/// For unicast commands (`tagged = false`), `target_mac` must be the bulb's
/// 6-byte MAC address; for broadcast discovery (`tagged = true`), use `[0; 6]`.
pub fn encode_lifx_packet(
    source: u32,
    target_mac: [u8; 6],
    msg_type: u16,
    tagged: bool,
    res_required: bool,
    payload: &[u8],
) -> Vec<u8> {
    let size = (36 + payload.len()) as u16;
    let mut buf = vec![0u8; size as usize];
    // Frame (8 bytes)
    buf[0..2].copy_from_slice(&size.to_le_bytes());
    // protocol=1024 (0x0400), addressable=1 (bit 12), tagged=bit 13
    let proto_flags: u16 = LIFX_PROTOCOL | (1 << 12) | if tagged { 1 << 13 } else { 0 };
    buf[2..4].copy_from_slice(&proto_flags.to_le_bytes());
    buf[4..8].copy_from_slice(&source.to_le_bytes());
    // Frame Address (16 bytes: 6 target MAC + 2 zero pad, 6 reserved=0, 1 flags, 1 seq)
    buf[8..14].copy_from_slice(&target_mac);
    buf[22] = if res_required { 1 } else { 0 };
    buf[23] = 1;
    // Protocol Header (12 bytes: 8 reserved=0, 2 msg_type, 2 reserved=0)
    buf[32..34].copy_from_slice(&msg_type.to_le_bytes());
    buf[36..].copy_from_slice(payload);
    buf
}

#[derive(Debug, Clone, PartialEq)]
pub struct LifxLightState {
    pub mac: String,
    pub label: String,
    pub on: bool,
    pub brightness_pct: f32,
    pub kelvin: u16,
}

/// Decode and strictly validate a LIFX `LightState` (type 107) reply packet.
pub fn decode_lifx_light_state(pkt: &[u8], expected_source: Option<u32>) -> Option<LifxLightState> {
    if pkt.len() < 36 + 52 {
        return None;
    }
    let declared_size = usize::from(u16::from_le_bytes([pkt[0], pkt[1]]));
    if declared_size != pkt.len() {
        return None;
    }
    let proto_flags = u16::from_le_bytes([pkt[2], pkt[3]]);
    let protocol = proto_flags & 0x0fff;
    let addressable = (proto_flags & (1 << 12)) != 0;
    let tagged = (proto_flags & (1 << 13)) != 0;
    if protocol != LIFX_PROTOCOL || !addressable || tagged {
        return None;
    }
    if let Some(expected) = expected_source {
        let source = u32::from_le_bytes([pkt[4], pkt[5], pkt[6], pkt[7]]);
        if source != expected {
            return None;
        }
    }
    let msg_type = u16::from_le_bytes([pkt[32], pkt[33]]);
    if msg_type != LIFX_MSG_LIGHT_STATE {
        return None;
    }
    if pkt[8..14] == [0u8; 6] {
        return None;
    }
    let mac = format!(
        "{:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}",
        pkt[8], pkt[9], pkt[10], pkt[11], pkt[12], pkt[13]
    );
    let p = &pkt[36..];
    // HSBK: hue(2), sat(2), brightness(2), kelvin(2), reserved(2), power(2), label(32)
    let brightness_raw = u16::from_le_bytes([p[4], p[5]]);
    let kelvin = u16::from_le_bytes([p[6], p[7]]);
    let power = u16::from_le_bytes([p[10], p[11]]);
    let label_bytes = &p[12..44];
    let end = label_bytes
        .iter()
        .position(|&b| b == 0)
        .unwrap_or(label_bytes.len());
    let label = String::from_utf8_lossy(&label_bytes[..end])
        .trim()
        .to_string();

    Some(LifxLightState {
        mac,
        label,
        on: power > 0,
        brightness_pct: (f32::from(brightness_raw) / 65535.0) * 100.0,
        kelvin: kelvin.clamp(1500, 9000),
    })
}

/// Send a local unicast UDP SetLightPower packet to a LIFX bulb.
pub async fn lifx_set_power(
    ip: IpAddr,
    target_mac: [u8; 6],
    on: bool,
    duration_ms: u32,
) -> anyhow::Result<()> {
    let sock = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await?;
    let mut payload = [0u8; 6];
    let level: u16 = if on { 65535 } else { 0 };
    payload[0..2].copy_from_slice(&level.to_le_bytes());
    payload[2..6].copy_from_slice(&duration_ms.to_le_bytes());
    let pkt = encode_lifx_packet(
        LIFX_SOURCE_ID,
        target_mac,
        LIFX_MSG_SET_LIGHT_POWER,
        false,
        false,
        &payload,
    );
    sock.send_to(&pkt, SocketAddr::new(ip, LIFX_PORT)).await?;
    Ok(())
}

/// Send a local unicast UDP SetColor packet (preserving warm white / kelvin & brightness).
pub async fn lifx_set_color_temp(
    ip: IpAddr,
    target_mac: [u8; 6],
    brightness_pct: f32,
    kelvin: u16,
    duration_ms: u32,
) -> anyhow::Result<()> {
    let sock = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await?;
    let mut payload = [0u8; 13];
    // reserved(1), hue(2)=0, sat(2)=0, brightness(2), kelvin(2), duration(4)
    let b = ((brightness_pct.clamp(0.0, 100.0) / 100.0) * 65535.0).round() as u16;
    payload[5..7].copy_from_slice(&b.to_le_bytes());
    payload[7..9].copy_from_slice(&kelvin.clamp(1500, 9000).to_le_bytes());
    payload[9..13].copy_from_slice(&duration_ms.to_le_bytes());
    let pkt = encode_lifx_packet(
        LIFX_SOURCE_ID,
        target_mac,
        LIFX_MSG_SET_COLOR,
        false,
        false,
        &payload,
    );
    sock.send_to(&pkt, SocketAddr::new(ip, LIFX_PORT)).await?;
    Ok(())
}

/// Parse a colon-separated MAC address (`d0:73:d5:11:22:33`) into 6 bytes.
pub fn parse_mac_bytes(mac: &str) -> Option<[u8; 6]> {
    let parts: Vec<&str> = mac.split(':').collect();
    if parts.len() != 6 {
        return None;
    }
    let mut out = [0u8; 6];
    for (i, p) in parts.iter().enumerate() {
        out[i] = u8::from_str_radix(p, 16).ok()?;
    }
    Some(out)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LifxBulbState {
    pub ip: IpAddr,
    pub brightness_pct: f32,
    pub kelvin: u16,
}

pub type LifxBulbMap = Arc<RwLock<HashMap<String, LifxBulbState>>>;

/// Poll LIFX bulbs on the LAN via UDP broadcast and optional explicit unicast
/// IPv4 hosts, recording discovered MAC -> state mappings.
/// Returns a `Notify` trigger that wakes an immediate re-poll after commands.
pub fn spawn_lifx_poller(
    broadcast_addr: Ipv4Addr,
    explicit_hosts: Vec<Ipv4Addr>,
    poll_interval_secs: u64,
    tx: mpsc::Sender<DriverEvent>,
) -> (tokio::task::JoinHandle<()>, LifxBulbMap, Arc<Notify>) {
    let bulbs = Arc::new(RwLock::new(HashMap::new()));
    let bulbs_task = bulbs.clone();
    let poll_now = Arc::new(Notify::new());
    let poll_now_task = poll_now.clone();
    let handle = tokio::spawn(async move {
        let sock = match UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await {
            Ok(s) => s,
            Err(err) => {
                warn!(error = %err, "failed to bind LIFX UDP socket");
                return;
            }
        };
        let _ = sock.set_broadcast(true);
        let mut req = encode_lifx_packet(
            LIFX_SOURCE_ID,
            [0u8; 6],
            LIFX_MSG_GET_COLOR,
            true,
            true,
            &[],
        );
        let dest = SocketAddr::new(IpAddr::V4(broadcast_addr), LIFX_PORT);
        let mut ticker = tokio::time::interval(Duration::from_secs(poll_interval_secs.max(10)));
        let mut buf = [0u8; 512];
        let mut round_seq: u8 = 0;
        let mut pending_fast = false;

        loop {
            let fast = if pending_fast {
                pending_fast = false;
                true
            } else {
                tokio::select! {
                    _ = ticker.tick() => false,
                    _ = poll_now_task.notified() => true,
                }
            };
            round_seq = round_seq.wrapping_add(1);
            if round_seq == 0 {
                round_seq = 1;
            }
            req[23] = round_seq;
            let mut sent_any = false;
            for host_ip in &explicit_hosts {
                match sock
                    .send_to(&req, SocketAddr::new(IpAddr::V4(*host_ip), LIFX_PORT))
                    .await
                {
                    Ok(_) => sent_any = true,
                    Err(err) => warn!(host = %host_ip, error = %err, "LIFX unicast poll failed"),
                }
            }
            if let Err(err) = sock.send_to(&req, dest).await
                && !sent_any
            {
                warn!(error = %err, "LIFX broadcast poll failed");
                let _ = tx
                    .send(DriverEvent::Health(DriverHealth {
                        driver: "lifx".to_string(),
                        status: DriverStatus::Degraded,
                        message: Some(err.to_string()),
                        last_seen: Utc::now(),
                    }))
                    .await;
                continue;
            }
            let wait_ms = if fast { 450 } else { 2000 };
            let deadline = tokio::time::Instant::now() + Duration::from_millis(wait_ms);
            let mut seen = 0usize;
            loop {
                let recv_res = tokio::select! {
                    _ = poll_now_task.notified() => {
                        pending_fast = true;
                        break;
                    }
                    r = tokio::time::timeout_at(deadline, sock.recv_from(&mut buf)) => r,
                };
                let Ok(Ok((n, addr))) = recv_res else {
                    break;
                };
                if n >= 24 && buf[23] != 0 && buf[23] != round_seq {
                    continue;
                }
                if let Some(st) = decode_lifx_light_state(&buf[..n], Some(LIFX_SOURCE_ID)) {
                    seen += 1;
                    bulbs_task.write().await.insert(
                        st.mac.clone(),
                        LifxBulbState {
                            ip: addr.ip(),
                            brightness_pct: st.brightness_pct,
                            kelvin: st.kelvin,
                        },
                    );
                    let now = Utc::now();
                    let _ = tx
                        .send(DriverEvent::Discovery(DiscoveredDevice {
                            driver: "lifx".to_string(),
                            external_id: st.mac.clone(),
                            name: if st.label.is_empty() {
                                format!("LIFX {}", addr.ip())
                            } else {
                                st.label.clone()
                            },
                            manufacturer: Some("LIFX".to_string()),
                            model: Some(format!("LAN {}", addr.ip())),
                            suggested_traits: vec![
                                TraitKind::Switchable,
                                TraitKind::Dimmable,
                                TraitKind::ColorTemp,
                            ],
                            first_seen: now,
                            last_seen: now,
                        }))
                        .await;
                    let _ = tx
                        .send(DriverEvent::Observation {
                            driver: "lifx".to_string(),
                            external_device: st.mac,
                            values: vec![
                                TraitValue::Switchable { on: st.on },
                                TraitValue::Dimmable {
                                    brightness_pct: st.brightness_pct,
                                },
                                TraitValue::ColorTemp { kelvin: st.kelvin },
                            ],
                            quality: ValueQuality::Ok,
                        })
                        .await;
                }
            }
            if !fast {
                info!(seen, "LIFX LAN poll complete");
            }
            let _ = tx
                .send(DriverEvent::Health(DriverHealth {
                    driver: "lifx".to_string(),
                    status: DriverStatus::Healthy,
                    message: Some(format!("{seen} bulb(s) responded")),
                    last_seen: Utc::now(),
                }))
                .await;
        }
    });
    (handle, bulbs, poll_now)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_and_decodes_lifx_light_state() {
        let mac = [0xd0, 0x73, 0xd5, 0x11, 0x22, 0x33];
        let mut pkt = encode_lifx_packet(
            LIFX_SOURCE_ID,
            mac,
            LIFX_MSG_LIGHT_STATE,
            false,
            false,
            &[0u8; 52],
        );
        // brightness = 65535 (100%), kelvin = 2700, power = 65535 (on)
        pkt[36 + 4..36 + 6].copy_from_slice(&65535u16.to_le_bytes());
        pkt[36 + 6..36 + 8].copy_from_slice(&2700u16.to_le_bytes());
        pkt[36 + 10..36 + 12].copy_from_slice(&65535u16.to_le_bytes());
        pkt[36 + 12..36 + 24].copy_from_slice(b"Bedroom Lamp");

        let decoded = decode_lifx_light_state(&pkt, Some(LIFX_SOURCE_ID)).unwrap();
        assert_eq!(decoded.mac, "d0:73:d5:11:22:33");
        assert_eq!(decoded.label, "Bedroom Lamp");
        assert!(decoded.on);
        assert!((decoded.brightness_pct - 100.0).abs() < 0.01);
        assert_eq!(decoded.kelvin, 2700);

        // Wrong source is rejected.
        assert!(decode_lifx_light_state(&pkt, Some(0x9999)).is_none());

        // Mismatched declared size is rejected.
        let mut bad_size = pkt.clone();
        bad_size[0..2].copy_from_slice(&40u16.to_le_bytes());
        assert!(decode_lifx_light_state(&bad_size, Some(LIFX_SOURCE_ID)).is_none());

        // Tagged reply or wrong protocol is rejected.
        let tagged_pkt = encode_lifx_packet(
            LIFX_SOURCE_ID,
            mac,
            LIFX_MSG_LIGHT_STATE,
            true,
            false,
            &[0u8; 52],
        );
        assert!(decode_lifx_light_state(&tagged_pkt, Some(LIFX_SOURCE_ID)).is_none());

        // All-zero MAC is rejected.
        let zero_mac_pkt = encode_lifx_packet(
            LIFX_SOURCE_ID,
            [0u8; 6],
            LIFX_MSG_LIGHT_STATE,
            false,
            false,
            &[0u8; 52],
        );
        assert!(decode_lifx_light_state(&zero_mac_pkt, Some(LIFX_SOURCE_ID)).is_none());
    }
}
