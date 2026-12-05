//! Apple TV Companion Link protocol (`_companion-link._tcp`):
//! HAP Pair-Setup (PIN), Pair-Verify, encrypted OPACK framing, remote HID
//! buttons, touchpad/swipe gestures, power state (`FetchAttentionState` +
//! `TVSystemStatus` push events), and app listing/launching.

use std::collections::HashMap;
use std::ops::{BitAnd, BitOr};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use rand::RngExt;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::{Mutex, broadcast, mpsc, oneshot};
use tracing::{debug, info, warn};

use crate::hap::srp::{PairSetupState, PairVerifyState};
use crate::hap::tlv8::{check_tlv_error, read_tlv};
use crate::hap::{HapCipher, HapCredentials};
use crate::opack::{self, OpackValue};
use crate::rti::{self, TextInputSession};

const FRAME_PS_START: u8 = 3;
const FRAME_PS_NEXT: u8 = 4;
const FRAME_PV_START: u8 = 5;
const FRAME_PV_NEXT: u8 = 6;
const FRAME_U_OPACK: u8 = 7;
const FRAME_E_OPACK: u8 = 8;
const FRAME_P_OPACK: u8 = 9;

const MSG_EVENT: u64 = 1;
const MSG_REQUEST: u64 = 2;
const MSG_RESPONSE: u64 = 3;

const MAX_COMPANION_FRAME: usize = 16 * 1024 * 1024;
const TOUCHPAD_MAX_COORD: u16 = 1000;
const TOUCHPAD_STEP_MS: u64 = 16;

const INTEREST_EVENTS: &[&str] = &[
    "_iMC",
    "MediaControlStatus",
    "TVSystemStatus",
    "SystemStatus",
    "NowPlayingInfo",
    "SupportedActions",
    "PushSiriRemoteInfo",
];

/// Remote control HID buttons supported by Companion Link (`_hidC`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteButton {
    Up = 1,
    Down = 2,
    Left = 3,
    Right = 4,
    Menu = 5,
    Select = 6,
    Home = 7,
    VolumeUp = 8,
    VolumeDown = 9,
    Siri = 10,
    Screensaver = 11,
    Sleep = 12,
    Wake = 13,
    PlayPause = 14,
    ChannelIncrement = 15,
    ChannelDecrement = 16,
    Guide = 17,
    PageUp = 18,
    PageDown = 19,
}

impl RemoteButton {
    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "up" => Some(Self::Up),
            "down" => Some(Self::Down),
            "left" => Some(Self::Left),
            "right" => Some(Self::Right),
            "menu" | "back" => Some(Self::Menu),
            "select" | "ok" | "enter" => Some(Self::Select),
            "home" | "tv" => Some(Self::Home),
            "volume_up" | "vol_up" => Some(Self::VolumeUp),
            "volume_down" | "vol_down" => Some(Self::VolumeDown),
            "siri" => Some(Self::Siri),
            "screensaver" => Some(Self::Screensaver),
            "sleep" | "power_off" | "off" => Some(Self::Sleep),
            "wake" | "power_on" | "on" => Some(Self::Wake),
            "play_pause" | "play" | "pause" => Some(Self::PlayPause),
            "channel_up" => Some(Self::ChannelIncrement),
            "channel_down" => Some(Self::ChannelDecrement),
            "guide" => Some(Self::Guide),
            "page_up" => Some(Self::PageUp),
            "page_down" => Some(Self::PageDown),
            _ => None,
        }
    }
}

/// Companion Media Control commands (`_mcc`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u64)]
pub enum MediaControlCommand {
    Play = 1,
    Pause = 2,
    NextTrack = 3,
    PreviousTrack = 4,
    GetVolume = 5,
    SetVolume = 6,
    SkipBy = 7,
    FastForwardBegin = 8,
    FastForwardEnd = 9,
    RewindBegin = 10,
    RewindEnd = 11,
    GetCaptionSettings = 12,
    SetCaptionSettings = 13,
}

/// Bitflags reported by Companion `_iMC` (`_mcF`) indicating available media controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct MediaControlFlags(pub u64);

impl MediaControlFlags {
    pub const NO_CONTROLS: Self = Self(0x0000);
    pub const PLAY: Self = Self(0x0001);
    pub const PAUSE: Self = Self(0x0002);
    pub const NEXT_TRACK: Self = Self(0x0004);
    pub const PREVIOUS_TRACK: Self = Self(0x0008);
    pub const FAST_FORWARD: Self = Self(0x0010);
    pub const REWIND: Self = Self(0x0020);
    pub const VOLUME: Self = Self(0x0100);
    pub const SKIP_FORWARD: Self = Self(0x0200);
    pub const SKIP_BACKWARD: Self = Self(0x0400);

    pub const fn from_bits(bits: u64) -> Self {
        Self(bits)
    }

    pub const fn bits(self) -> u64 {
        self.0
    }

    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

impl From<u64> for MediaControlFlags {
    fn from(bits: u64) -> Self {
        Self(bits)
    }
}

impl BitOr for MediaControlFlags {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self::Output {
        Self(self.0 | rhs.0)
    }
}

impl BitAnd for MediaControlFlags {
    type Output = Self;

    fn bitand(self, rhs: Self) -> Self::Output {
        Self(self.0 & rhs.0)
    }
}

/// Touchpad phase for Companion `_hidT` events.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u64)]
pub enum TouchAction {
    Press = 1,
    Hold = 3,
    Release = 4,
    Click = 5,
}

/// Power / attention state reported by tvOS (`FetchAttentionState` / `TVSystemStatus`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PowerState {
    #[default]
    Unknown,
    Asleep,
    Screensaver,
    Awake,
    Idle,
}

impl PowerState {
    pub fn from_companion_state(v: u64) -> Self {
        match v {
            1 => Self::Asleep,
            2 => Self::Screensaver,
            3 => Self::Awake,
            4 => Self::Idle,
            _ => Self::Unknown,
        }
    }

    pub fn is_awake(self) -> bool {
        matches!(self, Self::Awake | Self::Screensaver | Self::Idle)
    }
}

/// Closed caption / subtitle preference values for Companion `MediaControlCommand` / `_mcc`.
///
/// Matches Apple `TVRCMediaEventsManager._captionSettingForButtonEvent:`:
/// `On = 2` (Always), `Off = 3` (Never), `Auto = 1`, `Best = 4`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[repr(u64)]
pub enum CaptionSetting {
    Auto = 1,
    On = 2,
    Off = 3,
    Best = 4,
}

impl CaptionSetting {
    pub fn from_raw(value: u64) -> Option<Self> {
        match value {
            1 => Some(Self::Auto),
            2 => Some(Self::On),
            3 => Some(Self::Off),
            4 => Some(Self::Best),
            _ => None,
        }
    }

    pub fn is_enabled(self) -> bool {
        matches!(self, Self::On | Self::Best)
    }
}

/// Installed launchable app on Apple TV (`FetchLaunchableApplicationsEvent`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppInfo {
    pub bundle_id: String,
    pub name: String,
    /// Optional raw app icon image bytes (`ImageKey`) returned when
    /// `IncludeAppMetadataKey = true` is supported by tvOS.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon_data: Option<Vec<u8>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_type: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_genre: Option<u64>,
}

/// User profile / account available on Apple TV (`FetchUserAccountsEvent`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserAccount {
    pub account_id: String,
    pub name: String,
}

/// Dynamic action capabilities reported by Companion `SupportedActions`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SupportedActions {
    pub guide_supported: bool,
}

/// Companion-native Now Playing snapshot decoded from `NowPlayingInfo` (`TVRCNowPlayingInfo`).
///
/// Works over Companion Link alone (even without AirPlay/MRP pairing) and also
/// reports live `captions_enabled` and `has_valid_caption_options`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct CompanionNowPlaying {
    pub identifier: Option<String>,
    pub playback_rate: Option<f64>,
    pub playback_state: Option<i64>,
    pub player_identifier: Option<String>,
    pub captions_enabled: Option<bool>,
    pub has_valid_caption_options: Option<bool>,
    pub image_data: Option<Vec<u8>>,
    pub image_data_is_placeholder: bool,
    pub title: Option<String>,
    pub episode_title: Option<String>,
    pub genre: Option<String>,
    pub duration: Option<f64>,
    pub season_number: Option<u64>,
    pub episode_number: Option<u64>,
    pub rating_description: Option<String>,
    pub extended_description: Option<String>,
    pub bundle_id: Option<String>,
    pub canonical_id: Option<String>,
    pub is_apple_original: bool,
    pub image_url_template: Option<String>,
}

/// An item in the Apple TV "Up Next" / Continue Watching queue (`FetchUpNextInfoEvent`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct UpNextItem {
    pub identifier: String,
    pub title: String,
    pub show_title: Option<String>,
    /// Media kind string as reported by tvOS (e.g. `"Episode"`, `"Movie"`, `"Show"`, `"SportingEvent"`).
    pub kind: String,
    pub genre: Option<String>,
    pub season_number: Option<u64>,
    pub episode_number: Option<u64>,
    pub duration: Option<f64>,
    pub rating_description: Option<String>,
    pub description: Option<String>,
    pub reason: Option<String>,
    pub service: Option<String>,
    pub is_apple_original: bool,
    pub image_url_template: Option<String>,
    pub product_url: Option<String>,
    pub show_url: Option<String>,
    pub show_identifier: Option<String>,
    pub timestamp: Option<f64>,
}

impl UpNextItem {
    /// Numeric `TVRCMediaInfoKind` value expected by `PlayMediaEvent` (`KindKey`).
    pub fn play_kind_code(&self) -> u64 {
        match self.kind.as_str() {
            "Episode" => 1,
            "Movie" => 2,
            "Show" => 3,
            "SportingEvent" => 4,
            _ => 0,
        }
    }
}

/// Paginated response from `FetchUpNextInfoEvent`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct UpNextPage {
    pub items: Vec<UpNextItem>,
    pub pagination_token: Option<String>,
}

/// Physical Siri Remote metadata decoded from `FetchSiriRemoteInfo` / `PushSiriRemoteInfo`
/// (`TVRCSiriRemoteInfo`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SiriRemoteInfo {
    pub name: Option<String>,
    pub tv_name: Option<String>,
    pub tv_model: Option<String>,
    pub identifier: Option<String>,
    pub serial_number: Option<String>,
    pub firmware_version: Option<String>,
    pub supports_find_my: bool,
    pub connected: bool,
    pub bt_address: Option<Vec<u8>>,
}

/// Async push events emitted by a live Companion Link session.
#[derive(Debug, Clone)]
pub enum CompanionEvent {
    PowerState(PowerState),
    MediaControlFlags(MediaControlFlags),
    TextInputStarted(TextInputSession),
    TextInputUpdated(TextInputSession),
    TextInputStopped,
    /// Apple TV signaled Siri end-of-speech (`_siriEndpoint`) so the remote
    /// should stop capturing audio.
    SiriEndpoint,
    /// Companion-native Now Playing & captions update (`NowPlayingInfo`).
    NowPlayingUpdated(CompanionNowPlaying),
    /// Supported actions update (`SupportedActions`, e.g. Live TV Guide).
    SupportedActions(SupportedActions),
    /// Paired physical Siri Remote metadata update (`PushSiriRemoteInfo`).
    SiriRemoteInfoUpdated(SiriRemoteInfo),
    Event {
        name: String,
    },
    Disconnected(String),
}

// ---------------------------------------------------------------------------
// Low-level Companion framing (4-byte header + optional ChaCha20-Poly1305)
// ---------------------------------------------------------------------------

async fn write_companion_frame(
    stream: &mut TcpStream,
    cipher: &mut Option<HapCipher>,
    frame_type: u8,
    payload: &[u8],
) -> Result<()> {
    let wire_len = if cipher.is_some() && !payload.is_empty() {
        payload.len() + 16
    } else {
        payload.len()
    };
    let len_bytes = (wire_len as u32).to_be_bytes();
    let header = [frame_type, len_bytes[1], len_bytes[2], len_bytes[3]];

    let mut out = Vec::with_capacity(4 + wire_len);
    out.extend_from_slice(&header);
    if !payload.is_empty() {
        if let Some(c) = cipher.as_mut() {
            out.extend_from_slice(&c.encrypt(payload, &header)?);
        } else {
            out.extend_from_slice(payload);
        }
    }
    stream.write_all(&out).await?;
    Ok(())
}

async fn read_companion_frame(
    stream: &mut TcpStream,
    cipher: &mut Option<HapCipher>,
) -> Result<(u8, Vec<u8>)> {
    let mut header = [0u8; 4];
    stream.read_exact(&mut header).await?;
    let frame_type = header[0];
    let payload_len =
        usize::from(header[1]) << 16 | usize::from(header[2]) << 8 | usize::from(header[3]);
    if payload_len > MAX_COMPANION_FRAME {
        bail!("Companion frame too large ({payload_len} bytes)");
    }
    let mut payload = vec![0u8; payload_len];
    if payload_len > 0 {
        stream.read_exact(&mut payload).await?;
        if let Some(c) = cipher.as_mut() {
            payload = c.decrypt(&payload, &header)?;
        }
    }
    Ok((frame_type, payload))
}

fn extract_pairing_tlv(msg: &OpackValue) -> Result<Vec<u8>> {
    let pd = msg
        .get("_pd")
        .and_then(OpackValue::as_bytes)
        .ok_or_else(|| anyhow::anyhow!("Companion auth frame missing `_pd` bytes"))?;
    let tlv = read_tlv(pd)?;
    check_tlv_error(&tlv)?;
    Ok(pd.to_vec())
}

// ---------------------------------------------------------------------------
// Companion Pair-Setup (4-digit PIN displayed on Apple TV)
// ---------------------------------------------------------------------------

/// Interactive HAP Pair-Setup session for Companion Link.
pub struct CompanionPairing {
    stream: TcpStream,
    state: PairSetupState,
    m2_tlv: Vec<u8>,
}

impl CompanionPairing {
    /// Connect to Companion Link and trigger the 4-digit PIN overlay on the TV.
    pub async fn start(host: &str, port: u16) -> Result<Self> {
        let addr = format!("{host}:{port}");
        let mut stream = tokio::time::timeout(Duration::from_secs(5), TcpStream::connect(&addr))
            .await
            .with_context(|| format!("connecting to Companion at {addr} timed out"))?
            .with_context(|| format!("connecting to Companion at {addr}"))?;
        let _ = stream.set_nodelay(true);

        let state = PairSetupState::new();
        let m1_msg = OpackValue::dict([
            ("_pd", OpackValue::from(state.m1_tlv())),
            ("_pwTy", OpackValue::from(1u64)),
        ]);
        let mut none_cipher = None;
        write_companion_frame(
            &mut stream,
            &mut none_cipher,
            FRAME_PS_START,
            &opack::pack(&m1_msg),
        )
        .await?;

        let (ft, raw) = tokio::time::timeout(
            Duration::from_secs(10),
            read_companion_frame(&mut stream, &mut none_cipher),
        )
        .await
        .context("timed out waiting for Companion PS_Next (M2)")??;
        if ft != FRAME_PS_NEXT {
            bail!("expected Companion PS_Next (4), got frame type {ft}");
        }
        let (resp, _) = opack::unpack(&raw)?;
        let m2_tlv = extract_pairing_tlv(&resp)?;

        Ok(Self {
            stream,
            state,
            m2_tlv,
        })
    }

    /// Complete pairing using the 4-digit PIN shown on screen and return persistent `HapCredentials`.
    pub async fn finish(mut self, pin: &str, display_name: &str) -> Result<HapCredentials> {
        let mut none_cipher = None;
        let (m3_tlv, expected_m2) = self.state.process_m2_build_m3(&self.m2_tlv, pin)?;
        let m3_msg = OpackValue::dict([
            ("_pd", OpackValue::from(m3_tlv)),
            ("_pwTy", OpackValue::from(1u64)),
        ]);
        write_companion_frame(
            &mut self.stream,
            &mut none_cipher,
            FRAME_PS_NEXT,
            &opack::pack(&m3_msg),
        )
        .await?;

        let (_, raw_m4) = tokio::time::timeout(
            Duration::from_secs(10),
            read_companion_frame(&mut self.stream, &mut none_cipher),
        )
        .await
        .context("timed out waiting for Companion M4")??;
        let (resp_m4, _) = opack::unpack(&raw_m4)?;
        let m4_tlv = extract_pairing_tlv(&resp_m4)?;

        let m5_tlv = self
            .state
            .process_m4_build_m5(&m4_tlv, &expected_m2, Some(display_name))?;
        let m5_msg = OpackValue::dict([
            ("_pd", OpackValue::from(m5_tlv)),
            ("_pwTy", OpackValue::from(1u64)),
        ]);
        write_companion_frame(
            &mut self.stream,
            &mut none_cipher,
            FRAME_PS_NEXT,
            &opack::pack(&m5_msg),
        )
        .await?;

        let (_, raw_m6) = tokio::time::timeout(
            Duration::from_secs(10),
            read_companion_frame(&mut self.stream, &mut none_cipher),
        )
        .await
        .context("timed out waiting for Companion M6")??;
        let (resp_m6, _) = opack::unpack(&raw_m6)?;
        let m6_tlv = extract_pairing_tlv(&resp_m6)?;
        self.state.process_m6(&m6_tlv)
    }
}

// ---------------------------------------------------------------------------
// Live Companion Link Client
// ---------------------------------------------------------------------------

enum OutboundFrame {
    Request {
        identifier: String,
        content: OpackValue,
        reply: oneshot::Sender<Result<OpackValue>>,
    },
    Event {
        identifier: String,
        content: OpackValue,
    },
    Response {
        xid: u64,
        content: OpackValue,
    },
}

/// Live encrypted Companion Link client for remote buttons, touch/swipe,
/// RTI keyboard sessions, volume/media controls, power state, accounts, and
/// app launching.
#[derive(Clone)]
pub struct CompanionClient {
    tx: mpsc::Sender<OutboundFrame>,
    events_tx: broadcast::Sender<CompanionEvent>,
    started_at: Instant,
    text_input: Arc<StdMutex<Option<TextInputSession>>>,
    media_control_flags: Arc<StdMutex<MediaControlFlags>>,
    session_id: Arc<StdMutex<Option<u64>>>,
    _task: Arc<Mutex<Option<tokio::task::JoinHandle<()>>>>,
}

impl CompanionClient {
    /// Connect, perform HAP Pair-Verify, initialize the tvOS Companion session,
    /// and spawn the background frame multiplexer.
    pub async fn connect(
        host: &str,
        port: u16,
        creds: &HapCredentials,
        client_name: &str,
    ) -> Result<Self> {
        let addr = format!("{host}:{port}");
        let mut stream = tokio::time::timeout(Duration::from_secs(5), TcpStream::connect(&addr))
            .await
            .with_context(|| format!("connecting to Companion at {addr} timed out"))?
            .with_context(|| format!("connecting to Companion at {addr}"))?;
        let _ = stream.set_nodelay(true);

        // 1. HAP Pair-Verify (PV_Start -> PV_Next -> PV_Next -> PV_Next)
        let mut none_cipher = None;
        let mut pv = PairVerifyState::new();
        let pv1 = OpackValue::dict([
            ("_pd", OpackValue::from(pv.m1_tlv())),
            ("_auTy", OpackValue::from(4u64)),
        ]);
        write_companion_frame(
            &mut stream,
            &mut none_cipher,
            FRAME_PV_START,
            &opack::pack(&pv1),
        )
        .await?;

        let (ft2, raw2) = tokio::time::timeout(
            Duration::from_secs(5),
            read_companion_frame(&mut stream, &mut none_cipher),
        )
        .await
        .context("timed out waiting for Companion PV M2")??;
        if ft2 != FRAME_PV_NEXT {
            bail!("expected Companion PV_Next (6), got frame type {ft2}");
        }
        let (resp2, _) = opack::unpack(&raw2)?;
        let m2_tlv = extract_pairing_tlv(&resp2)?;

        let m3_tlv = pv.process_m2_build_m3(&m2_tlv, creds)?;
        let pv3 = OpackValue::dict([("_pd", OpackValue::from(m3_tlv))]);
        write_companion_frame(
            &mut stream,
            &mut none_cipher,
            FRAME_PV_NEXT,
            &opack::pack(&pv3),
        )
        .await?;

        let (_, raw4) = tokio::time::timeout(
            Duration::from_secs(5),
            read_companion_frame(&mut stream, &mut none_cipher),
        )
        .await
        .context("timed out waiting for Companion PV M4")??;
        let (resp4, _) = opack::unpack(&raw4)?;
        let _ = extract_pairing_tlv(&resp4)?;

        // 2. Enable 12-byte nonce ChaCha20-Poly1305 encryption
        let (out_key, in_key) =
            pv.derive_keys(b"", b"ClientEncrypt-main", b"ServerEncrypt-main")?;
        let cipher = HapCipher::new_12byte_nonce(out_key, in_key);

        let (tx, mut rx) = mpsc::channel::<OutboundFrame>(64);
        let (events_tx, _) = broadcast::channel(64);
        let events_bg = events_tx.clone();
        let text_input: Arc<StdMutex<Option<TextInputSession>>> = Arc::new(StdMutex::new(None));
        let media_control_flags: Arc<StdMutex<MediaControlFlags>> =
            Arc::new(StdMutex::new(MediaControlFlags::NO_CONTROLS));

        let (mut rd, mut wr) = stream.into_split();
        let out_cipher = Arc::new(Mutex::new(HapCipher::new_12byte_nonce(out_key, in_key)));
        let _ = cipher; // split into separate reader/writer ciphers sharing keys
        let in_cipher = HapCipher::new_12byte_nonce(out_key, in_key);
        let pending: Arc<Mutex<HashMap<u64, oneshot::Sender<Result<OpackValue>>>>> =
            Arc::new(Mutex::new(HashMap::new()));

        let pending_reader = pending.clone();
        let events_reader = events_bg.clone();
        let text_input_reader = text_input.clone();
        let mcf_reader = media_control_flags.clone();
        let tx_reader = tx.clone();
        let reader_task = tokio::spawn(async move {
            let mut in_cipher = in_cipher;
            let err_msg: String = loop {
                let mut hdr = [0u8; 4];
                if let Err(e) = rd.read_exact(&mut hdr).await {
                    break format!("read header: {e}");
                }
                let frame_type = hdr[0];
                let len =
                    usize::from(hdr[1]) << 16 | usize::from(hdr[2]) << 8 | usize::from(hdr[3]);
                if len > MAX_COMPANION_FRAME {
                    break format!("oversized Companion frame ({len} bytes)");
                }
                let mut buf = vec![0u8; len];
                if len > 0 {
                    if let Err(e) = rd.read_exact(&mut buf).await {
                        break format!("read body: {e}");
                    }
                    match in_cipher.decrypt(&buf, &hdr) {
                        Ok(plain) => buf = plain,
                        Err(e) => break format!("decrypt frame: {e}"),
                    }
                }
                if matches!(frame_type, FRAME_U_OPACK | FRAME_E_OPACK | FRAME_P_OPACK)
                    && let Ok((msg, _)) = opack::unpack(&buf)
                {
                    let msg_type = msg.get("_t").and_then(OpackValue::as_u64).unwrap_or(0);
                    match msg_type {
                        MSG_RESPONSE => {
                            if let Some(xid) = msg.get("_x").and_then(OpackValue::as_u64)
                                && let Some(waiter) = pending_reader.lock().await.remove(&xid)
                            {
                                if let Some(em) = msg.get("_em").and_then(OpackValue::as_str) {
                                    let _ = waiter.send(Err(anyhow::anyhow!(
                                        "Companion command error: {em}"
                                    )));
                                } else {
                                    let _ = waiter.send(Ok(msg));
                                }
                            }
                        }
                        MSG_REQUEST => {
                            let name = msg
                                .get("_i")
                                .and_then(OpackValue::as_str)
                                .unwrap_or_default()
                                .to_string();
                            debug!(request = %name, "Companion peer request received");
                            if name == "_siriEndpoint" {
                                let _ = events_reader.send(CompanionEvent::SiriEndpoint);
                            }
                            if let Some(xid) = msg.get("_x").and_then(OpackValue::as_u64) {
                                let _ = tx_reader.try_send(OutboundFrame::Response {
                                    xid,
                                    content: OpackValue::Dict(Vec::new()),
                                });
                            }
                        }
                        MSG_EVENT => {
                            let name = msg
                                .get("_i")
                                .and_then(OpackValue::as_str)
                                .unwrap_or_default()
                                .to_string();
                            debug!(event = %name, "Companion event received");
                            let content = msg.get("_c");
                            match name.as_str() {
                                "TVSystemStatus" | "SystemStatus" => {
                                    if let Some(st) = content
                                        .and_then(|c| c.get("state"))
                                        .and_then(OpackValue::as_u64)
                                    {
                                        let _ = events_reader.send(CompanionEvent::PowerState(
                                            PowerState::from_companion_state(st),
                                        ));
                                    } else {
                                        let _ = events_reader.send(CompanionEvent::Event { name });
                                    }
                                }
                                "_iMC" | "MediaControlStatus" => {
                                    let raw_flags = content.and_then(|c| {
                                        c.get("_mcF")
                                            .or_else(|| c.get("MediaControlFlags"))
                                            .and_then(OpackValue::as_u64)
                                    });
                                    if let Some(raw_flags) = raw_flags {
                                        let flags = MediaControlFlags::from_bits(raw_flags);
                                        *mcf_reader.lock().unwrap_or_else(|e| e.into_inner()) =
                                            flags;
                                        let _ = events_reader
                                            .send(CompanionEvent::MediaControlFlags(flags));
                                    } else {
                                        let _ = events_reader.send(CompanionEvent::Event { name });
                                    }
                                }
                                "NowPlayingInfo" => {
                                    if let Some(raw) = content
                                        .and_then(|c| c.get("NowPlayingInfoKey"))
                                        .and_then(OpackValue::as_bytes)
                                    {
                                        match decode_companion_now_playing(raw) {
                                            Ok(info) => {
                                                let _ = events_reader
                                                    .send(CompanionEvent::NowPlayingUpdated(info));
                                            }
                                            Err(err) => {
                                                debug!(error = %err, "failed to decode NowPlayingInfo");
                                            }
                                        }
                                    } else {
                                        let _ = events_reader.send(CompanionEvent::Event { name });
                                    }
                                }
                                "SupportedActions" => {
                                    let guide_supported = content
                                        .and_then(|c| c.get("GuideSupportedKey"))
                                        .map(|v| {
                                            v.as_bool()
                                                .or_else(|| v.as_u64().map(|n| n != 0))
                                                .unwrap_or(false)
                                        })
                                        .unwrap_or(false);
                                    let _ = events_reader.send(CompanionEvent::SupportedActions(
                                        SupportedActions { guide_supported },
                                    ));
                                }
                                "PushSiriRemoteInfo" => {
                                    if let Some(raw) = content
                                        .and_then(|c| c.get("SiriRemoteInfoKey"))
                                        .and_then(OpackValue::as_bytes)
                                    {
                                        match decode_siri_remote_info(raw) {
                                            Ok(info) => {
                                                let _ = events_reader.send(
                                                    CompanionEvent::SiriRemoteInfoUpdated(info),
                                                );
                                            }
                                            Err(err) => {
                                                debug!(error = %err, "failed to decode PushSiriRemoteInfo");
                                            }
                                        }
                                    } else {
                                        let _ = events_reader.send(CompanionEvent::Event { name });
                                    }
                                }
                                "_tiStarted" => {
                                    if let Some(ti_bytes) = content
                                        .and_then(|c| c.get("_tiD"))
                                        .and_then(OpackValue::as_bytes)
                                    {
                                        match rti::parse_rti_payload(ti_bytes) {
                                            Ok(payload) => {
                                                let session = {
                                                    let mut slot = text_input_reader
                                                        .lock()
                                                        .unwrap_or_else(|e| e.into_inner());
                                                    let merged = payload.merge_into(slot.as_ref());
                                                    if let Some(ref s) = merged {
                                                        *slot = Some(s.clone());
                                                    }
                                                    merged
                                                };
                                                if let Some(s) = session {
                                                    let _ = events_reader
                                                        .send(CompanionEvent::TextInputStarted(s));
                                                }
                                            }
                                            Err(err) => {
                                                debug!(error = %err, "failed to parse _tiStarted _tiD");
                                            }
                                        }
                                    } else {
                                        let _ = events_reader.send(CompanionEvent::Event { name });
                                    }
                                }
                                "_tiC" => {
                                    if let Some(ti_bytes) = content
                                        .and_then(|c| c.get("_tiD"))
                                        .and_then(OpackValue::as_bytes)
                                    {
                                        match rti::parse_rti_payload(ti_bytes) {
                                            Ok(payload) => {
                                                let session = {
                                                    let mut slot = text_input_reader
                                                        .lock()
                                                        .unwrap_or_else(|e| e.into_inner());
                                                    let merged = payload.merge_into(slot.as_ref());
                                                    if let Some(ref s) = merged {
                                                        *slot = Some(s.clone());
                                                    }
                                                    merged
                                                };
                                                if let Some(s) = session {
                                                    let _ = events_reader
                                                        .send(CompanionEvent::TextInputUpdated(s));
                                                }
                                            }
                                            Err(err) => {
                                                debug!(error = %err, "failed to parse _tiC _tiD");
                                            }
                                        }
                                    } else {
                                        let _ = events_reader.send(CompanionEvent::Event { name });
                                    }
                                }
                                "_tiStopped" => {
                                    *text_input_reader.lock().unwrap_or_else(|e| e.into_inner()) =
                                        None;
                                    let _ = events_reader.send(CompanionEvent::TextInputStopped);
                                }
                                "_siriEndpoint" => {
                                    let _ = events_reader.send(CompanionEvent::SiriEndpoint);
                                }
                                _ => {
                                    let _ = events_reader.send(CompanionEvent::Event { name });
                                }
                            }
                        }
                        _ => {}
                    }
                }
            };
            warn!(error = %err_msg, "Companion reader disconnected");
            let mut map = pending_reader.lock().await;
            for (_, waiter) in map.drain() {
                let _ = waiter.send(Err(anyhow::anyhow!("Companion disconnected: {err_msg}")));
            }
            let _ = events_reader.send(CompanionEvent::Disconnected(err_msg));
        });

        let pending_writer = pending.clone();
        let writer_task = tokio::spawn(async move {
            let mut xid: u64 = u64::from(rand::rng().random_range(1u16..=60000));
            while let Some(frame) = rx.recv().await {
                let (msg, pending_entry) = match frame {
                    OutboundFrame::Request {
                        identifier,
                        content,
                        reply,
                    } => {
                        let cur_xid = xid;
                        xid = xid.wrapping_add(1).max(1);
                        let msg = OpackValue::dict([
                            ("_i", OpackValue::from(identifier)),
                            ("_t", OpackValue::from(MSG_REQUEST)),
                            ("_c", content),
                            ("_x", OpackValue::from(cur_xid)),
                        ]);
                        (msg, Some((cur_xid, reply)))
                    }
                    OutboundFrame::Event {
                        identifier,
                        content,
                    } => {
                        let cur_xid = xid;
                        xid = xid.wrapping_add(1).max(1);
                        let msg = OpackValue::dict([
                            ("_i", OpackValue::from(identifier)),
                            ("_t", OpackValue::from(MSG_EVENT)),
                            ("_c", content),
                            ("_x", OpackValue::from(cur_xid)),
                        ]);
                        (msg, None)
                    }
                    OutboundFrame::Response {
                        xid: resp_xid,
                        content,
                    } => {
                        let msg = OpackValue::dict([
                            ("_t", OpackValue::from(MSG_RESPONSE)),
                            ("_c", content),
                            ("_x", OpackValue::from(resp_xid)),
                        ]);
                        (msg, None)
                    }
                };
                let raw = opack::pack(&msg);
                let wire_len = raw.len() + 16;
                let len_bytes = (wire_len as u32).to_be_bytes();
                let header = [FRAME_E_OPACK, len_bytes[1], len_bytes[2], len_bytes[3]];

                let registered_xid = if let Some((cur_xid, reply)) = pending_entry {
                    pending_writer.lock().await.insert(cur_xid, reply);
                    Some(cur_xid)
                } else {
                    None
                };

                let enc = {
                    let mut c = out_cipher.lock().await;
                    c.encrypt(&raw, &header)
                };
                let write_res = match enc {
                    Ok(ct) => {
                        let mut packet = Vec::with_capacity(4 + ct.len());
                        packet.extend_from_slice(&header);
                        packet.extend_from_slice(&ct);
                        wr.write_all(&packet).await.map_err(anyhow::Error::from)
                    }
                    Err(e) => Err(e),
                };
                if let Err(err) = write_res {
                    if let Some(cur_xid) = registered_xid
                        && let Some(waiter) = pending_writer.lock().await.remove(&cur_xid)
                    {
                        let _ = waiter.send(Err(err));
                    }
                    break;
                }
            }
            reader_task.abort();
        });

        let client = Self {
            tx,
            events_tx,
            started_at: Instant::now(),
            text_input,
            media_control_flags,
            session_id: Arc::new(StdMutex::new(None)),
            _task: Arc::new(Mutex::new(Some(writer_task))),
        };

        // 3. Companion Link session setup (exact tvOS 17–26+ sequence)
        let client_id = creds.client_id_str();
        let rp_id = client_id
            .replace('-', "")
            .chars()
            .take(12)
            .collect::<String>();
        client
            .request(
                "_systemInfo",
                OpackValue::dict([
                    ("_bf", OpackValue::from(0u64)),
                    ("_cf", OpackValue::from(512u64)),
                    ("_clFl", OpackValue::from(128u64)),
                    ("_i", OpackValue::from(rp_id)),
                    ("_idsID", OpackValue::from(creds.client_id.clone())),
                    ("_pubID", OpackValue::from("AA:BB:CC:DD:EE:FF")),
                    ("_sf", OpackValue::from(256u64)),
                    ("_sv", OpackValue::from("170.18")),
                    ("model", OpackValue::from("iPhone14,2")),
                    ("name", OpackValue::from(client_name)),
                ]),
            )
            .await
            .context("Companion _systemInfo failed")?;

        let _ = client
            .request(
                "_touchStart",
                OpackValue::dict([
                    ("_height", OpackValue::from(f64::from(TOUCHPAD_MAX_COORD))),
                    ("_tFl", OpackValue::from(0u64)),
                    ("_width", OpackValue::from(f64::from(TOUCHPAD_MAX_COORD))),
                ]),
            )
            .await;

        let local_sid: u32 = rand::rng().random();
        if let Ok(resp) = client
            .request(
                "_sessionStart",
                OpackValue::dict([
                    ("_srvT", OpackValue::from("com.apple.tvremoteservices")),
                    ("_sid", OpackValue::from(u64::from(local_sid))),
                ]),
            )
            .await
            && let Some(remote_sid) = resp
                .get("_c")
                .and_then(|c| c.get("_sid"))
                .and_then(OpackValue::as_u64)
        {
            let combined_sid = (remote_sid << 32) | u64::from(local_sid);
            *client.session_id.lock().unwrap_or_else(|e| e.into_inner()) = Some(combined_sid);
        }

        // Required on tvOS 17+ before FetchAttentionState responds.
        let _ = client
            .request(
                "TVRCSessionStart",
                OpackValue::dict([("ProtocolVersionKey", OpackValue::from("1.2"))]),
            )
            .await;

        // Subscribe to Remote Text Input sessions and parse any already-focused field.
        if let Ok(resp) = client
            .request("_tiStart", OpackValue::Dict(Vec::new()))
            .await
            && let Some(ti_bytes) = resp
                .get("_c")
                .and_then(|c| c.get("_tiD"))
                .and_then(OpackValue::as_bytes)
            && let Ok(session) = rti::parse_text_input_session(ti_bytes)
        {
            *client.text_input.lock().unwrap_or_else(|e| e.into_inner()) = Some(session.clone());
            let _ = client
                .events_tx
                .send(CompanionEvent::TextInputStarted(session));
        }

        let _ = client
            .send_event(
                "_interest",
                OpackValue::dict([(
                    "_regEvents",
                    OpackValue::Array(
                        INTEREST_EVENTS
                            .iter()
                            .copied()
                            .map(OpackValue::from)
                            .collect(),
                    ),
                )]),
            )
            .await;

        info!(host, port, "connected to Apple TV Companion Link");
        Ok(client)
    }

    pub fn subscribe(&self) -> broadcast::Receiver<CompanionEvent> {
        self.events_tx.subscribe()
    }

    /// Return the currently active RTI keyboard session, if a text field is focused.
    pub fn current_text_input(&self) -> Option<TextInputSession> {
        self.text_input
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Return the most recently observed Companion media control capability flags (`_iMC`).
    pub fn media_control_flags(&self) -> MediaControlFlags {
        *self
            .media_control_flags
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    /// Gracefully tear down the Companion session (`_interest`, `_sessionStop`,
    /// `_touchStop`, `_tiStop`) and stop the background I/O tasks.
    pub async fn disconnect(&self) -> Result<()> {
        let _ = self
            .send_event(
                "_interest",
                OpackValue::dict([(
                    "_deregEvents",
                    OpackValue::Array(
                        INTEREST_EVENTS
                            .iter()
                            .copied()
                            .map(OpackValue::from)
                            .collect(),
                    ),
                )]),
            )
            .await;

        let sid = *self.session_id.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(sid) = sid {
            let _ = self
                .request(
                    "_sessionStop",
                    OpackValue::dict([
                        ("_srvT", OpackValue::from("com.apple.tvremoteservices")),
                        ("_sid", OpackValue::from(sid)),
                    ]),
                )
                .await;
        }
        let _ = self
            .request(
                "_touchStop",
                OpackValue::dict([("_i", OpackValue::from(1u64))]),
            )
            .await;
        let _ = self.request("_tiStop", OpackValue::Dict(Vec::new())).await;

        if let Some(handle) = self._task.lock().await.take() {
            handle.abort();
        }
        Ok(())
    }

    async fn request(&self, identifier: &str, content: OpackValue) -> Result<OpackValue> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.tx
            .send(OutboundFrame::Request {
                identifier: identifier.to_string(),
                content,
                reply: reply_tx,
            })
            .await
            .map_err(|_| anyhow::anyhow!("Companion client disconnected"))?;
        tokio::time::timeout(Duration::from_secs(5), reply_rx)
            .await
            .with_context(|| format!("Companion request '{identifier}' timed out"))?
            .map_err(|_| anyhow::anyhow!("Companion dropped response for '{identifier}'"))?
    }

    async fn send_event(&self, identifier: &str, content: OpackValue) -> Result<()> {
        self.tx
            .send(OutboundFrame::Event {
                identifier: identifier.to_string(),
                content,
            })
            .await
            .map_err(|_| anyhow::anyhow!("Companion client disconnected"))
    }

    // -----------------------------------------------------------------------
    // Remote HID buttons & touchpad gestures
    // -----------------------------------------------------------------------

    /// Press and release a remote control HID button (30 ms hold).
    pub async fn press_button(&self, button: RemoteButton) -> Result<()> {
        self.press_button_with_duration(button, 30).await
    }

    /// Press a remote control HID button, hold it for `hold_ms`, and release it.
    pub async fn press_button_with_duration(
        &self,
        button: RemoteButton,
        hold_ms: u64,
    ) -> Result<()> {
        self.hid_command(true, button).await?;
        if hold_ms > 0 {
            tokio::time::sleep(Duration::from_millis(hold_ms)).await;
        }
        self.hid_command(false, button).await
    }

    /// Send an explicit HID button down (`true`) or up (`false`) command.
    pub async fn hid_command(&self, down: bool, button: RemoteButton) -> Result<()> {
        self.request(
            "_hidC",
            OpackValue::dict([
                ("_hBtS", OpackValue::from(if down { 1u64 } else { 2u64 })),
                ("_hidC", OpackValue::from(button as u64)),
            ]),
        )
        .await?;
        Ok(())
    }

    /// Send a touchpad gesture coordinate (`x`, `y` in `0..=1000`) using the
    /// client's monotonic clock for `_ns`.
    pub async fn touch(&self, x: u16, y: u16, action: TouchAction) -> Result<()> {
        let ns = self.started_at.elapsed().as_nanos() as u64;
        self.touch_at(x, y, action, ns).await
    }

    /// Send a touchpad gesture coordinate (`x`, `y` in `0..=1000`) with an
    /// explicit monotonic timestamp in nanoseconds (`_ns`), matching iOS
    /// `RPHIDTouchSession` so tvOS `rapportd` preserves exact inter-frame
    /// gesture timing even across async queues or network jitter.
    pub async fn touch_at(
        &self,
        x: u16,
        y: u16,
        action: TouchAction,
        timestamp_ns: u64,
    ) -> Result<()> {
        self.send_event("_hidT", touch_event_content(x, y, action, timestamp_ns))
            .await
    }

    /// Perform an interpolated touchpad swipe from `(start_x, start_y)` to
    /// `(end_x, end_y)` (clamped to `0..=1000`) over `duration_ms` milliseconds.
    pub async fn swipe(
        &self,
        start_x: u16,
        start_y: u16,
        end_x: u16,
        end_y: u16,
        duration_ms: u64,
    ) -> Result<()> {
        let sx = f64::from(start_x.min(TOUCHPAD_MAX_COORD));
        let sy = f64::from(start_y.min(TOUCHPAD_MAX_COORD));
        let ex = f64::from(end_x.min(TOUCHPAD_MAX_COORD));
        let ey = f64::from(end_y.min(TOUCHPAD_MAX_COORD));

        self.touch(sx as u16, sy as u16, TouchAction::Press).await?;

        if duration_ms > 0 {
            let steps = (duration_ms / TOUCHPAD_STEP_MS).max(1);
            let step_delay = Duration::from_millis(duration_ms / steps);
            for step in 1..steps {
                tokio::time::sleep(step_delay).await;
                let t = (step as f64) / (steps as f64);
                let cx = (sx + (ex - sx) * t).clamp(0.0, f64::from(TOUCHPAD_MAX_COORD)) as u16;
                let cy = (sy + (ey - sy) * t).clamp(0.0, f64::from(TOUCHPAD_MAX_COORD)) as u16;
                self.touch(cx, cy, TouchAction::Hold).await?;
            }
            tokio::time::sleep(step_delay).await;
        }

        self.touch(ex as u16, ey as u16, TouchAction::Release).await
    }

    /// Send a touchpad click (Select down/up + `TouchAction::Click`).
    pub async fn click(&self) -> Result<()> {
        self.hid_command(true, RemoteButton::Select).await?;
        tokio::time::sleep(Duration::from_millis(20)).await;
        self.hid_command(false, RemoteButton::Select).await?;
        self.touch(TOUCHPAD_MAX_COORD, TOUCHPAD_MAX_COORD, TouchAction::Click)
            .await
    }

    // -----------------------------------------------------------------------
    // Companion RTI Keyboard (`_tiStart`, `_tiStop`, `_tiC`)
    // -----------------------------------------------------------------------

    /// Resync the RTI keyboard session (`_tiStop` + `_tiStart`) and return the
    /// current [`TextInputSession`], if a text field is focused on the Apple TV.
    pub async fn text_input_refresh(&self) -> Result<Option<TextInputSession>> {
        let _ = self.request("_tiStop", OpackValue::Dict(Vec::new())).await;
        let resp = self
            .request("_tiStart", OpackValue::Dict(Vec::new()))
            .await?;

        let maybe_session = match resp
            .get("_c")
            .and_then(|c| c.get("_tiD"))
            .and_then(OpackValue::as_bytes)
        {
            Some(ti_bytes) => Some(rti::parse_text_input_session(ti_bytes)?),
            None => None,
        };

        let had_session = {
            let mut slot = self.text_input.lock().unwrap_or_else(|e| e.into_inner());
            let prev = slot.is_some();
            *slot = maybe_session.clone();
            prev
        };

        match (&maybe_session, had_session) {
            (Some(s), false) => {
                let _ = self
                    .events_tx
                    .send(CompanionEvent::TextInputStarted(s.clone()));
            }
            (Some(s), true) => {
                let _ = self
                    .events_tx
                    .send(CompanionEvent::TextInputUpdated(s.clone()));
            }
            (None, true) => {
                let _ = self.events_tx.send(CompanionEvent::TextInputStopped);
            }
            (None, false) => {}
        }

        Ok(maybe_session)
    }

    async fn active_rti_uuid(&self) -> Result<Vec<u8>> {
        if let Some(session) = self.current_text_input() {
            return Ok(session.session_uuid);
        }
        if let Some(session) = self.text_input_refresh().await? {
            return Ok(session.session_uuid);
        }
        bail!("no active Apple TV text input session")
    }

    async fn send_rti_operations(&self, rti_data: Vec<u8>) -> Result<()> {
        self.send_event(
            "_tiC",
            OpackValue::dict([
                ("_tiV", OpackValue::from(1u64)),
                ("_tiD", OpackValue::from(rti_data)),
            ]),
        )
        .await
    }

    /// Insert `text` into the currently focused Apple TV text field via RTI `_tiC`.
    pub async fn text_input_insert(&self, text: &str) -> Result<()> {
        if text.is_empty() {
            return Ok(());
        }
        let uuid = self.active_rti_uuid().await?;
        let payload = rti::encode_rti_insert(&uuid, text)?;
        self.send_rti_operations(payload).await?;
        if let Some(ref mut session) = *self.text_input.lock().unwrap_or_else(|e| e.into_inner()) {
            session.text.push_str(text);
        }
        Ok(())
    }

    /// Delete `count` characters backward in the currently focused Apple TV text field.
    pub async fn text_input_delete_backward(&self, count: usize) -> Result<()> {
        if count == 0 {
            return Ok(());
        }
        let uuid = self.active_rti_uuid().await?;
        let payload = rti::encode_rti_delete_backward(&uuid, count)?;
        self.send_rti_operations(payload).await?;
        if let Some(ref mut session) = *self.text_input.lock().unwrap_or_else(|e| e.into_inner()) {
            for _ in 0..count {
                if session.text.pop().is_none() {
                    break;
                }
            }
        }
        Ok(())
    }

    /// Clear all text in the currently focused Apple TV text field (`textToAssert = ""`).
    pub async fn text_input_clear(&self) -> Result<()> {
        let uuid = self.active_rti_uuid().await?;
        let payload = rti::encode_rti_clear(&uuid)?;
        self.send_rti_operations(payload).await?;
        if let Some(ref mut session) = *self.text_input.lock().unwrap_or_else(|e| e.into_inner()) {
            session.text.clear();
        }
        Ok(())
    }

    /// Replace the contents of the currently focused Apple TV text field with `text`.
    /// Resyncs the RTI session first (matching `pyatv`), clears existing text, and
    /// inserts `text` if non-empty.
    pub async fn text_input_set(&self, text: &str) -> Result<()> {
        let session = self
            .text_input_refresh()
            .await?
            .ok_or_else(|| anyhow::anyhow!("no active Apple TV text input session"))?;
        let clear_payload = rti::encode_rti_clear(&session.session_uuid)?;
        self.send_rti_operations(clear_payload).await?;
        if !text.is_empty() {
            let insert_payload = rti::encode_rti_insert(&session.session_uuid, text)?;
            self.send_rti_operations(insert_payload).await?;
        }
        if let Some(ref mut cached) = *self.text_input.lock().unwrap_or_else(|e| e.into_inner()) {
            cached.text = text.to_string();
        }
        Ok(())
    }

    /// Submit the currently focused Apple TV text field (inserts `"\n"` via RTI `_tiC`).
    pub async fn text_input_submit(&self) -> Result<()> {
        let uuid = self.active_rti_uuid().await?;
        let payload = rti::encode_rti_submit(&uuid)?;
        self.send_rti_operations(payload).await
    }

    // -----------------------------------------------------------------------
    // Media control, volume, captions, power, apps, and user accounts
    // -----------------------------------------------------------------------

    /// Send a Companion media control command (`_mcc`).
    pub async fn media_control(&self, cmd: MediaControlCommand) -> Result<()> {
        self.request(
            "_mcc",
            OpackValue::dict([("_mcc", OpackValue::from(cmd as u64))]),
        )
        .await?;
        Ok(())
    }

    /// Query the current volume level (`0.0..=1.0`) via Companion `_mcc` (`GetVolume`).
    pub async fn get_volume(&self) -> Result<f32> {
        let resp = self
            .request(
                "_mcc",
                OpackValue::dict([(
                    "_mcc",
                    OpackValue::from(MediaControlCommand::GetVolume as u64),
                )]),
            )
            .await?;
        let vol = resp
            .get("_c")
            .and_then(|c| c.get("_vol"))
            .and_then(OpackValue::as_f64)
            .ok_or_else(|| anyhow::anyhow!("Companion GetVolume response missing `_vol`"))?;
        if !vol.is_finite() {
            bail!("Companion GetVolume returned non-finite volume");
        }
        Ok((vol as f32).clamp(0.0, 1.0))
    }

    /// Set the volume level (`0.0..=1.0`) via Companion `_mcc` (`SetVolume`).
    /// Rejects non-finite (`NaN` / `±Inf`) values.
    pub async fn set_volume(&self, level: f32) -> Result<()> {
        if !level.is_finite() {
            bail!("volume level must be finite (got {level})");
        }
        let clamped = f64::from(level).clamp(0.0, 1.0);
        self.request(
            "_mcc",
            OpackValue::dict([
                (
                    "_mcc",
                    OpackValue::from(MediaControlCommand::SetVolume as u64),
                ),
                ("_vol", OpackValue::Float(clamped)),
            ]),
        )
        .await?;
        Ok(())
    }

    /// Skip playback forward (positive) or backward (negative) by `seconds` via
    /// Companion `_mcc` (`SkipBy`). Rejects non-finite values.
    pub async fn skip_by(&self, seconds: f64) -> Result<()> {
        if !seconds.is_finite() {
            bail!("skip interval must be finite (got {seconds})");
        }
        self.request(
            "_mcc",
            OpackValue::dict([
                ("_mcc", OpackValue::from(MediaControlCommand::SkipBy as u64)),
                ("_skpS", OpackValue::Float(seconds)),
            ]),
        )
        .await?;
        Ok(())
    }

    /// Query caption/subtitle settings via Companion `_mcc` (`GetCaptionSettings`).
    pub async fn get_caption_settings(&self) -> Result<OpackValue> {
        let resp = self
            .request(
                "_mcc",
                OpackValue::dict([(
                    "_mcc",
                    OpackValue::from(MediaControlCommand::GetCaptionSettings as u64),
                )]),
            )
            .await?;
        Ok(resp
            .get("_c")
            .cloned()
            .unwrap_or_else(|| OpackValue::Dict(Vec::new())))
    }

    /// Update caption/subtitle settings via Companion `_mcc` (`SetCaptionSettings`).
    /// `settings` must be an [`OpackValue::Dict`] of caption parameters.
    pub async fn set_caption_settings(&self, settings: OpackValue) -> Result<()> {
        let OpackValue::Dict(mut entries) = settings else {
            bail!("caption settings must be an OPACK dictionary");
        };
        entries.insert(
            0,
            (
                OpackValue::from("_mcc"),
                OpackValue::from(MediaControlCommand::SetCaptionSettings as u64),
            ),
        );
        self.request("_mcc", OpackValue::Dict(entries)).await?;
        Ok(())
    }

    /// Toggle closed captions/subtitles on modern tvOS (tvOS 17+) via
    /// Companion `ToggleCaptions` (`CaptionsEnabled = "YES" | "NO"`).
    pub async fn toggle_captions(&self, enabled: bool) -> Result<()> {
        self.request(
            "ToggleCaptions",
            OpackValue::dict([(
                "CaptionsEnabled",
                OpackValue::from(if enabled { "YES" } else { "NO" }),
            )]),
        )
        .await?;
        Ok(())
    }

    /// Query the active closed-caption setting via modern `MediaControlCommand`
    /// (`MediaControlCommand = 12` -> `MediaCaptionSetting`), falling back to
    /// legacy `_mcc` (`_mcs`) for older tvOS releases.
    pub async fn get_caption_setting(&self) -> Result<CaptionSetting> {
        let modern = self
            .request(
                "MediaControlCommand",
                OpackValue::dict([(
                    "MediaControlCommand",
                    OpackValue::from(MediaControlCommand::GetCaptionSettings as u64),
                )]),
            )
            .await;
        if let Ok(resp) = modern
            && let Some(raw) = resp
                .get("_c")
                .and_then(|c| c.get("MediaCaptionSetting"))
                .and_then(OpackValue::as_u64)
            && let Some(setting) = CaptionSetting::from_raw(raw)
        {
            return Ok(setting);
        }

        let legacy = self.get_caption_settings().await?;
        let raw = legacy
            .get("_mcs")
            .or_else(|| legacy.get("MediaCaptionSetting"))
            .and_then(OpackValue::as_u64)
            .ok_or_else(|| anyhow::anyhow!("Companion caption query missing setting value"))?;
        CaptionSetting::from_raw(raw)
            .ok_or_else(|| anyhow::anyhow!("unknown Companion caption setting value: {raw}"))
    }

    /// Update the closed-caption setting via modern `MediaControlCommand`
    /// (`MediaControlCommand = 13`, `MediaCaptionSetting`), falling back to
    /// legacy `_mcc` (`_mcs`) if unsupported.
    pub async fn set_caption_setting(&self, setting: CaptionSetting) -> Result<()> {
        let modern = self
            .request(
                "MediaControlCommand",
                OpackValue::dict([
                    (
                        "MediaControlCommand",
                        OpackValue::from(MediaControlCommand::SetCaptionSettings as u64),
                    ),
                    ("MediaCaptionSetting", OpackValue::from(setting as u64)),
                ]),
            )
            .await;
        if modern.is_ok() {
            return Ok(());
        }
        self.set_caption_settings(OpackValue::dict([(
            "_mcs",
            OpackValue::from(setting as u64),
        )]))
        .await
    }

    /// Toggle Apple TV's "Reduce Loud Sounds" audio setting via Companion
    /// `ToggleReduceLoudSounds` (`ReduceLoundSoundsEnabled = "YES" | "NO"` —
    /// preserving Apple's literal key spelling in `TVRemoteCore`).
    pub async fn toggle_reduce_loud_sounds(&self, enabled: bool) -> Result<()> {
        self.request(
            "ToggleReduceLoudSounds",
            reduce_loud_sounds_content(enabled),
        )
        .await?;
        Ok(())
    }

    /// Switch Apple TV's system appearance between Light (`true`) and Dark
    /// (`false`) via Companion `ToggleSystemAppearance` (`SystemAppearanceLight`).
    pub async fn toggle_system_appearance(&self, light: bool) -> Result<()> {
        self.request("ToggleSystemAppearance", system_appearance_content(light))
            .await?;
        Ok(())
    }

    /// Fetch the current Companion-native Now Playing snapshot
    /// (`FetchCurrentNowPlayingInfoEvent` -> `NowPlayingInfoKey`).
    pub async fn fetch_now_playing_info(&self) -> Result<Option<CompanionNowPlaying>> {
        let resp = self
            .request(
                "FetchCurrentNowPlayingInfoEvent",
                OpackValue::Dict(Vec::new()),
            )
            .await?;
        let Some(raw) = resp
            .get("_c")
            .and_then(|c| c.get("NowPlayingInfoKey"))
            .and_then(OpackValue::as_bytes)
        else {
            return Ok(None);
        };
        decode_companion_now_playing(raw).map(Some)
    }

    /// Fetch dynamic supported action capabilities (`FetchSupportedActionsEvent`,
    /// e.g. whether the current app supports Live TV Guide / channel controls).
    pub async fn fetch_supported_actions(&self) -> Result<SupportedActions> {
        let resp = self
            .request("FetchSupportedActionsEvent", OpackValue::Dict(Vec::new()))
            .await?;
        let guide_supported = resp
            .get("_c")
            .and_then(|c| c.get("GuideSupportedKey"))
            .map(|v| {
                v.as_bool()
                    .or_else(|| v.as_u64().map(|n| n != 0))
                    .unwrap_or(false)
            })
            .unwrap_or(false);
        Ok(SupportedActions { guide_supported })
    }

    /// Query modern media control capability flags (`FetchMediaControlStatus`).
    pub async fn fetch_media_control_status(&self) -> Result<MediaControlFlags> {
        let resp = self
            .request("FetchMediaControlStatus", OpackValue::Dict(Vec::new()))
            .await?;
        let raw = resp
            .get("_c")
            .and_then(|c| c.get("MediaControlFlags").or_else(|| c.get("_mcF")))
            .and_then(OpackValue::as_u64)
            .unwrap_or(0);
        let flags = MediaControlFlags::from_bits(raw);
        *self
            .media_control_flags
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = flags;
        Ok(flags)
    }

    /// Fetch the Apple TV "Up Next" / Continue Watching queue (`FetchUpNextInfoEvent`).
    pub async fn fetch_up_next(&self, pagination_token: Option<&str>) -> Result<UpNextPage> {
        let token_val = match pagination_token {
            Some(tok) if !tok.is_empty() => OpackValue::from(tok),
            _ => OpackValue::Null,
        };
        let resp = self
            .request(
                "FetchUpNextInfoEvent",
                OpackValue::dict([("PaginationTokenKey", token_val)]),
            )
            .await?;
        Ok(parse_up_next_page(resp.get("_c")))
    }

    /// Start playing an item on Apple TV (`PlayMediaEvent`), either by media
    /// `identifier` + `kind` (`TVRCMediaInfoKind`) or by deep-link `url`.
    pub async fn play_media(
        &self,
        identifier: Option<&str>,
        kind: Option<u64>,
        url: Option<&str>,
    ) -> Result<()> {
        let content = play_media_content(identifier, kind, url)?;
        self.request("PlayMediaEvent", content).await?;
        Ok(())
    }

    /// Mark an Up Next media item as watched (`MarkAsWatchedEvent`).
    pub async fn mark_as_watched(&self, media_identifier: &str) -> Result<()> {
        if media_identifier.is_empty() {
            bail!("media_identifier must not be empty");
        }
        self.request(
            "MarkAsWatchedEvent",
            OpackValue::dict([("IdentifierKey", OpackValue::from(media_identifier))]),
        )
        .await?;
        Ok(())
    }

    /// Add a media item to Apple TV Up Next (`AddToUpNextEvent`).
    pub async fn add_to_up_next(&self, media_identifier: &str) -> Result<()> {
        if media_identifier.is_empty() {
            bail!("media_identifier must not be empty");
        }
        self.request(
            "AddToUpNextEvent",
            OpackValue::dict([("IdentifierKey", OpackValue::from(media_identifier))]),
        )
        .await?;
        Ok(())
    }

    /// Remove a media item from Apple TV Up Next (`RemoveFromUpNextEvent`).
    pub async fn remove_from_up_next(&self, media_identifier: &str) -> Result<()> {
        if media_identifier.is_empty() {
            bail!("media_identifier must not be empty");
        }
        self.request(
            "RemoveFromUpNextEvent",
            OpackValue::dict([("IdentifierKey", OpackValue::from(media_identifier))]),
        )
        .await?;
        Ok(())
    }

    /// Fetch metadata for the paired physical Siri Remote (`FetchSiriRemoteInfo`).
    pub async fn fetch_siri_remote_info(&self) -> Result<Option<SiriRemoteInfo>> {
        let resp = self
            .request("FetchSiriRemoteInfo", OpackValue::Dict(Vec::new()))
            .await?;
        let Some(raw) = resp
            .get("_c")
            .and_then(|c| c.get("SiriRemoteInfoKey"))
            .and_then(OpackValue::as_bytes)
        else {
            return Ok(None);
        };
        decode_siri_remote_info(raw).map(Some)
    }

    /// Toggle Fast Find My BLE advertising on the paired Siri Remote (`ToggleFindingMode`).
    pub async fn toggle_finding_mode(&self, enabled: bool) -> Result<()> {
        self.request(
            "ToggleFindingMode",
            OpackValue::dict([(
                "FindingModeEnabledKey",
                OpackValue::from(if enabled { "YES" } else { "NO" }),
            )]),
        )
        .await?;
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Siri Push-to-Talk Audio Streaming (`_siriStart`, `_siA`, `_siriStop`)
    // -----------------------------------------------------------------------

    /// Begin a Companion Siri audio streaming session (`_siriStart`).
    /// Typically paired with `hid_command(true, RemoteButton::Siri)`.
    pub async fn siri_start(&self) -> Result<()> {
        self.request("_siriStart", OpackValue::Dict(Vec::new()))
            .await?;
        Ok(())
    }

    /// Stream one or more 16 kHz mono 20 ms Opus packets to Apple TV Siri
    /// (`_siA`), matching Apple `RPSiriSession`'s integer-keyed OPACK payload.
    ///
    /// - `opus_data`: raw concatenated Opus packet bytes.
    /// - `gain`: linear RMS amplitude (`0.0..=1.0`, must be finite).
    /// - `packet_sizes`: byte length of each Opus packet within `opus_data`.
    pub async fn siri_audio(
        &self,
        opus_data: Vec<u8>,
        gain: f32,
        packet_sizes: &[u32],
    ) -> Result<()> {
        let content = siri_audio_content(opus_data, gain, packet_sizes)?;
        self.send_event("_siA", content).await
    }

    /// End the active Companion Siri audio streaming session (`_siriStop`).
    /// Typically paired with `hid_command(false, RemoteButton::Siri)`.
    pub async fn siri_stop(&self) -> Result<()> {
        self.request("_siriStop", OpackValue::Dict(Vec::new()))
            .await?;
        Ok(())
    }

    /// Wake the Apple TV.
    pub async fn wake(&self) -> Result<()> {
        self.press_button(RemoteButton::Wake).await
    }

    /// Put the Apple TV to sleep.
    pub async fn sleep(&self) -> Result<()> {
        self.press_button(RemoteButton::Sleep).await
    }

    /// Query current tvOS attention / power state (`Awake`, `Asleep`, `Screensaver`).
    pub async fn power_state(&self) -> Result<PowerState> {
        let resp = self
            .request("FetchAttentionState", OpackValue::Dict(Vec::new()))
            .await?;
        let state = resp
            .get("_c")
            .and_then(|c| c.get("state"))
            .and_then(OpackValue::as_u64)
            .unwrap_or(0);
        Ok(PowerState::from_companion_state(state))
    }

    /// List launchable applications installed on the Apple TV, requesting rich
    /// metadata (`IncludeAppMetadataKey = true`) including native app icon bytes
    /// when supported by tvOS, with automatic fallback to `{bundleId: name}` maps.
    pub async fn app_list(&self) -> Result<Vec<AppInfo>> {
        let resp = match self
            .request(
                "FetchLaunchableApplicationsEvent",
                OpackValue::dict([("IncludeAppMetadataKey", OpackValue::Bool(true))]),
            )
            .await
        {
            Ok(resp) => resp,
            Err(_) => {
                self.request(
                    "FetchLaunchableApplicationsEvent",
                    OpackValue::Dict(Vec::new()),
                )
                .await?
            }
        };
        Ok(parse_app_list(resp.get("_c")))
    }

    /// Launch an app by bundle ID (e.g. `com.netflix.Netflix`) or URL scheme.
    pub async fn launch_app(&self, bundle_id_or_url: &str) -> Result<()> {
        let key = if bundle_id_or_url.contains("://") {
            "_urlS"
        } else {
            "_bundleID"
        };
        self.request(
            "_launchApp",
            OpackValue::dict([(key, OpackValue::from(bundle_id_or_url))]),
        )
        .await?;
        Ok(())
    }

    /// List user accounts / profiles available on the Apple TV.
    pub async fn account_list(&self) -> Result<Vec<UserAccount>> {
        let resp = self
            .request("FetchUserAccountsEvent", OpackValue::Dict(Vec::new()))
            .await?;
        let mut accounts = Vec::new();
        if let Some(map) = resp.get("_c").and_then(OpackValue::as_string_map) {
            for (account_id, name) in map {
                accounts.push(UserAccount { account_id, name });
            }
        }
        Ok(accounts)
    }

    /// Switch the active Apple TV user profile by `account_id`.
    pub async fn switch_account(&self, account_id: &str) -> Result<()> {
        self.request(
            "SwitchUserAccountEvent",
            OpackValue::dict([("SwitchAccountID", OpackValue::from(account_id))]),
        )
        .await?;
        Ok(())
    }
}

fn touch_event_content(x: u16, y: u16, action: TouchAction, timestamp_ns: u64) -> OpackValue {
    OpackValue::dict([
        ("_ns", OpackValue::from(timestamp_ns)),
        ("_tFg", OpackValue::from(1u64)),
        (
            "_cx",
            OpackValue::from(u64::from(x.min(TOUCHPAD_MAX_COORD))),
        ),
        ("_tPh", OpackValue::from(action as u64)),
        (
            "_cy",
            OpackValue::from(u64::from(y.min(TOUCHPAD_MAX_COORD))),
        ),
    ])
}

fn siri_audio_content(opus_data: Vec<u8>, gain: f32, packet_sizes: &[u32]) -> Result<OpackValue> {
    if !gain.is_finite() {
        bail!("Siri audio gain must be finite (got {gain})");
    }
    let mut descriptors = Vec::with_capacity(packet_sizes.len());
    let mut offset: u64 = 0;
    for &size in packet_sizes {
        descriptors.push(OpackValue::Dict(vec![
            (OpackValue::from(1u64), OpackValue::from(u64::from(size))),
            (OpackValue::from(2u64), OpackValue::from(offset)),
        ]));
        offset = offset
            .checked_add(u64::from(size))
            .ok_or_else(|| anyhow::anyhow!("Siri packet offset overflow"))?;
    }
    if offset > opus_data.len() as u64 {
        bail!(
            "Siri packet sizes sum ({offset}) exceeds opus_data length ({})",
            opus_data.len()
        );
    }
    Ok(OpackValue::Dict(vec![
        (OpackValue::from(3u64), OpackValue::Bytes(opus_data)),
        (
            OpackValue::from(4u64),
            OpackValue::Float(f64::from(gain.clamp(0.0, 1.0))),
        ),
        (OpackValue::from(5u64), OpackValue::Array(descriptors)),
    ]))
}

fn reduce_loud_sounds_content(enabled: bool) -> OpackValue {
    OpackValue::dict([(
        // Apple's literal key spelling in TVRemoteCore / TVRemoteIntentExtension.
        "ReduceLoundSoundsEnabled",
        OpackValue::from(if enabled { "YES" } else { "NO" }),
    )])
}

fn system_appearance_content(light: bool) -> OpackValue {
    OpackValue::dict([(
        "SystemAppearanceLight",
        OpackValue::from(if light { "YES" } else { "NO" }),
    )])
}

fn play_media_content(
    identifier: Option<&str>,
    kind: Option<u64>,
    url: Option<&str>,
) -> Result<OpackValue> {
    if let (Some(id), Some(k)) = (identifier.filter(|s| !s.is_empty()), kind) {
        return Ok(OpackValue::dict([
            ("IdentifierKey", OpackValue::from(id)),
            ("KindKey", OpackValue::from(k)),
        ]));
    }
    if let Some(u) = url.filter(|s| !s.is_empty()) {
        return Ok(OpackValue::dict([("TVRCURLKey", OpackValue::from(u))]));
    }
    bail!("PlayMediaEvent requires either (identifier + kind) or url")
}

fn parse_app_list(content: Option<&OpackValue>) -> Vec<AppInfo> {
    let Some(entries) = content.and_then(OpackValue::as_dict) else {
        return Vec::new();
    };
    let mut apps = Vec::with_capacity(entries.len());
    for (k, v) in entries {
        let Some(bundle_id) = k.as_str() else {
            continue;
        };
        if let Some(name) = v.as_str() {
            apps.push(AppInfo {
                bundle_id: bundle_id.to_string(),
                name: name.to_string(),
                icon_data: None,
                app_type: None,
                app_genre: None,
            });
        } else if v.as_dict().is_some() {
            let name = v
                .get("LocalizedAppName")
                .and_then(OpackValue::as_str)
                .unwrap_or(bundle_id)
                .to_string();
            let icon_data = v
                .get("ImageKey")
                .and_then(OpackValue::as_bytes)
                .filter(|b| !b.is_empty())
                .map(<[u8]>::to_vec);
            let app_type = v.get("ApplicationTypeKey").and_then(OpackValue::as_u64);
            let app_genre = v.get("ApplicationGenreKey").and_then(OpackValue::as_u64);
            apps.push(AppInfo {
                bundle_id: bundle_id.to_string(),
                name,
                icon_data,
                app_type,
                app_genre,
            });
        }
    }
    apps.sort_by_key(|a| a.name.to_lowercase());
    apps
}

fn extract_image_template_from_opack(dict: &OpackValue) -> Option<String> {
    let images = dict.get("images")?.as_dict()?;
    // Prefer 16:9 / coverArt / shelf artwork if available, otherwise take the first entry with `url`.
    let preferred = [
        "shelfImage",
        "coverArt16X9",
        "coverArt",
        "previewFrame",
        "keyframe",
    ];
    for key in preferred {
        if let Some(url) = dict
            .get("images")
            .and_then(|imgs| imgs.get(key))
            .and_then(|entry| entry.get("url"))
            .and_then(OpackValue::as_str)
            .filter(|s| !s.is_empty())
        {
            return Some(url.to_string());
        }
    }
    for (_, val) in images {
        if let Some(url) = val
            .get("url")
            .and_then(OpackValue::as_str)
            .filter(|s| !s.is_empty())
        {
            return Some(url.to_string());
        }
    }
    None
}

fn parse_up_next_item_opack(entry: &OpackValue) -> Option<UpNextItem> {
    let content = entry.get("content").unwrap_or(entry);
    let identifier = content.get("id").and_then(OpackValue::as_str)?.to_string();
    let title = content
        .get("title")
        .and_then(OpackValue::as_str)
        .unwrap_or(&identifier)
        .to_string();
    let kind = content
        .get("type")
        .and_then(OpackValue::as_str)
        .unwrap_or_default()
        .to_string();
    let genre = content
        .get("genres")
        .and_then(OpackValue::as_array)
        .and_then(|arr| arr.first())
        .and_then(|g| g.get("name"))
        .and_then(OpackValue::as_str)
        .map(str::to_string);
    let rating_description = content
        .get("rating")
        .and_then(|r| r.get("displayName"))
        .and_then(OpackValue::as_str)
        .map(str::to_string);
    let is_apple_original = entry
        .get("isAppleOriginal")
        .or_else(|| content.get("isAppleOriginal"))
        .and_then(|v| v.as_bool().or_else(|| v.as_u64().map(|n| n != 0)))
        .unwrap_or(false);

    Some(UpNextItem {
        identifier,
        title,
        show_title: content
            .get("showTitle")
            .and_then(OpackValue::as_str)
            .map(str::to_string),
        kind,
        genre,
        season_number: content.get("seasonNumber").and_then(OpackValue::as_u64),
        episode_number: content.get("episodeNumber").and_then(OpackValue::as_u64),
        duration: content.get("duration").and_then(OpackValue::as_f64),
        rating_description,
        description: content
            .get("description")
            .and_then(OpackValue::as_str)
            .map(str::to_string),
        reason: entry
            .get("localizedContext")
            .and_then(OpackValue::as_str)
            .map(str::to_string),
        service: entry
            .get("serviceName")
            .and_then(OpackValue::as_str)
            .map(str::to_string),
        is_apple_original,
        image_url_template: extract_image_template_from_opack(content),
        product_url: content
            .get("url")
            .and_then(OpackValue::as_str)
            .map(str::to_string),
        show_url: content
            .get("showUrl")
            .and_then(OpackValue::as_str)
            .map(str::to_string),
        show_identifier: content
            .get("showId")
            .and_then(OpackValue::as_str)
            .map(str::to_string),
        timestamp: entry.get("timestamp").and_then(OpackValue::as_f64),
    })
}

fn parse_up_next_page(content: Option<&OpackValue>) -> UpNextPage {
    let Some(c) = content else {
        return UpNextPage::default();
    };
    let pagination_token = c
        .get("PaginationTokenKey")
        .and_then(OpackValue::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let mut items = Vec::new();
    if let Some(raw_items) = c.get("UpNextInfosKey").and_then(OpackValue::as_array) {
        for entry in raw_items {
            if let Some(item) = parse_up_next_item_opack(entry) {
                items.push(item);
            }
        }
    } else if let Some(raw_bytes) = c.get("UpNextInfosKey").and_then(OpackValue::as_bytes)
        && let Ok(archive) = rti::KeyedArchive::from_bytes(raw_bytes)
        && let Some(root) = archive.top("root")
    {
        // Support NSKeyedArchiver-encoded NSArray<TVRCUpNextInfo> if tvOS encodes it as binary plist.
        let archived_objs = root
            .as_dictionary()
            .and_then(|d| d.get("NS.objects"))
            .and_then(|v| archive.resolve(v))
            .and_then(plist::Value::as_array);
        if let Some(arr) = archived_objs {
            for entry in arr {
                let Some(up_next) = archive.resolve(entry) else {
                    continue;
                };
                let media = archive.get(up_next, "mediaInfo").unwrap_or(up_next);
                let Some(identifier) = archive
                    .get(media, "identifier")
                    .and_then(|v| archive.as_string(v))
                else {
                    continue;
                };
                let title = archive
                    .get(media, "title")
                    .and_then(|v| archive.as_string(v))
                    .unwrap_or_else(|| identifier.clone());
                let kind_code = archive
                    .get(media, "kind")
                    .and_then(|v| archive.as_u64(v))
                    .unwrap_or(0);
                let kind = match kind_code {
                    1 => "Episode",
                    2 => "Movie",
                    3 => "Show",
                    4 => "SportingEvent",
                    _ => "",
                }
                .to_string();
                items.push(UpNextItem {
                    identifier,
                    title,
                    show_title: archive
                        .get(media, "showTitle")
                        .and_then(|v| archive.as_string(v)),
                    kind,
                    genre: archive
                        .get(media, "genre")
                        .and_then(|v| archive.as_string(v)),
                    season_number: archive
                        .get(media, "seasonNumber")
                        .and_then(|v| archive.as_u64(v)),
                    episode_number: archive
                        .get(media, "episodeNumber")
                        .and_then(|v| archive.as_u64(v)),
                    duration: archive
                        .get(media, "duration")
                        .and_then(|v| archive.as_f64(v)),
                    rating_description: archive
                        .get(media, "ratingDescription")
                        .and_then(|v| archive.as_string(v)),
                    description: archive
                        .get(media, "extendedDescription")
                        .and_then(|v| archive.as_string(v)),
                    reason: archive
                        .get(up_next, "reason")
                        .and_then(|v| archive.as_string(v)),
                    service: archive
                        .get(up_next, "service")
                        .and_then(|v| archive.as_string(v)),
                    is_apple_original: archive
                        .get(up_next, "isAppleOriginal")
                        .or_else(|| archive.get(media, "isAppleOriginal"))
                        .and_then(|v| archive.as_bool(v))
                        .unwrap_or(false),
                    image_url_template: archive
                        .get(media, "imageURLTemplate")
                        .and_then(|v| archive.as_string(v)),
                    product_url: archive
                        .get(media, "productURL")
                        .and_then(|v| archive.as_string(v)),
                    show_url: archive
                        .get(media, "showURL")
                        .and_then(|v| archive.as_string(v)),
                    show_identifier: archive
                        .get(media, "showIdentifier")
                        .and_then(|v| archive.as_string(v)),
                    timestamp: archive
                        .get(up_next, "timestamp")
                        .and_then(|v| archive.as_f64(v)),
                });
            }
        }
    }

    UpNextPage {
        items,
        pagination_token,
    }
}

/// Decode a `TVRCNowPlayingInfo` `NSKeyedArchiver` binary plist payload from
/// Companion `NowPlayingInfo` / `FetchCurrentNowPlayingInfoEvent`.
pub fn decode_companion_now_playing(bytes: &[u8]) -> Result<CompanionNowPlaying> {
    let archive = rti::KeyedArchive::from_bytes(bytes)?;
    let root = archive
        .top("root")
        .ok_or_else(|| anyhow::anyhow!("TVRCNowPlayingInfo archive missing `$top.root`"))?;

    let metadata = archive.get(root, "metadata");
    Ok(CompanionNowPlaying {
        identifier: archive
            .get(root, "identifier")
            .and_then(|v| archive.as_string(v)),
        playback_rate: archive
            .get(root, "playbackRate")
            .and_then(|v| archive.as_f64(v)),
        playback_state: archive
            .get(root, "playbackState")
            .and_then(|v| archive.as_i64(v)),
        player_identifier: archive
            .get(root, "playerIdentifier")
            .and_then(|v| archive.as_string(v)),
        captions_enabled: archive
            .get(root, "captionsEnabled")
            .and_then(|v| archive.as_bool(v)),
        has_valid_caption_options: archive
            .get(root, "hasValidCaptionOptions")
            .and_then(|v| archive.as_bool(v)),
        image_data: archive
            .get(root, "imageData")
            .and_then(|v| archive.as_bytes(v))
            .filter(|b| !b.is_empty()),
        image_data_is_placeholder: archive
            .get(root, "imageDataIsPlaceholder")
            .and_then(|v| archive.as_bool(v))
            .unwrap_or(false),
        title: metadata
            .and_then(|m| archive.get(m, "title"))
            .and_then(|v| archive.as_string(v)),
        episode_title: metadata
            .and_then(|m| archive.get(m, "episodeTitle"))
            .and_then(|v| archive.as_string(v)),
        genre: metadata
            .and_then(|m| archive.get(m, "genre"))
            .and_then(|v| archive.as_string(v)),
        duration: metadata
            .and_then(|m| archive.get(m, "duration"))
            .and_then(|v| archive.as_f64(v)),
        season_number: metadata
            .and_then(|m| archive.get(m, "seasonNumber"))
            .and_then(|v| archive.as_u64(v)),
        episode_number: metadata
            .and_then(|m| archive.get(m, "episodeNumber"))
            .and_then(|v| archive.as_u64(v)),
        rating_description: metadata
            .and_then(|m| archive.get(m, "ratingDescription"))
            .and_then(|v| archive.as_string(v)),
        extended_description: metadata
            .and_then(|m| archive.get(m, "extendedDescription"))
            .and_then(|v| archive.as_string(v)),
        bundle_id: metadata
            .and_then(|m| archive.get(m, "bundleID"))
            .and_then(|v| archive.as_string(v)),
        canonical_id: metadata
            .and_then(|m| archive.get(m, "canonicalID"))
            .and_then(|v| archive.as_string(v)),
        is_apple_original: metadata
            .and_then(|m| archive.get(m, "isAppleOriginal"))
            .and_then(|v| archive.as_bool(v))
            .unwrap_or(false),
        image_url_template: metadata
            .and_then(|m| archive.get(m, "imageURLTemplate"))
            .and_then(|v| archive.as_string(v)),
    })
}

/// Decode a `TVRCSiriRemoteInfo` `NSKeyedArchiver` binary plist payload from
/// Companion `FetchSiriRemoteInfo` / `PushSiriRemoteInfo`.
pub fn decode_siri_remote_info(bytes: &[u8]) -> Result<SiriRemoteInfo> {
    let archive = rti::KeyedArchive::from_bytes(bytes)?;
    let root = archive
        .top("root")
        .ok_or_else(|| anyhow::anyhow!("TVRCSiriRemoteInfo archive missing `$top.root`"))?;

    Ok(SiriRemoteInfo {
        name: archive.get(root, "name").and_then(|v| archive.as_string(v)),
        tv_name: archive
            .get(root, "tvName")
            .and_then(|v| archive.as_string(v)),
        tv_model: archive
            .get(root, "tvModel")
            .and_then(|v| archive.as_string(v)),
        identifier: archive
            .get(root, "identifier")
            .and_then(|v| archive.as_string(v)),
        serial_number: archive
            .get(root, "serialNumber")
            .and_then(|v| archive.as_string(v)),
        firmware_version: archive
            .get(root, "firmwareVersion")
            .and_then(|v| archive.as_string(v)),
        supports_find_my: archive
            .get(root, "supportsFindMy")
            .and_then(|v| archive.as_bool(v))
            .unwrap_or(false),
        connected: archive
            .get(root, "connected")
            .and_then(|v| archive.as_bool(v))
            .unwrap_or(false),
        bt_address: archive
            .get(root, "btAddressData")
            .and_then(|v| archive.as_bytes(v))
            .filter(|b| !b.is_empty()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_test_keyed_archive(objects: Vec<plist::Value>) -> Vec<u8> {
        let mut top = plist::Dictionary::new();
        top.insert("root".into(), plist::Value::Uid(plist::Uid::new(1)));
        let mut root = plist::Dictionary::new();
        root.insert(
            "$archiver".into(),
            plist::Value::String("NSKeyedArchiver".into()),
        );
        root.insert("$version".into(), plist::Value::Integer(100000.into()));
        root.insert("$top".into(), plist::Value::Dictionary(top));
        root.insert("$objects".into(), plist::Value::Array(objects));
        let mut out = Vec::new();
        plist::to_writer_binary(&mut out, &plist::Value::Dictionary(root)).unwrap();
        out
    }

    #[test]
    fn media_control_flags_bitops() {
        let flags =
            MediaControlFlags::PLAY | MediaControlFlags::VOLUME | MediaControlFlags::SKIP_FORWARD;
        assert!(flags.contains(MediaControlFlags::PLAY));
        assert!(flags.contains(MediaControlFlags::VOLUME));
        assert!(flags.contains(MediaControlFlags::SKIP_FORWARD));
        assert!(!flags.contains(MediaControlFlags::PAUSE));
        assert_eq!(flags.bits(), 0x0301);
        assert_eq!(
            (flags & MediaControlFlags::VOLUME).bits(),
            MediaControlFlags::VOLUME.bits()
        );
    }

    #[test]
    fn touch_event_content_clamps_and_roundtrips_opack() {
        let content = touch_event_content(1500, 420, TouchAction::Hold, 15_000_000_000);
        let packed = opack::pack(&content);
        let (unpacked, rest) = opack::unpack(&packed).unwrap();
        assert!(rest.is_empty());
        assert_eq!(
            unpacked.get("_ns").and_then(OpackValue::as_u64),
            Some(15_000_000_000)
        );
        assert_eq!(unpacked.get("_tFg").and_then(OpackValue::as_u64), Some(1));
        assert_eq!(unpacked.get("_cx").and_then(OpackValue::as_u64), Some(1000));
        assert_eq!(unpacked.get("_cy").and_then(OpackValue::as_u64), Some(420));
        assert_eq!(unpacked.get("_tPh").and_then(OpackValue::as_u64), Some(3));
    }

    #[test]
    fn siri_audio_content_encodes_integer_keys_and_validates() {
        let payload = siri_audio_content(vec![1, 2, 3, 4, 5], 0.42, &[3, 2]).unwrap();
        let packed = opack::pack(&payload);
        let (unpacked, rest) = opack::unpack(&packed).unwrap();
        assert!(rest.is_empty());
        assert_eq!(unpacked, payload);

        assert!(siri_audio_content(vec![1, 2], f32::NAN, &[2]).is_err());
        assert!(siri_audio_content(vec![1, 2], 0.5, &[3]).is_err());
    }

    #[test]
    fn parse_app_list_handles_rich_metadata_and_legacy_maps() {
        let rich = OpackValue::dict([
            (
                "com.netflix.Netflix",
                OpackValue::dict([
                    ("LocalizedAppName", OpackValue::from("Netflix")),
                    ("ImageKey", OpackValue::Bytes(vec![0x89, 0x50, 0x4E, 0x47])),
                    ("ApplicationTypeKey", OpackValue::from(1u64)),
                    ("ApplicationGenreKey", OpackValue::from(6016u64)),
                ]),
            ),
            ("com.apple.TVSettings", OpackValue::from("Settings")),
        ]);
        let apps = parse_app_list(Some(&rich));
        assert_eq!(apps.len(), 2);
        assert_eq!(apps[0].bundle_id, "com.netflix.Netflix");
        assert_eq!(apps[0].name, "Netflix");
        assert_eq!(
            apps[0].icon_data.as_deref(),
            Some(&[0x89, 0x50, 0x4E, 0x47][..])
        );
        assert_eq!(apps[0].app_type, Some(1));
        assert_eq!(apps[0].app_genre, Some(6016));
        assert_eq!(apps[1].bundle_id, "com.apple.TVSettings");
        assert_eq!(apps[1].name, "Settings");
        assert!(apps[1].icon_data.is_none());
    }

    #[test]
    fn decode_companion_now_playing_and_siri_remote_info() {
        let mut meta = plist::Dictionary::new();
        meta.insert("title".into(), plist::Value::Uid(plist::Uid::new(3)));
        meta.insert("episodeTitle".into(), plist::Value::Uid(plist::Uid::new(4)));
        meta.insert("duration".into(), plist::Value::Real(3600.0));
        meta.insert("seasonNumber".into(), plist::Value::Integer(2.into()));
        meta.insert("episodeNumber".into(), plist::Value::Integer(5.into()));
        meta.insert("isAppleOriginal".into(), plist::Value::Boolean(true));

        let mut np_root = plist::Dictionary::new();
        np_root.insert("playbackRate".into(), plist::Value::Real(1.0));
        np_root.insert("playbackState".into(), plist::Value::Integer(1.into()));
        np_root.insert("captionsEnabled".into(), plist::Value::Boolean(true));
        np_root.insert("hasValidCaptionOptions".into(), plist::Value::Boolean(true));
        np_root.insert("metadata".into(), plist::Value::Uid(plist::Uid::new(2)));

        let np_bytes = build_test_keyed_archive(vec![
            plist::Value::String("$null".into()),
            plist::Value::Dictionary(np_root),
            plist::Value::Dictionary(meta),
            plist::Value::String("Severance".into()),
            plist::Value::String("Trojan's Horse".into()),
        ]);
        let np = decode_companion_now_playing(&np_bytes).unwrap();
        assert_eq!(np.title.as_deref(), Some("Severance"));
        assert_eq!(np.episode_title.as_deref(), Some("Trojan's Horse"));
        assert_eq!(np.captions_enabled, Some(true));
        assert_eq!(np.has_valid_caption_options, Some(true));
        assert_eq!(np.season_number, Some(2));
        assert_eq!(np.episode_number, Some(5));
        assert!(np.is_apple_original);

        let mut remote_root = plist::Dictionary::new();
        remote_root.insert("name".into(), plist::Value::Uid(plist::Uid::new(2)));
        remote_root.insert(
            "firmwareVersion".into(),
            plist::Value::Uid(plist::Uid::new(3)),
        );
        remote_root.insert("supportsFindMy".into(), plist::Value::Boolean(true));
        remote_root.insert("connected".into(), plist::Value::Boolean(true));
        let remote_bytes = build_test_keyed_archive(vec![
            plist::Value::String("$null".into()),
            plist::Value::Dictionary(remote_root),
            plist::Value::String("Siri Remote".into()),
            plist::Value::String("0x0084".into()),
        ]);
        let info = decode_siri_remote_info(&remote_bytes).unwrap();
        assert_eq!(info.name.as_deref(), Some("Siri Remote"));
        assert_eq!(info.firmware_version.as_deref(), Some("0x0084"));
        assert!(info.supports_find_my);
        assert!(info.connected);
    }

    #[test]
    fn toggle_payloads_and_up_next_parsing() {
        assert_eq!(
            reduce_loud_sounds_content(true)
                .get("ReduceLoundSoundsEnabled")
                .and_then(OpackValue::as_str),
            Some("YES")
        );
        assert_eq!(
            system_appearance_content(false)
                .get("SystemAppearanceLight")
                .and_then(OpackValue::as_str),
            Some("NO")
        );
        assert!(play_media_content(None, None, None).is_err());
        assert_eq!(
            play_media_content(Some("umc.cmc.123"), Some(2), None)
                .unwrap()
                .get("KindKey")
                .and_then(OpackValue::as_u64),
            Some(2)
        );

        let page_raw = OpackValue::dict([
            ("PaginationTokenKey", OpackValue::from("next-page-2")),
            (
                "UpNextInfosKey",
                OpackValue::Array(vec![OpackValue::dict([
                    ("localizedContext", OpackValue::from("Continue Watching")),
                    (
                        "content",
                        OpackValue::dict([
                            ("id", OpackValue::from("umc.cmc.42")),
                            ("title", OpackValue::from("Pilot")),
                            ("showTitle", OpackValue::from("Silo")),
                            ("type", OpackValue::from("Episode")),
                            ("seasonNumber", OpackValue::from(1u64)),
                            ("episodeNumber", OpackValue::from(1u64)),
                            (
                                "images",
                                OpackValue::dict([(
                                    "coverArt16X9",
                                    OpackValue::dict([(
                                        "url",
                                        OpackValue::from("https://example.com/{w}x{h}.{f}"),
                                    )]),
                                )]),
                            ),
                        ]),
                    ),
                ])]),
            ),
        ]);
        let page = parse_up_next_page(Some(&page_raw));
        assert_eq!(page.pagination_token.as_deref(), Some("next-page-2"));
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].identifier, "umc.cmc.42");
        assert_eq!(page.items[0].show_title.as_deref(), Some("Silo"));
        assert_eq!(page.items[0].play_kind_code(), 1);
        assert_eq!(
            page.items[0].image_url_template.as_deref(),
            Some("https://example.com/{w}x{h}.{f}")
        );
    }
}
