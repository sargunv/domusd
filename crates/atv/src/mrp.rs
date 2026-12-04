//! Compact zero-protoc Media Remote Protocol (MRP) Protobuf codec and
//! `NowPlaying` state tracker (tunneled over AirPlay 2 on tvOS 15+).

use std::collections::HashMap;

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

// MRP ProtocolMessage.Type values
pub const MSG_SEND_COMMAND: u32 = 1;
pub const MSG_SET_STATE: u32 = 4;
pub const MSG_DEVICE_INFO: u32 = 15;
pub const MSG_CLIENT_UPDATES_CONFIG: u32 = 16;
pub const MSG_GET_KEYBOARD_SESSION: u32 = 24;
pub const MSG_SET_CONNECTION_STATE: u32 = 38;
pub const MSG_WAKE_DEVICE: u32 = 41;
pub const MSG_GENERIC: u32 = 42;
pub const MSG_SET_NOW_PLAYING_CLIENT: u32 = 46;
pub const MSG_SET_NOW_PLAYING_PLAYER: u32 = 47;
pub const MSG_REMOVE_CLIENT: u32 = 53;
pub const MSG_REMOVE_PLAYER: u32 = 54;
pub const MSG_UPDATE_CLIENT: u32 = 55;
pub const MSG_UPDATE_CONTENT_ITEM: u32 = 56;

// ProtocolMessage extension field numbers
const EXT_SEND_COMMAND: u32 = 6;
const EXT_SET_STATE: u32 = 9;
const EXT_DEVICE_INFO: u32 = 20;
const EXT_CLIENT_UPDATES_CONFIG: u32 = 21;
const EXT_SET_CONNECTION_STATE: u32 = 42;
const EXT_SET_NOW_PLAYING_CLIENT: u32 = 50;
const EXT_SET_NOW_PLAYING_PLAYER: u32 = 51;
const EXT_REMOVE_CLIENT: u32 = 57;
const EXT_REMOVE_PLAYER: u32 = 58;
const EXT_UPDATE_CLIENT: u32 = 59;
const EXT_UPDATE_CONTENT_ITEM: u32 = 60;

/// Playback state reported by MRP.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaybackState {
    #[default]
    Idle,
    Playing,
    Paused,
    Stopped,
    Seeking,
}

impl PlaybackState {
    fn from_mrp_enum(v: u64) -> Self {
        match v {
            1 => Self::Playing,
            2 => Self::Paused,
            3 | 4 => Self::Stopped,
            5 => Self::Seeking,
            _ => Self::Idle,
        }
    }
}

/// High-level MRP playback command.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MrpCommand {
    Play,
    Pause,
    TogglePlayPause,
    Stop,
    NextTrack,
    PreviousTrack,
    SkipForward(f32),
    SkipBackward(f32),
    SeekToPosition(f64),
}

/// Live Now Playing snapshot synthesized from MRP state messages.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NowPlaying {
    pub state: PlaybackState,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub app_id: Option<String>,
    pub app_name: Option<String>,
    pub duration_secs: Option<f64>,
    pub elapsed_secs: Option<f64>,
}

// ---------------------------------------------------------------------------
// Minimal Protobuf wire encoder / decoder (zero protoc dependency)
// ---------------------------------------------------------------------------

pub fn write_varint(out: &mut Vec<u8>, mut val: u64) {
    loop {
        let mut byte = (val & 0x7F) as u8;
        val >>= 7;
        if val != 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if val == 0 {
            break;
        }
    }
}

pub fn read_varint(data: &[u8]) -> Result<(u64, &[u8])> {
    let mut val = 0u64;
    let mut shift = 0u32;
    for (i, &b) in data.iter().enumerate() {
        val |= u64::from(b & 0x7F) << shift;
        if (b & 0x80) == 0 {
            return Ok((val, &data[i + 1..]));
        }
        shift += 7;
        if shift >= 64 {
            bail!("MRP varint overflow");
        }
    }
    bail!("truncated MRP varint")
}

fn write_tag(out: &mut Vec<u8>, field: u32, wire_type: u8) {
    write_varint(out, (u64::from(field) << 3) | u64::from(wire_type));
}

fn write_u64_field(out: &mut Vec<u8>, field: u32, val: u64) {
    write_tag(out, field, 0);
    write_varint(out, val);
}

fn write_bool_field(out: &mut Vec<u8>, field: u32, val: bool) {
    write_u64_field(out, field, u64::from(val));
}

fn write_str_field(out: &mut Vec<u8>, field: u32, val: &str) {
    write_bytes_field(out, field, val.as_bytes());
}

fn write_bytes_field(out: &mut Vec<u8>, field: u32, val: &[u8]) {
    write_tag(out, field, 2);
    write_varint(out, val.len() as u64);
    out.extend_from_slice(val);
}

fn write_f32_field(out: &mut Vec<u8>, field: u32, val: f32) {
    write_tag(out, field, 5);
    out.extend_from_slice(&val.to_le_bytes());
}

fn write_f64_field(out: &mut Vec<u8>, field: u32, val: f64) {
    write_tag(out, field, 1);
    out.extend_from_slice(&val.to_le_bytes());
}

enum WireVal<'a> {
    Varint(u64),
    Fixed64([u8; 8]),
    Bytes(&'a [u8]),
    #[allow(dead_code)]
    Fixed32([u8; 4]),
}

fn parse_fields(mut data: &[u8]) -> Result<Vec<(u32, WireVal<'_>)>> {
    let mut fields = Vec::new();
    while !data.is_empty() {
        let (tag, rest) = read_varint(data)?;
        let field_num = (tag >> 3) as u32;
        let wire_type = (tag & 0x07) as u8;
        match wire_type {
            0 => {
                let (v, next) = read_varint(rest)?;
                fields.push((field_num, WireVal::Varint(v)));
                data = next;
            }
            1 => {
                if rest.len() < 8 {
                    bail!("truncated fixed64 in MRP protobuf");
                }
                let arr: [u8; 8] = rest[..8].try_into().unwrap();
                fields.push((field_num, WireVal::Fixed64(arr)));
                data = &rest[8..];
            }
            2 => {
                let (len, after_len) = read_varint(rest)?;
                let len = len as usize;
                if after_len.len() < len {
                    bail!("truncated length-delimited field {field_num} in MRP protobuf");
                }
                fields.push((field_num, WireVal::Bytes(&after_len[..len])));
                data = &after_len[len..];
            }
            5 => {
                if rest.len() < 4 {
                    bail!("truncated fixed32 in MRP protobuf");
                }
                let arr: [u8; 4] = rest[..4].try_into().unwrap();
                fields.push((field_num, WireVal::Fixed32(arr)));
                data = &rest[4..];
            }
            other => bail!("unsupported protobuf wire type {other} on field {field_num}"),
        }
    }
    Ok(fields)
}

fn wrap_protocol_message(msg_type: u32, ext_field: Option<(u32, &[u8])>) -> Vec<u8> {
    let mut out = Vec::with_capacity(96);
    write_u64_field(&mut out, 1, u64::from(msg_type));
    write_u64_field(&mut out, 4, 0); // errorCode = NoError
    let uid = Uuid::new_v4().to_string().to_uppercase();
    write_str_field(&mut out, 85, &uid);
    if let Some((field, payload)) = ext_field {
        write_bytes_field(&mut out, field, payload);
    }
    out
}

/// Encode `DEVICE_INFO_MESSAGE` (first message required on MRP startup).
pub fn encode_device_info(client_name: &str, unique_id: &str) -> Vec<u8> {
    let mut inner = Vec::with_capacity(160);
    write_str_field(&mut inner, 1, unique_id);
    write_str_field(&mut inner, 2, client_name);
    write_str_field(&mut inner, 3, "iPhone");
    write_str_field(&mut inner, 4, "21A329");
    write_str_field(&mut inner, 5, "com.apple.TVRemote");
    write_str_field(&mut inner, 6, "344.28");
    write_u64_field(&mut inner, 7, 1); // protocolVersion
    write_u64_field(&mut inner, 8, 108); // lastSupportedMessageType
    write_bool_field(&mut inner, 9, true); // supportsSystemPairing
    write_bool_field(&mut inner, 10, true); // allowsPairing
    write_str_field(&mut inner, 12, "com.apple.TVMusic");
    write_bool_field(&mut inner, 13, true); // supportsACL
    write_bool_field(&mut inner, 14, true); // supportsSharedQueue
    write_bool_field(&mut inner, 15, true); // supportsExtendedMotion
    write_u64_field(&mut inner, 17, 2); // sharedQueueVersion
    write_u64_field(&mut inner, 21, 1); // DeviceClass::iPhone
    write_u64_field(&mut inner, 22, 1); // logicalDeviceCount
    wrap_protocol_message(MSG_DEVICE_INFO, Some((EXT_DEVICE_INFO, &inner)))
}

/// Encode `SET_CONNECTION_STATE_MESSAGE` (`Connected = 2`).
pub fn encode_set_connection_state() -> Vec<u8> {
    let mut inner = Vec::new();
    write_u64_field(&mut inner, 1, 2); // Connected
    wrap_protocol_message(
        MSG_SET_CONNECTION_STATE,
        Some((EXT_SET_CONNECTION_STATE, &inner)),
    )
}

/// Encode `CLIENT_UPDATES_CONFIG_MESSAGE` subscribing to Now Playing & volume updates.
pub fn encode_client_updates_config() -> Vec<u8> {
    let mut inner = Vec::new();
    write_bool_field(&mut inner, 1, false); // artworkUpdates
    write_bool_field(&mut inner, 2, true); // nowPlayingUpdates
    write_bool_field(&mut inner, 3, true); // volumeUpdates
    write_bool_field(&mut inner, 4, true); // keyboardUpdates
    write_bool_field(&mut inner, 5, true); // outputDeviceUpdates
    wrap_protocol_message(
        MSG_CLIENT_UPDATES_CONFIG,
        Some((EXT_CLIENT_UPDATES_CONFIG, &inner)),
    )
}

pub fn encode_get_keyboard_session() -> Vec<u8> {
    wrap_protocol_message(MSG_GET_KEYBOARD_SESSION, None)
}

pub fn encode_wake_device() -> Vec<u8> {
    wrap_protocol_message(MSG_WAKE_DEVICE, None)
}

pub fn encode_heartbeat() -> Vec<u8> {
    wrap_protocol_message(MSG_GENERIC, None)
}

/// Encode `SEND_COMMAND_MESSAGE` for media playback control.
pub fn encode_send_command(cmd: MrpCommand) -> Vec<u8> {
    let mut inner = Vec::new();
    let mut opts = Vec::new();
    let code: u32 = match cmd {
        MrpCommand::Play => 1,
        MrpCommand::Pause => 2,
        MrpCommand::TogglePlayPause => 3,
        MrpCommand::Stop => 4,
        MrpCommand::NextTrack => 5,
        MrpCommand::PreviousTrack => 6,
        MrpCommand::SkipForward(secs) => {
            write_f32_field(&mut opts, 5, secs);
            18
        }
        MrpCommand::SkipBackward(secs) => {
            write_f32_field(&mut opts, 5, secs);
            19
        }
        MrpCommand::SeekToPosition(pos) => {
            write_f64_field(&mut opts, 9, pos);
            45
        }
    };
    write_u64_field(&mut inner, 1, u64::from(code));
    if !opts.is_empty() {
        write_bytes_field(&mut inner, 2, &opts);
    }
    wrap_protocol_message(MSG_SEND_COMMAND, Some((EXT_SEND_COMMAND, &inner)))
}

/// Encode one or more MRP `ProtocolMessage`s into length-delimited wire bytes.
pub fn frame_mrp_messages(messages: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    for msg in messages {
        write_varint(&mut out, msg.len() as u64);
        out.extend_from_slice(msg);
    }
    out
}

/// Decode one or more MRP `ProtocolMessage`s from AirPlay DataStream bytes.
pub fn unframe_mrp_messages(mut data: &[u8]) -> Result<Vec<&[u8]>> {
    let mut out = Vec::new();
    while !data.is_empty() {
        // Unprefixed message starts directly with field 1 varint tag 0x08 (e.g. ConfigureConnection).
        if data[0] == 0x08 {
            out.push(data);
            break;
        }
        let (len, rest) = read_varint(data)?;
        let len = len as usize;
        if rest.len() < len {
            bail!(
                "truncated MRP message frame (expected {len}, got {})",
                rest.len()
            );
        }
        out.push(&rest[..len]);
        data = &rest[len..];
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Incoming MRP state decoding + per-client Now Playing tracker
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone)]
struct ParsedClient {
    bundle_id: Option<String>,
    display_name: Option<String>,
}

#[derive(Debug, Default, Clone)]
struct ParsedMetadata {
    title: Option<String>,
    artist: Option<String>,
    album: Option<String>,
    duration: Option<f64>,
    elapsed: Option<f64>,
}

fn parse_client(data: &[u8]) -> ParsedClient {
    let mut out = ParsedClient::default();
    if let Ok(fields) = parse_fields(data) {
        for (num, val) in fields {
            if let WireVal::Bytes(b) = val {
                let s = String::from_utf8_lossy(b).into_owned();
                match num {
                    2 if !s.is_empty() => out.bundle_id = Some(s),
                    7 if !s.is_empty() => out.display_name = Some(s),
                    _ => {}
                }
            }
        }
    }
    out
}

fn parse_player_path(data: &[u8]) -> (ParsedClient, Option<String>) {
    let mut client = ParsedClient::default();
    let mut player_id = None;
    if let Ok(fields) = parse_fields(data) {
        for (num, val) in fields {
            if let WireVal::Bytes(b) = val {
                match num {
                    2 => client = parse_client(b),
                    3 => {
                        if let Ok(pfields) = parse_fields(b) {
                            for (pnum, pval) in pfields {
                                if pnum == 1
                                    && let WireVal::Bytes(pb) = pval
                                {
                                    player_id = Some(String::from_utf8_lossy(pb).into_owned());
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    (client, player_id)
}

fn parse_content_item_metadata(data: &[u8]) -> ParsedMetadata {
    let mut meta = ParsedMetadata::default();
    if let Ok(fields) = parse_fields(data) {
        for (num, val) in fields {
            match (num, val) {
                (1, WireVal::Bytes(b)) => {
                    let s = String::from_utf8_lossy(b).into_owned();
                    if !s.is_empty() {
                        meta.title = Some(s);
                    }
                }
                (6, WireVal::Bytes(b)) => {
                    let s = String::from_utf8_lossy(b).into_owned();
                    if !s.is_empty() {
                        meta.album = Some(s);
                    }
                }
                (7, WireVal::Bytes(b)) => {
                    let s = String::from_utf8_lossy(b).into_owned();
                    if !s.is_empty() {
                        meta.artist = Some(s);
                    }
                }
                (8, WireVal::Bytes(b)) if meta.artist.is_none() => {
                    let s = String::from_utf8_lossy(b).into_owned();
                    if !s.is_empty() {
                        meta.artist = Some(s);
                    }
                }
                (14, WireVal::Fixed64(b)) => {
                    let v = f64::from_le_bytes(b);
                    if v.is_finite() && v > 0.0 {
                        meta.duration = Some(v);
                    }
                }
                (35, WireVal::Fixed64(b)) => {
                    let v = f64::from_le_bytes(b);
                    if v.is_finite() && v >= 0.0 {
                        meta.elapsed = Some(v);
                    }
                }
                _ => {}
            }
        }
    }
    meta
}

fn parse_first_content_item_metadata(queue_bytes: &[u8]) -> Option<ParsedMetadata> {
    let fields = parse_fields(queue_bytes).ok()?;
    for (num, val) in fields {
        if num == 2
            && let WireVal::Bytes(item_bytes) = val
            && let Ok(ifields) = parse_fields(item_bytes)
        {
            for (inum, ival) in ifields {
                if inum == 2
                    && let WireVal::Bytes(mbytes) = ival
                {
                    return Some(parse_content_item_metadata(mbytes));
                }
            }
        }
    }
    None
}

/// Stateful MRP client/player tracker producing `NowPlaying` snapshots.
#[derive(Debug, Default)]
pub struct NowPlayingTracker {
    active_bundle: Option<String>,
    clients: HashMap<String, NowPlaying>,
}

impl NowPlayingTracker {
    /// Apply a raw MRP `ProtocolMessage` and return `true` if `NowPlaying` changed.
    pub fn apply_message(&mut self, msg_bytes: &[u8]) -> bool {
        let Ok(fields) = parse_fields(msg_bytes) else {
            return false;
        };
        let mut msg_type = 0u32;
        for (num, val) in &fields {
            if *num == 1
                && let WireVal::Varint(v) = val
            {
                msg_type = *v as u32;
            }
        }

        let before = self.current();

        match msg_type {
            MSG_SET_NOW_PLAYING_CLIENT => {
                for (num, val) in &fields {
                    if *num == EXT_SET_NOW_PLAYING_CLIENT
                        && let WireVal::Bytes(ext) = val
                        && let Ok(ef) = parse_fields(ext)
                    {
                        for (enum_f, eval) in ef {
                            if enum_f == 1
                                && let WireVal::Bytes(cb) = eval
                            {
                                let c = parse_client(cb);
                                if let Some(bid) = c.bundle_id {
                                    self.active_bundle = Some(bid.clone());
                                    let entry = self.clients.entry(bid.clone()).or_default();
                                    entry.app_id = Some(bid);
                                    if c.display_name.is_some() {
                                        entry.app_name = c.display_name;
                                    }
                                }
                            }
                        }
                    }
                }
            }
            MSG_SET_NOW_PLAYING_PLAYER => {
                for (num, val) in &fields {
                    if *num == EXT_SET_NOW_PLAYING_PLAYER
                        && let WireVal::Bytes(ext) = val
                        && let Ok(ef) = parse_fields(ext)
                    {
                        for (enum_f, eval) in ef {
                            if enum_f == 1
                                && let WireVal::Bytes(pp) = eval
                            {
                                let (c, _) = parse_player_path(pp);
                                if let Some(bid) = c.bundle_id {
                                    self.active_bundle = Some(bid.clone());
                                    let entry = self.clients.entry(bid.clone()).or_default();
                                    entry.app_id = Some(bid);
                                    if c.display_name.is_some() {
                                        entry.app_name = c.display_name;
                                    }
                                }
                            }
                        }
                    }
                }
            }
            MSG_UPDATE_CLIENT => {
                for (num, val) in &fields {
                    if *num == EXT_UPDATE_CLIENT
                        && let WireVal::Bytes(ext) = val
                        && let Ok(ef) = parse_fields(ext)
                    {
                        for (enum_f, eval) in ef {
                            if enum_f == 1
                                && let WireVal::Bytes(cb) = eval
                            {
                                let c = parse_client(cb);
                                if let Some(bid) = c.bundle_id {
                                    let entry = self.clients.entry(bid.clone()).or_default();
                                    entry.app_id = Some(bid);
                                    if c.display_name.is_some() {
                                        entry.app_name = c.display_name;
                                    }
                                }
                            }
                        }
                    }
                }
            }
            MSG_SET_STATE => {
                for (num, val) in &fields {
                    if *num == EXT_SET_STATE
                        && let WireVal::Bytes(ext) = val
                        && let Ok(ef) = parse_fields(ext)
                    {
                        let mut bundle_id = None;
                        let mut display_name = None;
                        let mut state = None;
                        let mut meta = None;
                        for (sf, sval) in ef {
                            match (sf, sval) {
                                (3, WireVal::Bytes(qb)) => {
                                    meta = parse_first_content_item_metadata(qb);
                                }
                                (4, WireVal::Bytes(b)) if bundle_id.is_none() => {
                                    let s = String::from_utf8_lossy(b).into_owned();
                                    if !s.is_empty() {
                                        bundle_id = Some(s);
                                    }
                                }
                                (5, WireVal::Bytes(b)) if display_name.is_none() => {
                                    let s = String::from_utf8_lossy(b).into_owned();
                                    if !s.is_empty() {
                                        display_name = Some(s);
                                    }
                                }
                                (6, WireVal::Varint(v)) => {
                                    state = Some(PlaybackState::from_mrp_enum(v));
                                }
                                (9, WireVal::Bytes(pp)) => {
                                    let (c, _) = parse_player_path(pp);
                                    if c.bundle_id.is_some() {
                                        bundle_id = c.bundle_id;
                                    }
                                    if c.display_name.is_some() {
                                        display_name = c.display_name;
                                    }
                                }
                                _ => {}
                            }
                        }
                        let key = bundle_id
                            .clone()
                            .or_else(|| self.active_bundle.clone())
                            .unwrap_or_else(|| "default".to_string());
                        if self.active_bundle.is_none() || state == Some(PlaybackState::Playing) {
                            self.active_bundle = Some(key.clone());
                        }
                        let entry = self.clients.entry(key.clone()).or_default();
                        if let Some(bid) = bundle_id {
                            entry.app_id = Some(bid);
                        }
                        if let Some(dn) = display_name {
                            entry.app_name = Some(dn);
                        }
                        if let Some(st) = state {
                            entry.state = st;
                        }
                        if let Some(m) = meta {
                            if m.title.is_some() {
                                entry.title = m.title;
                            }
                            if m.artist.is_some() {
                                entry.artist = m.artist;
                            }
                            if m.album.is_some() {
                                entry.album = m.album;
                            }
                            if m.duration.is_some() {
                                entry.duration_secs = m.duration;
                            }
                            if m.elapsed.is_some() {
                                entry.elapsed_secs = m.elapsed;
                            }
                        }
                    }
                }
            }
            MSG_UPDATE_CONTENT_ITEM => {
                for (num, val) in &fields {
                    if *num == EXT_UPDATE_CONTENT_ITEM
                        && let WireVal::Bytes(ext) = val
                        && let Ok(ef) = parse_fields(ext)
                    {
                        let mut bundle_id = None;
                        let mut meta = None;
                        for (sf, sval) in ef {
                            match (sf, sval) {
                                (1, WireVal::Bytes(ib)) => {
                                    if let Ok(ifields) = parse_fields(ib) {
                                        for (inum, ival) in ifields {
                                            if inum == 2
                                                && let WireVal::Bytes(mb) = ival
                                            {
                                                meta = Some(parse_content_item_metadata(mb));
                                            }
                                        }
                                    }
                                }
                                (2, WireVal::Bytes(pp)) => {
                                    let (c, _) = parse_player_path(pp);
                                    bundle_id = c.bundle_id;
                                }
                                _ => {}
                            }
                        }
                        if let Some(m) = meta {
                            let key = bundle_id
                                .or_else(|| self.active_bundle.clone())
                                .unwrap_or_else(|| "default".to_string());
                            let entry = self.clients.entry(key).or_default();
                            if m.title.is_some() {
                                entry.title = m.title;
                            }
                            if m.artist.is_some() {
                                entry.artist = m.artist;
                            }
                            if m.album.is_some() {
                                entry.album = m.album;
                            }
                            if m.duration.is_some() {
                                entry.duration_secs = m.duration;
                            }
                            if m.elapsed.is_some() {
                                entry.elapsed_secs = m.elapsed;
                            }
                        }
                    }
                }
            }
            MSG_REMOVE_CLIENT => {
                for (num, val) in &fields {
                    if *num == EXT_REMOVE_CLIENT
                        && let WireVal::Bytes(ext) = val
                        && let Ok(ef) = parse_fields(ext)
                    {
                        for (sf, sval) in ef {
                            if sf == 1
                                && let WireVal::Bytes(cb) = sval
                                && let Some(bid) = parse_client(cb).bundle_id
                            {
                                self.clients.remove(&bid);
                                if self.active_bundle.as_deref() == Some(&bid) {
                                    self.active_bundle = None;
                                }
                            }
                        }
                    }
                }
            }
            MSG_REMOVE_PLAYER => {
                for (num, val) in &fields {
                    if *num == EXT_REMOVE_PLAYER
                        && let WireVal::Bytes(ext) = val
                        && let Ok(ef) = parse_fields(ext)
                    {
                        for (sf, sval) in ef {
                            if sf == 1
                                && let WireVal::Bytes(pp) = sval
                                && let (c, _) = parse_player_path(pp)
                                && let Some(bid) = c.bundle_id
                                && let Some(entry) = self.clients.get_mut(&bid)
                            {
                                entry.state = PlaybackState::Idle;
                                entry.title = None;
                            }
                        }
                    }
                }
            }
            _ => {}
        }

        self.current() != before
    }

    pub fn current(&self) -> NowPlaying {
        if let Some(ref bid) = self.active_bundle
            && let Some(np) = self.clients.get(bid)
        {
            return np.clone();
        }
        // Fallback to any playing client if active_bundle wasn't set explicitly.
        if let Some(np) = self
            .clients
            .values()
            .find(|c| c.state == PlaybackState::Playing)
        {
            return np.clone();
        }
        NowPlaying::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_and_decodes_mrp_set_state_now_playing() {
        // Build a synthetic SetStateMessage containing Playing + title + bundle ID.
        let mut meta = Vec::new();
        write_str_field(&mut meta, 1, "Severance S02E01");
        write_str_field(&mut meta, 7, "Apple TV+");
        write_f64_field(&mut meta, 14, 3200.0);

        let mut item = Vec::new();
        write_bytes_field(&mut item, 2, &meta);

        let mut queue = Vec::new();
        write_bytes_field(&mut queue, 2, &item);

        let mut client = Vec::new();
        write_str_field(&mut client, 2, "com.apple.TVWatchList");
        write_str_field(&mut client, 7, "Apple TV");

        let mut path = Vec::new();
        write_bytes_field(&mut path, 2, &client);

        let mut set_state = Vec::new();
        write_bytes_field(&mut set_state, 3, &queue);
        write_u64_field(&mut set_state, 6, 1); // Playing
        write_bytes_field(&mut set_state, 9, &path);

        let msg = wrap_protocol_message(MSG_SET_STATE, Some((EXT_SET_STATE, &set_state)));
        let framed = frame_mrp_messages(&[msg]);
        let unframed = unframe_mrp_messages(&framed).unwrap();
        assert_eq!(unframed.len(), 1);

        let mut tracker = NowPlayingTracker::default();
        assert!(tracker.apply_message(unframed[0]));
        let np = tracker.current();
        assert_eq!(np.state, PlaybackState::Playing);
        assert_eq!(np.title.as_deref(), Some("Severance S02E01"));
        assert_eq!(np.app_id.as_deref(), Some("com.apple.TVWatchList"));
        assert_eq!(np.app_name.as_deref(), Some("Apple TV"));
        assert_eq!(np.duration_secs, Some(3200.0));
    }
}
