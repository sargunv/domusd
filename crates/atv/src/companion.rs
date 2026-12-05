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

const MAX_COMPANION_FRAME: usize = 2 * 1024 * 1024;
const TOUCHPAD_MAX_COORD: u16 = 1000;
const TOUCHPAD_STEP_MS: u64 = 16;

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

/// Installed launchable app on Apple TV.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppInfo {
    pub bundle_id: String,
    pub name: String,
}

/// User profile / account available on Apple TV (`FetchUserAccountsEvent`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserAccount {
    pub account_id: String,
    pub name: String,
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
                                "_iMC" => {
                                    if let Some(raw_flags) = content
                                        .and_then(|c| c.get("_mcF"))
                                        .and_then(OpackValue::as_u64)
                                    {
                                        let flags = MediaControlFlags::from_bits(raw_flags);
                                        *mcf_reader.lock().unwrap_or_else(|e| e.into_inner()) =
                                            flags;
                                        let _ = events_reader
                                            .send(CompanionEvent::MediaControlFlags(flags));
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
                let (identifier, msg_type, content, maybe_reply) = match frame {
                    OutboundFrame::Request {
                        identifier,
                        content,
                        reply,
                    } => (identifier, MSG_REQUEST, content, Some(reply)),
                    OutboundFrame::Event {
                        identifier,
                        content,
                    } => (identifier, MSG_EVENT, content, None),
                };
                let cur_xid = xid;
                xid = xid.wrapping_add(1).max(1);
                let msg = OpackValue::dict([
                    ("_i", OpackValue::from(identifier)),
                    ("_t", OpackValue::from(msg_type)),
                    ("_c", content),
                    ("_x", OpackValue::from(cur_xid)),
                ]);
                let raw = opack::pack(&msg);
                let wire_len = raw.len() + 16;
                let len_bytes = (wire_len as u32).to_be_bytes();
                let header = [FRAME_E_OPACK, len_bytes[1], len_bytes[2], len_bytes[3]];

                if let Some(reply) = maybe_reply {
                    pending_writer.lock().await.insert(cur_xid, reply);
                }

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
                    if let Some(waiter) = pending_writer.lock().await.remove(&cur_xid) {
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
                    OpackValue::Array(vec![
                        OpackValue::from("_iMC"),
                        OpackValue::from("TVSystemStatus"),
                        OpackValue::from("SystemStatus"),
                    ]),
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
                    OpackValue::Array(vec![
                        OpackValue::from("_iMC"),
                        OpackValue::from("TVSystemStatus"),
                        OpackValue::from("SystemStatus"),
                    ]),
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

    /// List launchable applications installed on the Apple TV.
    pub async fn app_list(&self) -> Result<Vec<AppInfo>> {
        let resp = self
            .request(
                "FetchLaunchableApplicationsEvent",
                OpackValue::Dict(Vec::new()),
            )
            .await?;
        let mut apps = Vec::new();
        if let Some(map) = resp.get("_c").and_then(OpackValue::as_string_map) {
            for (bundle_id, name) in map {
                apps.push(AppInfo { bundle_id, name });
            }
        }
        Ok(apps)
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
