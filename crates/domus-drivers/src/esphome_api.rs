//! Native ESPHome API v1 client (TCP port 6053) with `Noise_NNpsk0_25519_ChaChaPoly_SHA256`
//! encryption.
//!
//! Speaks ESPHome's binary Noise framing and minimal Protobuf messages directly
//! so nodes do not need `web_server:` enabled.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use base64::Engine;
use chrono::Utc;
use domus_core::{
    DiscoveredDevice, DriverHealth, DriverStatus, TraitKind, TraitValue, ValueQuality,
};
use snow::TransportState;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::{RwLock, mpsc};
use tracing::{info, warn};

use crate::DriverEvent;

const NOISE_PATTERN: &str = "Noise_NNpsk0_25519_ChaChaPoly_SHA256";
const NOISE_PROLOGUE: &[u8] = b"NoiseAPIInit\x00\x00";
const NOISE_HELLO: [u8; 3] = [0x01, 0x00, 0x00];
const MAX_FRAME_BYTES: usize = 65_535;

// ESPHome Native API message IDs (from api.proto).
const MSG_HELLO_REQ: u16 = 1;
const MSG_HELLO_RESP: u16 = 2;
const MSG_AUTH_REQ: u16 = 3;
const MSG_DISCONNECT_REQ: u16 = 5;
const MSG_DISCONNECT_RESP: u16 = 6;
const MSG_PING_REQ: u16 = 7;
const MSG_PING_RESP: u16 = 8;
const MSG_LIST_ENTITIES_REQ: u16 = 11;
const MSG_LIST_BINARY_SENSOR: u16 = 12;
const MSG_LIST_LIGHT: u16 = 15;
const MSG_LIST_SWITCH: u16 = 17;
const MSG_SUBSCRIBE_STATES_REQ: u16 = 20;
const MSG_STATE_BINARY_SENSOR: u16 = 21;
const MSG_STATE_LIGHT: u16 = 24;
const MSG_STATE_SWITCH: u16 = 26;
const MSG_CMD_LIGHT: u16 = 32;
const MSG_CMD_SWITCH: u16 = 33;
const MSG_LIST_CLIMATE: u16 = 46;
const MSG_STATE_CLIMATE: u16 = 47;
const MSG_CMD_CLIMATE: u16 = 48;
const MSG_LIST_BUTTON: u16 = 61;
const MSG_CMD_BUTTON: u16 = 62;

#[derive(Debug, Clone)]
pub struct EspHomeNativeTarget {
    pub id: String,
    pub host: String,
    pub port: u16,
    pub api_key_b64: String,
    pub poll_interval_secs: u64,
}

#[derive(Debug, Clone)]
enum EspHomeNativeCommand {
    PressButton {
        key: u32,
    },
    SetSwitch {
        key: u32,
        on: bool,
    },
    SetLight {
        key: u32,
        on: bool,
    },
    SetClimate {
        key: u32,
        mode: Option<u32>,
        target_temp_c: Option<f32>,
    },
}

#[derive(Debug, Clone)]
struct EntityMeta {
    domain: &'static str,
    object_id: String,
}

/// Handle used by `DriverDispatcher` to send commands over a live Noise TCP 6053 session.
#[derive(Clone)]
pub struct EspHomeNativeHandle {
    tx: mpsc::UnboundedSender<EspHomeNativeCommand>,
    /// Maps `"<domain>-<object_id>"` (lowercase) -> ESPHome `fixed32 key`.
    entity_keys: Arc<RwLock<HashMap<String, u32>>>,
}

impl EspHomeNativeHandle {
    async fn lookup_key(&self, entity_part: &str) -> Result<u32> {
        let norm = entity_part.trim().to_ascii_lowercase();
        self.entity_keys
            .read()
            .await
            .get(&norm)
            .copied()
            .ok_or_else(|| anyhow::anyhow!("ESPHome entity '{entity_part}' not discovered yet"))
    }

    pub async fn press_button(&self, object_id: &str) -> Result<()> {
        let key = self.lookup_key(&format!("button-{object_id}")).await?;
        self.tx
            .send(EspHomeNativeCommand::PressButton { key })
            .map_err(|_| anyhow::anyhow!("ESPHome native API channel closed"))
    }

    pub async fn set_switch(&self, object_id: &str, on: bool) -> Result<()> {
        let key = self.lookup_key(&format!("switch-{object_id}")).await?;
        self.tx
            .send(EspHomeNativeCommand::SetSwitch { key, on })
            .map_err(|_| anyhow::anyhow!("ESPHome native API channel closed"))
    }

    pub async fn set_light(&self, object_id: &str, on: bool) -> Result<()> {
        let key = self.lookup_key(&format!("light-{object_id}")).await?;
        self.tx
            .send(EspHomeNativeCommand::SetLight { key, on })
            .map_err(|_| anyhow::anyhow!("ESPHome native API channel closed"))
    }

    pub async fn set_climate(
        &self,
        object_id: &str,
        mode: &str,
        target_temp_c: Option<f32>,
    ) -> Result<()> {
        let key = self.lookup_key(&format!("climate-{object_id}")).await?;
        let mode_num = climate_mode_to_proto(mode);
        self.tx
            .send(EspHomeNativeCommand::SetClimate {
                key,
                mode: mode_num,
                target_temp_c: target_temp_c.filter(|t| t.is_finite()),
            })
            .map_err(|_| anyhow::anyhow!("ESPHome native API channel closed"))
    }
}

pub fn spawn_esphome_native_driver(
    target: EspHomeNativeTarget,
    tx: mpsc::Sender<DriverEvent>,
) -> (tokio::task::JoinHandle<()>, EspHomeNativeHandle) {
    let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel();
    let entity_keys: Arc<RwLock<HashMap<String, u32>>> = Arc::new(RwLock::new(HashMap::new()));
    let handle = EspHomeNativeHandle {
        tx: cmd_tx,
        entity_keys: entity_keys.clone(),
    };

    let task = tokio::spawn(async move {
        let driver_name = format!("esphome:{}", target.id);
        let retry = Duration::from_secs(target.poll_interval_secs.max(5));

        loop {
            match run_native_session(&target, &tx, &entity_keys, &mut cmd_rx).await {
                Ok(()) => {}
                Err(err) => {
                    warn!(host = %target.host, port = target.port, error = %err, "ESPHome native API session ended");
                    let status = if err.to_string().contains("encryption key")
                        || err.to_string().contains("MAC failure")
                    {
                        DriverStatus::AuthExpired
                    } else {
                        DriverStatus::Unreachable
                    };
                    let _ = tx
                        .send(DriverEvent::Health(DriverHealth {
                            driver: driver_name.clone(),
                            status,
                            message: Some(err.to_string()),
                            last_seen: Utc::now(),
                        }))
                        .await;
                }
            }
            // Drain stale queued commands while disconnected.
            while cmd_rx.try_recv().is_ok() {}
            tokio::time::sleep(retry).await;
        }
    });

    (task, handle)
}

async fn run_native_session(
    target: &EspHomeNativeTarget,
    tx: &mpsc::Sender<DriverEvent>,
    entity_keys: &Arc<RwLock<HashMap<String, u32>>>,
    cmd_rx: &mut mpsc::UnboundedReceiver<EspHomeNativeCommand>,
) -> Result<()> {
    let psk = decode_noise_psk(&target.api_key_b64)?;
    let addr = format!("{}:{}", target.host.trim(), target.port);
    let stream = tokio::time::timeout(Duration::from_secs(8), TcpStream::connect(&addr))
        .await
        .with_context(|| format!("timeout connecting to {addr}"))?
        .with_context(|| format!("connect {addr}"))?;

    let (mut conn, server_name) = NoiseConnection::connect(stream, &psk).await?;
    let driver_name = format!("esphome:{}", target.id);
    info!(
        host = %target.host,
        server_name = %server_name.as_deref().unwrap_or(&target.id),
        "ESPHome Noise API connected"
    );

    // Hello -> Auth -> ListEntities -> SubscribeStates
    conn.send_message(MSG_HELLO_REQ, &encode_hello_request("domusd"))
        .await?;
    conn.send_message(MSG_AUTH_REQ, &[]).await?;
    conn.send_message(MSG_LIST_ENTITIES_REQ, &[]).await?;
    conn.send_message(MSG_SUBSCRIBE_STATES_REQ, &[]).await?;

    let _ = tx
        .send(DriverEvent::Health(DriverHealth {
            driver: driver_name.clone(),
            status: DriverStatus::Healthy,
            message: Some(format!("{}:{}", target.host, target.port)),
            last_seen: Utc::now(),
        }))
        .await;

    let mut metas: HashMap<u32, EntityMeta> = HashMap::new();
    let mut ping_interval = tokio::time::interval(Duration::from_secs(25));
    ping_interval.tick().await;

    loop {
        tokio::select! {
            _ = ping_interval.tick() => {
                conn.send_message(MSG_PING_REQ, &[]).await?;
            }
            Some(cmd) = cmd_rx.recv() => {
                let (msg_type, payload) = encode_command(&cmd);
                conn.send_message(msg_type, &payload).await?;
            }
            res = conn.recv_message() => {
                let (msg_type, payload) = res?;
                match msg_type {
                    MSG_HELLO_RESP => {}
                    MSG_PING_REQ => {
                        conn.send_message(MSG_PING_RESP, &[]).await?;
                    }
                    MSG_PING_RESP => {
                        let _ = tx
                            .send(DriverEvent::Health(DriverHealth {
                                driver: driver_name.clone(),
                                status: DriverStatus::Healthy,
                                message: Some(format!("{}:{}", target.host, target.port)),
                                last_seen: Utc::now(),
                            }))
                            .await;
                    }
                    MSG_DISCONNECT_REQ => {
                        let _ = conn.send_message(MSG_DISCONNECT_RESP, &[]).await;
                        return Ok(());
                    }
                    MSG_LIST_BINARY_SENSOR
                    | MSG_LIST_LIGHT
                    | MSG_LIST_SWITCH
                    | MSG_LIST_CLIMATE
                    | MSG_LIST_BUTTON => {
                        if let Some((key, domain, object_id, name, traits)) =
                            decode_list_entity(msg_type, &payload)
                        {
                            let entity_part = format!("{domain}-{object_id}");
                            let external_id = format!("{}:{entity_part}", target.id);
                            metas.insert(key, EntityMeta { domain, object_id: object_id.clone() });
                            entity_keys
                                .write()
                                .await
                                .insert(entity_part.to_ascii_lowercase(), key);
                            let now = Utc::now();
                            let _ = tx
                                .send(DriverEvent::Discovery(DiscoveredDevice {
                                    driver: "esphome".to_string(),
                                    external_id,
                                    name,
                                    manufacturer: Some("ESPHome".to_string()),
                                    model: server_name.clone().or_else(|| Some(target.id.clone())),
                                    suggested_traits: traits,
                                    first_seen: now,
                                    last_seen: now,
                                }))
                                .await;
                        }
                    }
                    MSG_STATE_BINARY_SENSOR
                    | MSG_STATE_LIGHT
                    | MSG_STATE_SWITCH
                    | MSG_STATE_CLIMATE => {
                        if let Some((key, value)) = decode_state_message(msg_type, &payload)
                            && let Some(meta) = metas.get(&key)
                        {
                            let external_device =
                                format!("{}:{}-{}", target.id, meta.domain, meta.object_id);
                            let _ = tx
                                .send(DriverEvent::Observation {
                                    driver: "esphome".to_string(),
                                    external_device,
                                    values: vec![value],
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
}

// ---------------------------------------------------------------------------
// Noise_NNpsk0_25519_ChaChaPoly_SHA256 framing
// ---------------------------------------------------------------------------

pub fn decode_noise_psk(b64: &str) -> Result<[u8; 32]> {
    let raw = base64::engine::general_purpose::STANDARD
        .decode(b64.trim())
        .context("invalid base64 ESPHome encryption key")?;
    raw.try_into()
        .map_err(|_| anyhow::anyhow!("ESPHome encryption key must decode to 32 bytes"))
}

struct NoiseConnection {
    stream: TcpStream,
    transport: TransportState,
}

impl NoiseConnection {
    async fn connect(mut stream: TcpStream, psk: &[u8; 32]) -> Result<(Self, Option<String>)> {
        let mut handshake = snow::Builder::new(NOISE_PATTERN.parse()?)
            .prologue(NOISE_PROLOGUE)?
            .psk(0, psk)?
            .build_initiator()?;

        let mut msg1 = [0u8; 128];
        let msg1_len = handshake.write_message(&[], &mut msg1)?;

        // Send NOISE_HELLO followed immediately by ClientHandshake frame (`0x00` status + msg1).
        let hs_frame_len = msg1_len + 1;
        let mut out = Vec::with_capacity(3 + 3 + hs_frame_len);
        out.extend_from_slice(&NOISE_HELLO);
        out.push(0x01);
        out.extend_from_slice(&(hs_frame_len as u16).to_be_bytes());
        out.push(0x00);
        out.extend_from_slice(&msg1[..msg1_len]);
        stream.write_all(&out).await?;
        stream.flush().await?;

        // 1. ServerHello
        let hello = read_noise_frame(&mut stream).await?;
        if hello.first().copied() != Some(0x01) {
            bail!(
                "ESPHome server rejected Noise hello: {:?}",
                String::from_utf8_lossy(&hello)
            );
        }
        let server_name = hello[1..]
            .split(|&b| b == 0)
            .next()
            .filter(|s| !s.is_empty())
            .map(|s| String::from_utf8_lossy(s).to_string());

        // 2. ServerHandshake
        let server_hs = read_noise_frame(&mut stream).await?;
        if server_hs.is_empty() {
            bail!("empty ESPHome Noise handshake response");
        }
        if server_hs[0] != 0x00 {
            let reason = String::from_utf8_lossy(&server_hs[1..]);
            bail!("ESPHome Noise handshake failed: {reason}");
        }
        let mut dummy = [0u8; 128];
        handshake
            .read_message(&server_hs[1..], &mut dummy)
            .map_err(|err| anyhow::anyhow!("ESPHome encryption key / handshake error: {err}"))?;

        let transport = handshake.into_transport_mode()?;
        Ok((Self { stream, transport }, server_name))
    }

    async fn send_message(&mut self, msg_type: u16, payload: &[u8]) -> Result<()> {
        let mut plain = Vec::with_capacity(4 + payload.len());
        plain.extend_from_slice(&msg_type.to_be_bytes());
        plain.extend_from_slice(&(payload.len() as u16).to_be_bytes());
        plain.extend_from_slice(payload);

        let mut cipher = vec![0u8; plain.len() + 32];
        let ct_len = self.transport.write_message(&plain, &mut cipher)?;
        if ct_len > MAX_FRAME_BYTES {
            bail!("ESPHome encrypted frame too large ({ct_len} bytes)");
        }
        let mut frame = Vec::with_capacity(3 + ct_len);
        frame.push(0x01);
        frame.extend_from_slice(&(ct_len as u16).to_be_bytes());
        frame.extend_from_slice(&cipher[..ct_len]);
        self.stream.write_all(&frame).await?;
        self.stream.flush().await?;
        Ok(())
    }

    async fn recv_message(&mut self) -> Result<(u16, Vec<u8>)> {
        let ct = read_noise_frame(&mut self.stream).await?;
        let mut plain = vec![0u8; ct.len()];
        let pt_len = self.transport.read_message(&ct, &mut plain)?;
        if pt_len < 4 {
            bail!("ESPHome transport frame too short ({pt_len} bytes)");
        }
        let msg_type = u16::from_be_bytes([plain[0], plain[1]]);
        let data_len = u16::from_be_bytes([plain[2], plain[3]]) as usize;
        if 4 + data_len > pt_len {
            bail!("ESPHome transport payload truncated");
        }
        Ok((msg_type, plain[4..4 + data_len].to_vec()))
    }
}

async fn read_noise_frame(stream: &mut TcpStream) -> Result<Vec<u8>> {
    let mut hdr = [0u8; 3];
    stream.read_exact(&mut hdr).await?;
    if hdr[0] != 0x01 {
        bail!(
            "expected ESPHome Noise frame marker 0x01, got 0x{:02x}",
            hdr[0]
        );
    }
    let len = u16::from_be_bytes([hdr[1], hdr[2]]) as usize;
    let mut body = vec![0u8; len];
    stream.read_exact(&mut body).await?;
    Ok(body)
}

// ---------------------------------------------------------------------------
// Minimal Protobuf wire codec (zero external codegen)
// ---------------------------------------------------------------------------

fn pb_write_varint(out: &mut Vec<u8>, mut val: u64) {
    loop {
        let byte = (val & 0x7F) as u8;
        val >>= 7;
        if val == 0 {
            out.push(byte);
            break;
        }
        out.push(byte | 0x80);
    }
}

fn pb_write_tag(out: &mut Vec<u8>, field: u32, wire_type: u8) {
    pb_write_varint(out, ((field as u64) << 3) | (wire_type as u64));
}

fn pb_write_string(out: &mut Vec<u8>, field: u32, s: &str) {
    pb_write_tag(out, field, 2);
    pb_write_varint(out, s.len() as u64);
    out.extend_from_slice(s.as_bytes());
}

fn pb_write_bool(out: &mut Vec<u8>, field: u32, val: bool) {
    pb_write_tag(out, field, 0);
    out.push(u8::from(val));
}

fn pb_write_u32(out: &mut Vec<u8>, field: u32, val: u32) {
    pb_write_tag(out, field, 0);
    pb_write_varint(out, val as u64);
}

fn pb_write_fixed32(out: &mut Vec<u8>, field: u32, val: u32) {
    pb_write_tag(out, field, 5);
    out.extend_from_slice(&val.to_le_bytes());
}

fn pb_write_f32(out: &mut Vec<u8>, field: u32, val: f32) {
    pb_write_tag(out, field, 5);
    out.extend_from_slice(&val.to_le_bytes());
}

enum PbVal<'a> {
    Varint(u64),
    Fixed32([u8; 4]),
    Bytes(&'a [u8]),
}

fn pb_iter(mut data: &[u8]) -> Vec<(u32, PbVal<'_>)> {
    let mut fields = Vec::new();
    while !data.is_empty() {
        let Some(tag) = pb_read_varint(&mut data) else {
            break;
        };
        let field = (tag >> 3) as u32;
        let wire = (tag & 0x07) as u8;
        match wire {
            0 => {
                let Some(v) = pb_read_varint(&mut data) else {
                    break;
                };
                fields.push((field, PbVal::Varint(v)));
            }
            1 => {
                if data.len() < 8 {
                    break;
                }
                data = &data[8..];
            }
            2 => {
                let Some(len) = pb_read_varint(&mut data) else {
                    break;
                };
                let len = len as usize;
                if data.len() < len {
                    break;
                }
                fields.push((field, PbVal::Bytes(&data[..len])));
                data = &data[len..];
            }
            5 => {
                if data.len() < 4 {
                    break;
                }
                let arr: [u8; 4] = [data[0], data[1], data[2], data[3]];
                fields.push((field, PbVal::Fixed32(arr)));
                data = &data[4..];
            }
            _ => break,
        }
    }
    fields
}

fn pb_read_varint(data: &mut &[u8]) -> Option<u64> {
    let mut out = 0u64;
    let mut shift = 0u32;
    while !data.is_empty() && shift < 64 {
        let b = data[0];
        *data = &data[1..];
        out |= ((b & 0x7F) as u64) << shift;
        if b & 0x80 == 0 {
            return Some(out);
        }
        shift += 7;
    }
    None
}

fn encode_hello_request(client_info: &str) -> Vec<u8> {
    let mut out = Vec::new();
    pb_write_string(&mut out, 1, client_info);
    pb_write_u32(&mut out, 2, 1);
    pb_write_u32(&mut out, 3, 10);
    out
}

fn encode_command(cmd: &EspHomeNativeCommand) -> (u16, Vec<u8>) {
    let mut out = Vec::new();
    match cmd {
        EspHomeNativeCommand::PressButton { key } => {
            pb_write_fixed32(&mut out, 1, *key);
            (MSG_CMD_BUTTON, out)
        }
        EspHomeNativeCommand::SetSwitch { key, on } => {
            pb_write_fixed32(&mut out, 1, *key);
            pb_write_bool(&mut out, 2, *on);
            (MSG_CMD_SWITCH, out)
        }
        EspHomeNativeCommand::SetLight { key, on } => {
            pb_write_fixed32(&mut out, 1, *key);
            pb_write_bool(&mut out, 2, true);
            pb_write_bool(&mut out, 3, *on);
            (MSG_CMD_LIGHT, out)
        }
        EspHomeNativeCommand::SetClimate {
            key,
            mode,
            target_temp_c,
        } => {
            pb_write_fixed32(&mut out, 1, *key);
            if let Some(m) = *mode {
                pb_write_bool(&mut out, 2, true);
                pb_write_u32(&mut out, 3, m);
            }
            if let Some(t) = *target_temp_c {
                pb_write_bool(&mut out, 4, true);
                pb_write_f32(&mut out, 5, t);
            }
            (MSG_CMD_CLIMATE, out)
        }
    }
}

fn slugify_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut last_under = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            last_under = false;
        } else if !last_under && !out.is_empty() {
            out.push('_');
            last_under = true;
        }
    }
    out.trim_end_matches('_').to_string()
}

fn decode_list_entity(
    msg_type: u16,
    payload: &[u8],
) -> Option<(u32, &'static str, String, String, Vec<TraitKind>)> {
    let (domain, traits) = match msg_type {
        MSG_LIST_BINARY_SENSOR => ("binary_sensor", vec![TraitKind::ContactSensor]),
        MSG_LIST_LIGHT => ("light", vec![TraitKind::Switchable]),
        MSG_LIST_SWITCH => ("switch", vec![TraitKind::Switchable]),
        MSG_LIST_CLIMATE => ("climate", vec![TraitKind::Climate]),
        MSG_LIST_BUTTON => ("button", vec![TraitKind::TriggerOnly]),
        _ => return None,
    };
    let mut object_id = String::new();
    let mut key = None;
    let mut name = String::new();
    for (field, val) in pb_iter(payload) {
        match (field, val) {
            (1, PbVal::Bytes(b)) => object_id = String::from_utf8_lossy(b).to_string(),
            (2, PbVal::Fixed32(arr)) => key = Some(u32::from_le_bytes(arr)),
            (3, PbVal::Bytes(b)) => name = String::from_utf8_lossy(b).to_string(),
            _ => {}
        }
    }
    let key = key?;
    if object_id.is_empty() {
        object_id = if !name.is_empty() {
            slugify_name(&name)
        } else {
            format!("{key:x}")
        };
    }
    if name.is_empty() {
        name = object_id.clone();
    }
    Some((key, domain, object_id, name, traits))
}

fn decode_state_message(msg_type: u16, payload: &[u8]) -> Option<(u32, TraitValue)> {
    let mut key = None;
    let mut bool_state = false;
    let mut mode_num = 0u32;
    let mut current_temp = None;
    let mut target_temp = None;
    let mut missing = false;

    for (field, val) in pb_iter(payload) {
        match (msg_type, field, val) {
            (_, 1, PbVal::Fixed32(arr)) => key = Some(u32::from_le_bytes(arr)),
            (MSG_STATE_BINARY_SENSOR | MSG_STATE_LIGHT | MSG_STATE_SWITCH, 2, PbVal::Varint(v)) => {
                bool_state = v != 0;
            }
            (MSG_STATE_CLIMATE, 2, PbVal::Varint(v)) => mode_num = v as u32,
            (MSG_STATE_CLIMATE, 3, PbVal::Fixed32(arr)) => {
                let f = f32::from_le_bytes(arr);
                if f.is_finite() {
                    current_temp = Some(f);
                }
            }
            (MSG_STATE_CLIMATE, 4, PbVal::Fixed32(arr)) => {
                let f = f32::from_le_bytes(arr);
                if f.is_finite() {
                    target_temp = Some(f);
                }
            }
            (MSG_STATE_CLIMATE, 17, PbVal::Varint(v)) => missing = v != 0,
            (MSG_STATE_SWITCH, 4, PbVal::Varint(v)) => missing = v != 0,
            _ => {}
        }
    }
    let key = key?;
    if missing {
        return None;
    }
    let value = match msg_type {
        MSG_STATE_BINARY_SENSOR => TraitValue::ContactSensor { open: bool_state },
        MSG_STATE_LIGHT | MSG_STATE_SWITCH => TraitValue::Switchable { on: bool_state },
        MSG_STATE_CLIMATE => TraitValue::Climate {
            mode: climate_mode_from_proto(mode_num).to_string(),
            current_temp_c: current_temp,
            target_temp_c: target_temp,
        },
        _ => return None,
    };
    Some((key, value))
}

fn climate_mode_from_proto(m: u32) -> &'static str {
    match m {
        0 => "off",
        1 => "heat_cool",
        2 => "cool",
        3 => "heat",
        4 => "fan_only",
        5 => "dry",
        6 => "auto",
        _ => "off",
    }
}

fn climate_mode_to_proto(mode: &str) -> Option<u32> {
    match mode.trim().to_ascii_lowercase().as_str() {
        "off" => Some(0),
        "heat_cool" => Some(1),
        "cool" => Some(2),
        "heat" => Some(3),
        "fan_only" => Some(4),
        "dry" => Some(5),
        "auto" => Some(6),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use tokio::net::TcpListener;

    use super::*;

    #[test]
    fn encodes_and_decodes_esphome_protobuf_messages() {
        // ListEntitiesClimateResponse
        let mut list = Vec::new();
        pb_write_string(&mut list, 1, "whynter_arc_14s");
        pb_write_fixed32(&mut list, 2, 0x1234_5678);
        pb_write_string(&mut list, 3, "Whynter Arc-14S");
        let (key, dom, oid, name, traits) =
            decode_list_entity(MSG_LIST_CLIMATE, &list).expect("decoded");
        assert_eq!(key, 0x1234_5678);
        assert_eq!(dom, "climate");
        assert_eq!(oid, "whynter_arc_14s");
        assert_eq!(name, "Whynter Arc-14S");
        assert_eq!(traits, vec![TraitKind::Climate]);

        // ClimateStateResponse
        let mut st = Vec::new();
        pb_write_fixed32(&mut st, 1, 0x1234_5678);
        pb_write_u32(&mut st, 2, 2); // cool
        pb_write_f32(&mut st, 3, 23.5);
        pb_write_f32(&mut st, 4, 21.0);
        let (skey, val) = decode_state_message(MSG_STATE_CLIMATE, &st).expect("state");
        assert_eq!(skey, 0x1234_5678);
        assert_eq!(
            val,
            TraitValue::Climate {
                mode: "cool".to_string(),
                current_temp_c: Some(23.5),
                target_temp_c: Some(21.0),
            }
        );

        // ClimateCommandRequest roundtrip fields
        let (cid, cbytes) = encode_command(&EspHomeNativeCommand::SetClimate {
            key: 0x1234_5678,
            mode: Some(2),
            target_temp_c: Some(22.0),
        });
        assert_eq!(cid, MSG_CMD_CLIMATE);
        let fields = pb_iter(&cbytes);
        assert_eq!(fields.len(), 5);
    }

    #[tokio::test]
    async fn noise_nnpsk0_handshake_and_transport_roundtrip() {
        let psk = [0x42u8; 32];
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            // Read NOISE_HELLO
            let hello = read_noise_frame(&mut sock).await.unwrap();
            assert!(hello.is_empty());
            // Reply ServerHello
            let server_hello = b"\x01test-node\x00aabbccddeeff\x00";
            let mut resp = Vec::new();
            resp.push(0x01);
            resp.extend_from_slice(&(server_hello.len() as u16).to_be_bytes());
            resp.extend_from_slice(server_hello);
            sock.write_all(&resp).await.unwrap();

            // Read ClientHandshake
            let client_hs = read_noise_frame(&mut sock).await.unwrap();
            assert_eq!(client_hs[0], 0x00);

            let mut hs = snow::Builder::new(NOISE_PATTERN.parse().unwrap())
                .prologue(NOISE_PROLOGUE)
                .unwrap()
                .psk(0, &psk)
                .unwrap()
                .build_responder()
                .unwrap();
            let mut buf = [0u8; 128];
            hs.read_message(&client_hs[1..], &mut buf).unwrap();
            let len = hs.write_message(&[], &mut buf).unwrap();

            let mut hs_resp = Vec::new();
            hs_resp.push(0x01);
            hs_resp.extend_from_slice(&((len + 1) as u16).to_be_bytes());
            hs_resp.push(0x00);
            hs_resp.extend_from_slice(&buf[..len]);
            sock.write_all(&hs_resp).await.unwrap();
            sock.flush().await.unwrap();

            let mut transport = hs.into_transport_mode().unwrap();
            // Read one encrypted HelloRequest and echo back PingRequest
            let ct = read_noise_frame(&mut sock).await.unwrap();
            let mut pt = vec![0u8; ct.len()];
            let pt_len = transport.read_message(&ct, &mut pt).unwrap();
            assert_eq!(u16::from_be_bytes([pt[0], pt[1]]), MSG_HELLO_REQ);
            assert!(pt_len >= 4);

            let plain = [0x00, 0x07, 0x00, 0x00]; // MSG_PING_REQ, len 0
            let mut out_ct = vec![0u8; 64];
            let out_len = transport.write_message(&plain, &mut out_ct).unwrap();
            let mut frame = vec![0x01];
            frame.extend_from_slice(&(out_len as u16).to_be_bytes());
            frame.extend_from_slice(&out_ct[..out_len]);
            sock.write_all(&frame).await.unwrap();
            sock.flush().await.unwrap();
        });

        let stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let (mut conn, name) = NoiseConnection::connect(stream, &psk).await.unwrap();
        assert_eq!(name.as_deref(), Some("test-node"));
        conn.send_message(MSG_HELLO_REQ, &encode_hello_request("domusd"))
            .await
            .unwrap();
        let (msg_type, body) = conn.recv_message().await.unwrap();
        assert_eq!(msg_type, MSG_PING_REQ);
        assert!(body.is_empty());
        server.await.unwrap();
    }
}
