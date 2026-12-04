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
pub const MSG_VOLUME_CONTROL_AVAILABILITY: u32 = 17;
pub const MSG_GET_KEYBOARD_SESSION: u32 = 24;
pub const MSG_PLAYBACK_QUEUE_REQUEST: u32 = 32;
pub const MSG_DEVICE_INFO_UPDATE: u32 = 37;
pub const MSG_SET_CONNECTION_STATE: u32 = 38;
pub const MSG_WAKE_DEVICE: u32 = 41;
pub const MSG_GENERIC: u32 = 42;
pub const MSG_SET_NOW_PLAYING_CLIENT: u32 = 46;
pub const MSG_SET_NOW_PLAYING_PLAYER: u32 = 47;
pub const MSG_SET_VOLUME: u32 = 51;
pub const MSG_VOLUME_DID_CHANGE: u32 = 52;
pub const MSG_REMOVE_CLIENT: u32 = 53;
pub const MSG_REMOVE_PLAYER: u32 = 54;
pub const MSG_UPDATE_CLIENT: u32 = 55;
pub const MSG_UPDATE_CONTENT_ITEM: u32 = 56;
pub const MSG_UPDATE_CONTENT_ITEM_ARTWORK: u32 = 57;
pub const MSG_VOLUME_CONTROL_CAPABILITIES_DID_CHANGE: u32 = 64;

// ProtocolMessage extension field numbers
const EXT_SEND_COMMAND: u32 = 6;
const EXT_SET_STATE: u32 = 9;
const EXT_DEVICE_INFO: u32 = 20;
const EXT_CLIENT_UPDATES_CONFIG: u32 = 21;
const EXT_VOLUME_CONTROL_AVAILABILITY: u32 = 22;
const EXT_PLAYBACK_QUEUE_REQUEST: u32 = 37;
const EXT_SET_CONNECTION_STATE: u32 = 42;
const EXT_SET_NOW_PLAYING_CLIENT: u32 = 50;
const EXT_SET_NOW_PLAYING_PLAYER: u32 = 51;
const EXT_SET_VOLUME: u32 = 55;
const EXT_VOLUME_DID_CHANGE: u32 = 56;
const EXT_REMOVE_CLIENT: u32 = 57;
const EXT_REMOVE_PLAYER: u32 = 58;
const EXT_UPDATE_CLIENT: u32 = 59;
const EXT_UPDATE_CONTENT_ITEM: u32 = 60;
const EXT_UPDATE_CONTENT_ITEM_ARTWORK: u32 = 61;
const EXT_VOLUME_CONTROL_CAPABILITIES_DID_CHANGE: u32 = 68;

/// Offset in seconds between Unix epoch (1970-01-01) and Apple Cocoa / CFAbsoluteTime epoch (2001-01-01).
pub const APPLE_COCOA_EPOCH_OFFSET: f64 = 978_307_200.0;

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
    /// Playback speed reported by `ContentItemMetadata.playbackRate` (e.g. `1.0` playing, `0.0` paused).
    pub playback_rate: Option<f32>,
    /// Reference Unix epoch timestamp (seconds) corresponding to `elapsed_secs`,
    /// converted from Apple's Cocoa/CFAbsoluteTime epoch (`elapsedTimeTimestamp + 978_307_200`).
    pub elapsed_timestamp: Option<f64>,
    /// Whether tvOS indicates artwork is available for the current item.
    pub artwork_available: bool,
    /// Stable artwork / content identifier useful for caching fetched artwork.
    pub artwork_id: Option<String>,
    /// MIME type of artwork bytes (e.g. `"image/jpeg"` or `"image/png"`).
    pub artwork_mime_type: Option<String>,
    /// Optional remote artwork URL reported by the player.
    pub artwork_url: Option<String>,
    pub series_name: Option<String>,
    pub season_number: Option<u32>,
    pub episode_number: Option<u32>,
}

impl NowPlaying {
    /// Estimate the live scrubber position in seconds at `now_unix_secs` using
    /// `elapsed_secs`, `elapsed_timestamp`, and `playback_rate`.
    pub fn estimated_elapsed_secs(&self, now_unix_secs: f64) -> Option<f64> {
        if !now_unix_secs.is_finite() {
            return None;
        }
        let base = match (self.elapsed_secs, self.elapsed_timestamp) {
            (Some(e), _) => e,
            (None, Some(_)) => 0.0,
            (None, None) => return None,
        };
        let mut pos = base;
        if self.state == PlaybackState::Playing
            && let Some(ts) = self.elapsed_timestamp
        {
            let rate = f64::from(self.playback_rate.unwrap_or(1.0));
            if rate.is_finite() && rate != 0.0 {
                pos += (now_unix_secs - ts) * rate;
            }
        }
        if !pos.is_finite() {
            return None;
        }
        let mut clamped = pos.max(0.0);
        if let Some(dur) = self.duration_secs
            && dur.is_finite()
            && dur > 0.0
        {
            clamped = clamped.min(dur);
        }
        Some(clamped)
    }
}

/// Cover artwork bytes and dimensions fetched or pushed over MRP.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Artwork {
    pub data: Vec<u8>,
    pub mime_type: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

/// Volume control capability flags reported by MRP.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VolumeCapabilities {
    #[default]
    None,
    Relative,
    Absolute,
    Both,
}

impl VolumeCapabilities {
    fn from_mrp_enum(v: u64) -> Self {
        match v {
            1 => Self::Relative,
            2 => Self::Absolute,
            3 => Self::Both,
            _ => Self::None,
        }
    }

    pub fn supports_absolute(self) -> bool {
        matches!(self, Self::Absolute | Self::Both)
    }

    pub fn supports_relative(self) -> bool {
        matches!(self, Self::Relative | Self::Both)
    }
}

/// Volume availability and level reported over tunneled MRP.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MrpVolumeState {
    pub available: bool,
    pub capabilities: VolumeCapabilities,
    /// Current volume level (`0.0..=1.0`), when absolute volume is reported.
    pub volume: Option<f32>,
    /// Target output device UID (`clusterID` or `deviceUID`) for `SetVolumeMessage`.
    pub output_device_uid: Option<String>,
}

/// Summary of state changes produced by [`NowPlayingTracker::apply_message_detailed`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TrackerUpdate {
    pub now_playing_changed: bool,
    pub artwork_changed: bool,
    pub volume_changed: bool,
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

fn wrap_protocol_message_with_id(
    msg_type: u32,
    identifier: Option<&str>,
    ext_field: Option<(u32, &[u8])>,
) -> Vec<u8> {
    let mut out = Vec::with_capacity(96);
    write_u64_field(&mut out, 1, u64::from(msg_type));
    if let Some(id) = identifier {
        write_str_field(&mut out, 2, id);
    }
    write_u64_field(&mut out, 4, 0); // errorCode = NoError
    let uid = Uuid::new_v4().to_string().to_uppercase();
    write_str_field(&mut out, 85, &uid);
    if let Some((field, payload)) = ext_field {
        write_bytes_field(&mut out, field, payload);
    }
    out
}

fn wrap_protocol_message(msg_type: u32, ext_field: Option<(u32, &[u8])>) -> Vec<u8> {
    wrap_protocol_message_with_id(msg_type, None, ext_field)
}

/// Extract `ProtocolMessage.identifier` (field 2), used to match MRP request/response pairs.
pub fn extract_message_identifier(msg_bytes: &[u8]) -> Option<String> {
    let fields = parse_fields(msg_bytes).ok()?;
    for (num, val) in fields {
        if num == 2
            && let WireVal::Bytes(b) = val
        {
            let s = String::from_utf8_lossy(b).into_owned();
            if !s.is_empty() {
                return Some(s);
            }
        }
    }
    None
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
    let id = Uuid::new_v4().to_string().to_uppercase();
    wrap_protocol_message_with_id(MSG_DEVICE_INFO, Some(&id), Some((EXT_DEVICE_INFO, &inner)))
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

/// Encode `CLIENT_UPDATES_CONFIG_MESSAGE` subscribing to artwork, Now Playing,
/// volume, keyboard, and output device updates.
pub fn encode_client_updates_config() -> Vec<u8> {
    encode_client_updates_config_with(true)
}

/// Encode `CLIENT_UPDATES_CONFIG_MESSAGE` with explicit artwork subscription toggle.
pub fn encode_client_updates_config_with(artwork_updates: bool) -> Vec<u8> {
    let mut inner = Vec::new();
    write_bool_field(&mut inner, 1, artwork_updates); // artworkUpdates
    write_bool_field(&mut inner, 2, true); // nowPlayingUpdates
    write_bool_field(&mut inner, 3, true); // volumeUpdates
    write_bool_field(&mut inner, 4, true); // keyboardUpdates
    write_bool_field(&mut inner, 5, true); // outputDeviceUpdates
    wrap_protocol_message(
        MSG_CLIENT_UPDATES_CONFIG,
        Some((EXT_CLIENT_UPDATES_CONFIG, &inner)),
    )
}

/// Encode `PLAYBACK_QUEUE_REQUEST_MESSAGE` (type 32, ext 37) to request cover
/// artwork and metadata for the active queue item at `location`.
///
/// Returns `(request_identifier, wire_bytes)`. Pass `-1.0` for `width` or `height`
/// to preserve aspect ratio along that dimension.
pub fn encode_playback_queue_request(
    location: u32,
    width: f64,
    height: f64,
) -> Result<(String, Vec<u8>)> {
    if !width.is_finite() || !height.is_finite() {
        bail!("artwork dimensions must be finite (got {width}x{height})");
    }
    let identifier = Uuid::new_v4().to_string().to_uppercase();
    let mut inner = Vec::new();
    write_u64_field(&mut inner, 1, u64::from(location)); // location
    write_u64_field(&mut inner, 2, 1); // length
    write_bool_field(&mut inner, 3, true); // includeMetadata
    write_f64_field(&mut inner, 4, width); // artworkWidth
    write_f64_field(&mut inner, 5, height); // artworkHeight
    write_bool_field(&mut inner, 13, true); // returnContentItemAssetsInUserCompletion
    let msg = wrap_protocol_message_with_id(
        MSG_PLAYBACK_QUEUE_REQUEST,
        Some(&identifier),
        Some((EXT_PLAYBACK_QUEUE_REQUEST, &inner)),
    );
    Ok((identifier, msg))
}

/// Encode `SET_VOLUME_MESSAGE` (type 51, ext 55) for an MRP output device.
/// Rejects non-finite volume values and clamps to `0.0..=1.0`.
pub fn encode_set_volume(output_device_uid: &str, volume: f32) -> Result<Vec<u8>> {
    if !volume.is_finite() {
        bail!("MRP volume must be finite (got {volume})");
    }
    let clamped = volume.clamp(0.0, 1.0);
    let mut inner = Vec::new();
    write_f32_field(&mut inner, 1, clamped);
    write_str_field(&mut inner, 2, output_device_uid);
    Ok(wrap_protocol_message(
        MSG_SET_VOLUME,
        Some((EXT_SET_VOLUME, &inner)),
    ))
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
    playback_rate: Option<f32>,
    elapsed_timestamp: Option<f64>,
    artwork_available: Option<bool>,
    artwork_mime_type: Option<String>,
    artwork_url: Option<String>,
    artwork_identifier: Option<String>,
    content_identifier: Option<String>,
    artwork_width: Option<u32>,
    artwork_height: Option<u32>,
    series_name: Option<String>,
    season_number: Option<u32>,
    episode_number: Option<u32>,
}

#[derive(Debug, Default, Clone)]
struct ParsedContentItem {
    identifier: Option<String>,
    metadata: Option<ParsedMetadata>,
    artwork_data: Option<Vec<u8>>,
    artwork_width: Option<u32>,
    artwork_height: Option<u32>,
}

#[derive(Debug, Default, Clone)]
struct ParsedPlaybackQueue {
    location: u32,
    active_item: Option<ParsedContentItem>,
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
                (10, WireVal::Varint(v)) => {
                    if let Ok(n) = u32::try_from(v) {
                        meta.season_number = Some(n);
                    }
                }
                (11, WireVal::Varint(v)) => {
                    if let Ok(n) = u32::try_from(v) {
                        meta.episode_number = Some(n);
                    }
                }
                (14, WireVal::Fixed64(b)) => {
                    let v = f64::from_le_bytes(b);
                    if v.is_finite() && v > 0.0 {
                        meta.duration = Some(v);
                    }
                }
                (19, WireVal::Varint(v)) => {
                    meta.artwork_available = Some(v != 0);
                }
                (31, WireVal::Bytes(b)) => {
                    let s = String::from_utf8_lossy(b).into_owned();
                    if !s.is_empty() {
                        meta.artwork_mime_type = Some(s);
                    }
                }
                (35, WireVal::Fixed64(b)) => {
                    let v = f64::from_le_bytes(b);
                    if v.is_finite() && v >= 0.0 {
                        meta.elapsed = Some(v);
                    }
                }
                (39, WireVal::Fixed32(b)) => {
                    let v = f32::from_le_bytes(b);
                    if v.is_finite() {
                        meta.playback_rate = Some(v);
                    }
                }
                (44, WireVal::Bytes(b)) => {
                    let s = String::from_utf8_lossy(b).into_owned();
                    if !s.is_empty() {
                        meta.content_identifier = Some(s);
                    }
                }
                (63, WireVal::Bytes(b)) => {
                    let s = String::from_utf8_lossy(b).into_owned();
                    if !s.is_empty() {
                        meta.series_name = Some(s);
                    }
                }
                (70, WireVal::Bytes(b)) => {
                    let s = String::from_utf8_lossy(b).into_owned();
                    if !s.is_empty() {
                        meta.artwork_url = Some(s);
                    }
                }
                (74, WireVal::Fixed64(b)) => {
                    let cocoa = f64::from_le_bytes(b);
                    if cocoa.is_finite() && cocoa != 0.0 {
                        meta.elapsed_timestamp = Some(cocoa + APPLE_COCOA_EPOCH_OFFSET);
                    }
                }
                (77, WireVal::Varint(v)) => {
                    if let Ok(n) = u32::try_from(v)
                        && n > 0
                    {
                        meta.artwork_width = Some(n);
                    }
                }
                (78, WireVal::Varint(v)) => {
                    if let Ok(n) = u32::try_from(v)
                        && n > 0
                    {
                        meta.artwork_height = Some(n);
                    }
                }
                (80, WireVal::Bytes(b)) => {
                    let s = String::from_utf8_lossy(b).into_owned();
                    if !s.is_empty() {
                        meta.artwork_identifier = Some(s);
                    }
                }
                _ => {}
            }
        }
    }
    meta
}

fn parse_content_item(item_bytes: &[u8]) -> ParsedContentItem {
    let mut item = ParsedContentItem::default();
    if let Ok(ifields) = parse_fields(item_bytes) {
        for (inum, ival) in ifields {
            match (inum, ival) {
                (1, WireVal::Bytes(b)) => {
                    let s = String::from_utf8_lossy(b).into_owned();
                    if !s.is_empty() {
                        item.identifier = Some(s);
                    }
                }
                (2, WireVal::Bytes(mbytes)) => {
                    item.metadata = Some(parse_content_item_metadata(mbytes));
                }
                (3, WireVal::Bytes(ab)) if !ab.is_empty() => {
                    item.artwork_data = Some(ab.to_vec());
                }
                (13, WireVal::Varint(v)) => {
                    if let Ok(n) = u32::try_from(v)
                        && n > 0
                    {
                        item.artwork_width = Some(n);
                    }
                }
                (14, WireVal::Varint(v)) => {
                    if let Ok(n) = u32::try_from(v)
                        && n > 0
                    {
                        item.artwork_height = Some(n);
                    }
                }
                _ => {}
            }
        }
    }
    item
}

fn parse_playback_queue(queue_bytes: &[u8]) -> Option<ParsedPlaybackQueue> {
    let fields = parse_fields(queue_bytes).ok()?;
    let mut location = 0u32;
    let mut items = Vec::new();
    for (num, val) in fields {
        match (num, val) {
            (1, WireVal::Varint(v)) => {
                location = u32::try_from(v).unwrap_or(0);
            }
            (2, WireVal::Bytes(item_bytes)) => {
                items.push(parse_content_item(item_bytes));
            }
            _ => {}
        }
    }
    let idx = usize::try_from(location).unwrap_or(0);
    let active_item = items.get(idx).cloned().or_else(|| items.into_iter().next());
    Some(ParsedPlaybackQueue {
        location,
        active_item,
    })
}

/// Extract cover [`Artwork`] from an MRP `SET_STATE_MESSAGE` (such as a response
/// to `PLAYBACK_QUEUE_REQUEST_MESSAGE`) or `UPDATE_CONTENT_ITEM_ARTWORK_MESSAGE`.
pub fn parse_artwork_from_message(msg_bytes: &[u8]) -> Option<Artwork> {
    let fields = parse_fields(msg_bytes).ok()?;
    let mut msg_type = 0u32;
    for (num, val) in &fields {
        if *num == 1
            && let WireVal::Varint(v) = val
        {
            msg_type = *v as u32;
        }
    }

    match msg_type {
        MSG_SET_STATE => {
            for (num, val) in &fields {
                if *num == EXT_SET_STATE
                    && let WireVal::Bytes(ext) = val
                    && let Ok(ef) = parse_fields(ext)
                {
                    for (sf, sval) in ef {
                        if sf == 3
                            && let WireVal::Bytes(qb) = sval
                            && let Some(queue) = parse_playback_queue(qb)
                            && let Some(item) = queue.active_item
                            && let Some(data) = item.artwork_data
                        {
                            let mime_type = item
                                .metadata
                                .as_ref()
                                .and_then(|m| m.artwork_mime_type.clone());
                            let width = item
                                .artwork_width
                                .or_else(|| item.metadata.as_ref().and_then(|m| m.artwork_width));
                            let height = item
                                .artwork_height
                                .or_else(|| item.metadata.as_ref().and_then(|m| m.artwork_height));
                            return Some(Artwork {
                                data,
                                mime_type,
                                width,
                                height,
                            });
                        }
                    }
                }
            }
            None
        }
        MSG_UPDATE_CONTENT_ITEM_ARTWORK => {
            for (num, val) in &fields {
                if *num == EXT_UPDATE_CONTENT_ITEM_ARTWORK
                    && let WireVal::Bytes(ext) = val
                    && let Ok(ef) = parse_fields(ext)
                {
                    for (sf, sval) in ef {
                        if sf == 1
                            && let WireVal::Bytes(ib) = sval
                        {
                            let item = parse_content_item(ib);
                            if let Some(data) = item.artwork_data {
                                let mime_type = item
                                    .metadata
                                    .as_ref()
                                    .and_then(|m| m.artwork_mime_type.clone());
                                let width = item.artwork_width.or_else(|| {
                                    item.metadata.as_ref().and_then(|m| m.artwork_width)
                                });
                                let height = item.artwork_height.or_else(|| {
                                    item.metadata.as_ref().and_then(|m| m.artwork_height)
                                });
                                return Some(Artwork {
                                    data,
                                    mime_type,
                                    width,
                                    height,
                                });
                            }
                        }
                    }
                }
            }
            None
        }
        _ => None,
    }
}

fn parse_volume_availability(data: &[u8]) -> (Option<bool>, Option<VolumeCapabilities>) {
    let mut available = None;
    let mut capabilities = None;
    if let Ok(fields) = parse_fields(data) {
        for (num, val) in fields {
            match (num, val) {
                (1, WireVal::Varint(v)) => available = Some(v != 0),
                (2, WireVal::Varint(v)) => {
                    capabilities = Some(VolumeCapabilities::from_mrp_enum(v));
                }
                _ => {}
            }
        }
    }
    (available, capabilities)
}

#[derive(Debug, Default, Clone)]
struct ClientTrackState {
    now_playing: NowPlaying,
    queue_location: u32,
    artwork: Option<Artwork>,
}

fn clear_entry_media(entry: &mut ClientTrackState) {
    entry.now_playing.title = None;
    entry.now_playing.artist = None;
    entry.now_playing.album = None;
    entry.now_playing.duration_secs = None;
    entry.now_playing.elapsed_secs = None;
    entry.now_playing.playback_rate = None;
    entry.now_playing.elapsed_timestamp = None;
    entry.now_playing.artwork_available = false;
    entry.now_playing.artwork_id = None;
    entry.now_playing.artwork_mime_type = None;
    entry.now_playing.artwork_url = None;
    entry.now_playing.series_name = None;
    entry.now_playing.season_number = None;
    entry.now_playing.episode_number = None;
    entry.artwork = None;
}

fn apply_content_item(entry: &mut ClientTrackState, item: ParsedContentItem) {
    let prev_artwork_id = entry.now_playing.artwork_id.clone();
    let prev_title = entry.now_playing.title.clone();

    if let Some(m) = item.metadata {
        if m.title.is_some() {
            entry.now_playing.title = m.title;
        }
        if m.artist.is_some() {
            entry.now_playing.artist = m.artist;
        }
        if m.album.is_some() {
            entry.now_playing.album = m.album;
        }
        if m.duration.is_some() {
            entry.now_playing.duration_secs = m.duration;
        }
        if m.elapsed.is_some() {
            entry.now_playing.elapsed_secs = m.elapsed;
        }
        if m.playback_rate.is_some() {
            entry.now_playing.playback_rate = m.playback_rate;
        }
        if m.elapsed_timestamp.is_some() {
            entry.now_playing.elapsed_timestamp = m.elapsed_timestamp;
        }
        if let Some(avail) = m.artwork_available {
            entry.now_playing.artwork_available = avail;
        }
        if m.artwork_mime_type.is_some() {
            entry.now_playing.artwork_mime_type = m.artwork_mime_type;
        }
        if m.artwork_url.is_some() {
            entry.now_playing.artwork_url = m.artwork_url;
        }
        if m.series_name.is_some() {
            entry.now_playing.series_name = m.series_name;
        }
        if m.season_number.is_some() {
            entry.now_playing.season_number = m.season_number;
        }
        if m.episode_number.is_some() {
            entry.now_playing.episode_number = m.episode_number;
        }
        let next_art_id = m
            .artwork_identifier
            .or(m.content_identifier)
            .or(item.identifier);
        if next_art_id.is_some() {
            entry.now_playing.artwork_id = next_art_id;
        }
        if let Some(data) = item.artwork_data {
            entry.now_playing.artwork_available = true;
            entry.artwork = Some(Artwork {
                data,
                mime_type: entry.now_playing.artwork_mime_type.clone(),
                width: item.artwork_width.or(m.artwork_width),
                height: item.artwork_height.or(m.artwork_height),
            });
            return;
        }
    } else {
        if item.identifier.is_some() && entry.now_playing.artwork_id.is_none() {
            entry.now_playing.artwork_id = item.identifier;
        }
        if let Some(data) = item.artwork_data {
            entry.now_playing.artwork_available = true;
            entry.artwork = Some(Artwork {
                data,
                mime_type: entry.now_playing.artwork_mime_type.clone(),
                width: item.artwork_width,
                height: item.artwork_height,
            });
            return;
        }
    }

    // Clear stale artwork if the item changed without carrying new artwork bytes.
    let item_changed = (entry.now_playing.artwork_id != prev_artwork_id
        && entry.now_playing.artwork_id.is_some())
        || (entry.now_playing.title != prev_title && entry.now_playing.title.is_some());
    if item_changed {
        entry.artwork = None;
    }
}

/// Stateful MRP client/player tracker producing `NowPlaying`, `Artwork`, and
/// `MrpVolumeState` snapshots.
#[derive(Debug, Default)]
pub struct NowPlayingTracker {
    active_bundle: Option<String>,
    clients: HashMap<String, ClientTrackState>,
    volume: MrpVolumeState,
}

impl NowPlayingTracker {
    /// Apply a raw MRP `ProtocolMessage` and return `true` if `NowPlaying` changed.
    pub fn apply_message(&mut self, msg_bytes: &[u8]) -> bool {
        self.apply_message_detailed(msg_bytes).now_playing_changed
    }

    /// Apply a raw MRP `ProtocolMessage` and report which tracked states changed.
    pub fn apply_message_detailed(&mut self, msg_bytes: &[u8]) -> TrackerUpdate {
        let Ok(fields) = parse_fields(msg_bytes) else {
            return TrackerUpdate::default();
        };
        let mut msg_type = 0u32;
        for (num, val) in &fields {
            if *num == 1
                && let WireVal::Varint(v) = val
            {
                msg_type = *v as u32;
            }
        }

        let before_np = self.current();
        let before_art = self.artwork();
        let before_vol = self.volume.clone();

        match msg_type {
            MSG_DEVICE_INFO | MSG_DEVICE_INFO_UPDATE => {
                for (num, val) in &fields {
                    if *num == EXT_DEVICE_INFO
                        && let WireVal::Bytes(ext) = val
                        && let Ok(ef) = parse_fields(ext)
                    {
                        let mut unique_id = None;
                        let mut device_uid = None;
                        let mut cluster_id = None;
                        for (sf, sval) in ef {
                            if let WireVal::Bytes(b) = sval {
                                let s = String::from_utf8_lossy(b).into_owned();
                                if !s.is_empty() {
                                    match sf {
                                        1 => unique_id = Some(s),
                                        19 => device_uid = Some(s),
                                        35 => cluster_id = Some(s),
                                        _ => {}
                                    }
                                }
                            }
                        }
                        if let Some(uid) = cluster_id.or(device_uid).or(unique_id) {
                            self.volume.output_device_uid = Some(uid);
                        }
                    }
                }
            }
            MSG_VOLUME_CONTROL_AVAILABILITY => {
                for (num, val) in &fields {
                    if *num == EXT_VOLUME_CONTROL_AVAILABILITY
                        && let WireVal::Bytes(ext) = val
                    {
                        let (avail, caps) = parse_volume_availability(ext);
                        if let Some(a) = avail {
                            self.volume.available = a;
                        }
                        if let Some(c) = caps {
                            self.volume.capabilities = c;
                        }
                    }
                }
            }
            MSG_VOLUME_CONTROL_CAPABILITIES_DID_CHANGE => {
                for (num, val) in &fields {
                    if *num == EXT_VOLUME_CONTROL_CAPABILITIES_DID_CHANGE
                        && let WireVal::Bytes(ext) = val
                        && let Ok(ef) = parse_fields(ext)
                    {
                        let mut caps_bytes = None;
                        let mut output_uid = None;
                        for (sf, sval) in ef {
                            match (sf, sval) {
                                (1, WireVal::Bytes(b)) => caps_bytes = Some(b),
                                (4, WireVal::Bytes(b)) => {
                                    let s = String::from_utf8_lossy(b).into_owned();
                                    if !s.is_empty() {
                                        output_uid = Some(s);
                                    }
                                }
                                _ => {}
                            }
                        }
                        let matches_device = match (&self.volume.output_device_uid, &output_uid) {
                            (Some(known), Some(uid)) => known == uid,
                            _ => true,
                        };
                        if matches_device {
                            if self.volume.output_device_uid.is_none() && output_uid.is_some() {
                                self.volume.output_device_uid = output_uid;
                            }
                            if let Some(cb) = caps_bytes {
                                let (avail, caps) = parse_volume_availability(cb);
                                if let Some(a) = avail {
                                    self.volume.available = a;
                                }
                                if let Some(c) = caps {
                                    self.volume.capabilities = c;
                                }
                            }
                        }
                    }
                }
            }
            MSG_VOLUME_DID_CHANGE => {
                for (num, val) in &fields {
                    if *num == EXT_VOLUME_DID_CHANGE
                        && let WireVal::Bytes(ext) = val
                        && let Ok(ef) = parse_fields(ext)
                    {
                        let mut vol = None;
                        let mut output_uid = None;
                        for (sf, sval) in ef {
                            match (sf, sval) {
                                (1, WireVal::Fixed32(b)) => {
                                    let v = f32::from_le_bytes(b);
                                    if v.is_finite() {
                                        vol = Some(v.clamp(0.0, 1.0));
                                    }
                                }
                                (3, WireVal::Bytes(b)) => {
                                    let s = String::from_utf8_lossy(b).into_owned();
                                    if !s.is_empty() {
                                        output_uid = Some(s);
                                    }
                                }
                                _ => {}
                            }
                        }
                        let matches_device = match (&self.volume.output_device_uid, &output_uid) {
                            (Some(known), Some(uid)) => known == uid,
                            _ => true,
                        };
                        if matches_device && let Some(v) = vol {
                            self.volume.volume = Some(v);
                            if self.volume.output_device_uid.is_none() && output_uid.is_some() {
                                self.volume.output_device_uid = output_uid;
                            }
                        }
                    }
                }
            }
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
                                    entry.now_playing.app_id = Some(bid);
                                    if c.display_name.is_some() {
                                        entry.now_playing.app_name = c.display_name;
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
                                    entry.now_playing.app_id = Some(bid);
                                    if c.display_name.is_some() {
                                        entry.now_playing.app_name = c.display_name;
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
                                    entry.now_playing.app_id = Some(bid);
                                    if c.display_name.is_some() {
                                        entry.now_playing.app_name = c.display_name;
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
                        let mut queue = None;
                        for (sf, sval) in ef {
                            match (sf, sval) {
                                (3, WireVal::Bytes(qb)) => {
                                    queue = parse_playback_queue(qb);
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
                        let entry = self.clients.entry(key).or_default();
                        if let Some(bid) = bundle_id {
                            entry.now_playing.app_id = Some(bid);
                        }
                        if let Some(dn) = display_name {
                            entry.now_playing.app_name = Some(dn);
                        }
                        if let Some(st) = state {
                            entry.now_playing.state = st;
                        }
                        if let Some(q) = queue {
                            entry.queue_location = q.location;
                            if let Some(item) = q.active_item {
                                apply_content_item(entry, item);
                            } else {
                                clear_entry_media(entry);
                            }
                        } else if matches!(
                            state,
                            Some(PlaybackState::Stopped | PlaybackState::Idle)
                        ) {
                            clear_entry_media(entry);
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
                        let mut item = None;
                        for (sf, sval) in ef {
                            match (sf, sval) {
                                (1, WireVal::Bytes(ib)) => {
                                    item = Some(parse_content_item(ib));
                                }
                                (2, WireVal::Bytes(pp)) => {
                                    let (c, _) = parse_player_path(pp);
                                    bundle_id = c.bundle_id;
                                }
                                _ => {}
                            }
                        }
                        if let Some(it) = item {
                            let key = bundle_id
                                .or_else(|| self.active_bundle.clone())
                                .unwrap_or_else(|| "default".to_string());
                            let entry = self.clients.entry(key).or_default();
                            apply_content_item(entry, it);
                        }
                    }
                }
            }
            MSG_UPDATE_CONTENT_ITEM_ARTWORK => {
                for (num, val) in &fields {
                    if *num == EXT_UPDATE_CONTENT_ITEM_ARTWORK
                        && let WireVal::Bytes(ext) = val
                        && let Ok(ef) = parse_fields(ext)
                    {
                        let mut bundle_id = None;
                        let mut item = None;
                        for (sf, sval) in ef {
                            match (sf, sval) {
                                (1, WireVal::Bytes(ib)) => {
                                    item = Some(parse_content_item(ib));
                                }
                                (2, WireVal::Bytes(pp)) => {
                                    let (c, _) = parse_player_path(pp);
                                    bundle_id = c.bundle_id;
                                }
                                _ => {}
                            }
                        }
                        if let Some(it) = item {
                            let key = bundle_id
                                .or_else(|| self.active_bundle.clone())
                                .unwrap_or_else(|| "default".to_string());
                            let entry = self.clients.entry(key).or_default();
                            apply_content_item(entry, it);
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
                                entry.now_playing.state = PlaybackState::Idle;
                                clear_entry_media(entry);
                            }
                        }
                    }
                }
            }
            _ => {}
        }

        TrackerUpdate {
            now_playing_changed: self.current() != before_np,
            artwork_changed: self.artwork() != before_art,
            volume_changed: self.volume != before_vol,
        }
    }

    fn active_entry(&self) -> Option<&ClientTrackState> {
        if let Some(ref bid) = self.active_bundle
            && let Some(entry) = self.clients.get(bid)
        {
            return Some(entry);
        }
        self.clients
            .values()
            .find(|c| c.now_playing.state == PlaybackState::Playing)
    }

    pub fn current(&self) -> NowPlaying {
        self.active_entry()
            .map(|e| e.now_playing.clone())
            .unwrap_or_default()
    }

    /// Return the latest cached cover [`Artwork`] for the active player, if received.
    pub fn artwork(&self) -> Option<Artwork> {
        self.active_entry().and_then(|e| e.artwork.clone())
    }

    /// Return the active playback queue location index (for `PlaybackQueueRequestMessage`).
    pub fn active_queue_location(&self) -> u32 {
        self.active_entry().map_or(0, |e| e.queue_location)
    }

    /// Return the latest MRP volume availability and level state.
    pub fn volume(&self) -> MrpVolumeState {
        self.volume.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_and_decodes_mrp_set_state_now_playing() {
        // Build a synthetic SetStateMessage containing Playing + title + bundle ID + rate + timestamp + artwork.
        let mut meta = Vec::new();
        write_str_field(&mut meta, 1, "Severance S02E01");
        write_str_field(&mut meta, 7, "Apple TV+");
        write_u64_field(&mut meta, 10, 2); // seasonNumber
        write_u64_field(&mut meta, 11, 1); // episodeNumber
        write_f64_field(&mut meta, 14, 3200.0);
        write_bool_field(&mut meta, 19, true); // artworkAvailable
        write_str_field(&mut meta, 31, "image/jpeg");
        write_f64_field(&mut meta, 35, 120.0); // elapsedTime
        write_f32_field(&mut meta, 39, 1.0); // playbackRate
        write_str_field(&mut meta, 63, "Severance"); // seriesName
        write_f64_field(&mut meta, 74, 800_000_000.0); // Cocoa timestamp
        write_str_field(&mut meta, 80, "art-123"); // artworkIdentifier

        let mut item = Vec::new();
        write_str_field(&mut item, 1, "item-1");
        write_bytes_field(&mut item, 2, &meta);
        write_bytes_field(&mut item, 3, &[0xFF, 0xD8, 0xFF, 0xE0]);
        write_u64_field(&mut item, 13, 600);
        write_u64_field(&mut item, 14, 600);

        let mut queue = Vec::new();
        write_u64_field(&mut queue, 1, 0);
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
        let upd = tracker.apply_message_detailed(unframed[0]);
        assert!(upd.now_playing_changed);
        assert!(upd.artwork_changed);

        let np = tracker.current();
        assert_eq!(np.state, PlaybackState::Playing);
        assert_eq!(np.title.as_deref(), Some("Severance S02E01"));
        assert_eq!(np.app_id.as_deref(), Some("com.apple.TVWatchList"));
        assert_eq!(np.app_name.as_deref(), Some("Apple TV"));
        assert_eq!(np.duration_secs, Some(3200.0));
        assert_eq!(np.elapsed_secs, Some(120.0));
        assert_eq!(np.playback_rate, Some(1.0));
        assert_eq!(
            np.elapsed_timestamp,
            Some(800_000_000.0 + APPLE_COCOA_EPOCH_OFFSET)
        );
        assert_eq!(
            np.estimated_elapsed_secs(800_000_000.0 + APPLE_COCOA_EPOCH_OFFSET + 15.5),
            Some(135.5)
        );
        assert!(np.artwork_available);
        assert_eq!(np.artwork_id.as_deref(), Some("art-123"));
        assert_eq!(np.artwork_mime_type.as_deref(), Some("image/jpeg"));
        assert_eq!(np.series_name.as_deref(), Some("Severance"));
        assert_eq!(np.season_number, Some(2));
        assert_eq!(np.episode_number, Some(1));

        let art = tracker.artwork().unwrap();
        assert_eq!(art.data, vec![0xFF, 0xD8, 0xFF, 0xE0]);
        assert_eq!(art.mime_type.as_deref(), Some("image/jpeg"));
        assert_eq!(art.width, Some(600));
        assert_eq!(art.height, Some(600));
    }

    #[test]
    fn encodes_playback_queue_request_and_tracks_volume() {
        let (id, bytes) = encode_playback_queue_request(0, 600.0, 600.0).unwrap();
        assert_eq!(
            extract_message_identifier(&bytes).as_deref(),
            Some(id.as_str())
        );
        assert!(encode_playback_queue_request(0, f64::NAN, 600.0).is_err());
        assert!(encode_set_volume("dev-1", f32::INFINITY).is_err());

        let mut dev_info = Vec::new();
        write_str_field(&mut dev_info, 19, "UID-123");
        let dev_msg = wrap_protocol_message(MSG_DEVICE_INFO, Some((EXT_DEVICE_INFO, &dev_info)));

        let mut avail = Vec::new();
        write_bool_field(&mut avail, 1, true);
        write_u64_field(&mut avail, 2, 3); // Both
        let avail_msg = wrap_protocol_message(
            MSG_VOLUME_CONTROL_AVAILABILITY,
            Some((EXT_VOLUME_CONTROL_AVAILABILITY, &avail)),
        );

        let mut vol = Vec::new();
        write_f32_field(&mut vol, 1, 0.42);
        write_str_field(&mut vol, 3, "UID-123");
        let vol_msg =
            wrap_protocol_message(MSG_VOLUME_DID_CHANGE, Some((EXT_VOLUME_DID_CHANGE, &vol)));

        let mut tracker = NowPlayingTracker::default();
        assert!(tracker.apply_message_detailed(&dev_msg).volume_changed);
        assert!(tracker.apply_message_detailed(&avail_msg).volume_changed);
        assert!(tracker.apply_message_detailed(&vol_msg).volume_changed);

        let v = tracker.volume();
        assert!(v.available);
        assert_eq!(v.capabilities, VolumeCapabilities::Both);
        assert_eq!(v.output_device_uid.as_deref(), Some("UID-123"));
        assert!((v.volume.unwrap() - 0.42).abs() < 1e-6);
    }

    #[test]
    fn handles_artwork_update_and_clears_stale_artwork_on_track_change() {
        let mut tracker = NowPlayingTracker::default();

        // Track 1 arrives without inline artwork.
        let mut meta1 = Vec::new();
        write_str_field(&mut meta1, 1, "Track One");
        write_bool_field(&mut meta1, 19, true);
        write_str_field(&mut meta1, 31, "image/png");
        write_str_field(&mut meta1, 80, "art-1");
        let mut item1 = Vec::new();
        write_bytes_field(&mut item1, 2, &meta1);
        let mut queue1 = Vec::new();
        write_bytes_field(&mut queue1, 2, &item1);
        let mut set_state1 = Vec::new();
        write_bytes_field(&mut set_state1, 3, &queue1);
        write_u64_field(&mut set_state1, 6, 1);
        let msg1 = wrap_protocol_message(MSG_SET_STATE, Some((EXT_SET_STATE, &set_state1)));
        assert!(tracker.apply_message_detailed(&msg1).now_playing_changed);
        assert!(tracker.artwork().is_none());

        // Pushed artwork arrives via UPDATE_CONTENT_ITEM_ARTWORK_MESSAGE.
        let mut art_item = Vec::new();
        write_bytes_field(&mut art_item, 3, &[0x89, 0x50, 0x4E, 0x47]);
        write_u64_field(&mut art_item, 13, 512);
        write_u64_field(&mut art_item, 14, 512);
        let mut art_ext = Vec::new();
        write_bytes_field(&mut art_ext, 1, &art_item);
        let art_msg = wrap_protocol_message(
            MSG_UPDATE_CONTENT_ITEM_ARTWORK,
            Some((EXT_UPDATE_CONTENT_ITEM_ARTWORK, &art_ext)),
        );
        assert!(tracker.apply_message_detailed(&art_msg).artwork_changed);
        assert_eq!(
            tracker.artwork().unwrap().data,
            vec![0x89, 0x50, 0x4E, 0x47]
        );

        // Track 2 arrives with a new artwork_id and no artworkData -> clears stale artwork.
        let mut meta2 = Vec::new();
        write_str_field(&mut meta2, 1, "Track Two");
        write_str_field(&mut meta2, 80, "art-2");
        let mut item2 = Vec::new();
        write_bytes_field(&mut item2, 2, &meta2);
        let mut queue2 = Vec::new();
        write_bytes_field(&mut queue2, 2, &item2);
        let mut set_state2 = Vec::new();
        write_bytes_field(&mut set_state2, 3, &queue2);
        let msg2 = wrap_protocol_message(MSG_SET_STATE, Some((EXT_SET_STATE, &set_state2)));
        let upd2 = tracker.apply_message_detailed(&msg2);
        assert!(upd2.now_playing_changed);
        assert!(upd2.artwork_changed);
        assert!(tracker.artwork().is_none());
    }

    #[test]
    fn estimated_elapsed_secs_respects_state_rate_and_bounds() {
        let mut np = NowPlaying {
            state: PlaybackState::Playing,
            duration_secs: Some(100.0),
            elapsed_secs: Some(40.0),
            playback_rate: Some(1.0),
            elapsed_timestamp: Some(1_700_000_000.0),
            ..Default::default()
        };
        assert_eq!(np.estimated_elapsed_secs(1_700_000_010.0), Some(50.0));
        assert_eq!(np.estimated_elapsed_secs(1_700_000_500.0), Some(100.0));
        assert_eq!(np.estimated_elapsed_secs(f64::NAN), None);

        np.state = PlaybackState::Paused;
        assert_eq!(np.estimated_elapsed_secs(1_700_000_050.0), Some(40.0));
    }

    #[test]
    fn stopped_state_clears_stale_metadata_and_artwork() {
        let mut tracker = NowPlayingTracker::default();

        let mut meta = Vec::new();
        write_str_field(&mut meta, 1, "Dismissed Video");
        let mut item = Vec::new();
        write_bytes_field(&mut item, 2, &meta);
        write_bytes_field(&mut item, 3, &[1, 2, 3]);
        let mut queue = Vec::new();
        write_bytes_field(&mut queue, 2, &item);
        let mut set_playing = Vec::new();
        write_bytes_field(&mut set_playing, 3, &queue);
        write_u64_field(&mut set_playing, 6, 1); // Playing
        let msg_playing = wrap_protocol_message(MSG_SET_STATE, Some((EXT_SET_STATE, &set_playing)));
        assert!(tracker.apply_message(&msg_playing));
        assert_eq!(tracker.current().title.as_deref(), Some("Dismissed Video"));
        assert!(tracker.artwork().is_some());

        let mut set_stopped = Vec::new();
        write_u64_field(&mut set_stopped, 6, 3); // Stopped
        let msg_stopped = wrap_protocol_message(MSG_SET_STATE, Some((EXT_SET_STATE, &set_stopped)));
        let upd = tracker.apply_message_detailed(&msg_stopped);
        assert!(upd.now_playing_changed);
        assert!(upd.artwork_changed);
        assert_eq!(tracker.current().state, PlaybackState::Stopped);
        assert!(tracker.current().title.is_none());
        assert!(tracker.artwork().is_none());
    }
}
