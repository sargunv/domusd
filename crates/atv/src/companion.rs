//! Apple TV Companion Link protocol (`_companion-link._tcp`):
//! HAP Pair-Setup (PIN), Pair-Verify, encrypted OPACK framing, remote HID
//! buttons, touchpad/swipe gestures, power state (`FetchAttentionState` +
//! `TVSystemStatus` push events), and app listing/launching.

use std::collections::HashMap;
use std::sync::Arc;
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

/// Async push events emitted by a live Companion Link session.
#[derive(Debug, Clone)]
pub enum CompanionEvent {
    PowerState(PowerState),
    Event { name: String },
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
/// power state, and app launching.
#[derive(Clone)]
pub struct CompanionClient {
    tx: mpsc::Sender<OutboundFrame>,
    events_tx: broadcast::Sender<CompanionEvent>,
    started_at: Instant,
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

        let (mut rd, mut wr) = stream.into_split();
        let out_cipher = Arc::new(Mutex::new(HapCipher::new_12byte_nonce(out_key, in_key)));
        let _ = cipher; // split into separate reader/writer ciphers sharing keys
        let in_cipher = HapCipher::new_12byte_nonce(out_key, in_key);
        let pending: Arc<Mutex<HashMap<u64, oneshot::Sender<Result<OpackValue>>>>> =
            Arc::new(Mutex::new(HashMap::new()));

        let pending_reader = pending.clone();
        let events_reader = events_bg.clone();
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
                            if name == "TVSystemStatus"
                                && let Some(st) = msg
                                    .get("_c")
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
            _task: Arc::new(Mutex::new(Some(writer_task))),
        };

        // 3. Companion Link session setup (exact tvOS 17–26 sequence)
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
                    ("_height", OpackValue::from(1000.0f64)),
                    ("_tFl", OpackValue::from(0u64)),
                    ("_width", OpackValue::from(1000.0f64)),
                ]),
            )
            .await;

        let local_sid: u32 = rand::rng().random();
        let _ = client
            .request(
                "_sessionStart",
                OpackValue::dict([
                    ("_srvT", OpackValue::from("com.apple.tvremoteservices")),
                    ("_sid", OpackValue::from(u64::from(local_sid))),
                ]),
            )
            .await;

        // Required on tvOS 17+ before FetchAttentionState responds.
        let _ = client
            .request(
                "TVRCSessionStart",
                OpackValue::dict([("ProtocolVersionKey", OpackValue::from("1.2"))]),
            )
            .await;

        let _ = client
            .send_event(
                "_interest",
                OpackValue::dict([(
                    "_regEvents",
                    OpackValue::Array(vec![
                        OpackValue::from("_iMC"),
                        OpackValue::from("TVSystemStatus"),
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

    /// Press and release a remote control HID button.
    pub async fn press_button(&self, button: RemoteButton) -> Result<()> {
        self.hid_command(true, button).await?;
        tokio::time::sleep(Duration::from_millis(30)).await;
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

    /// Send a touchpad gesture coordinate (`x`, `y` in `0..=1000`).
    pub async fn touch(&self, x: u16, y: u16, action: TouchAction) -> Result<()> {
        let ns = self.started_at.elapsed().as_nanos() as u64;
        self.send_event(
            "_hidT",
            OpackValue::dict([
                ("_ns", OpackValue::from(ns)),
                ("_tFg", OpackValue::from(1u64)),
                ("_cx", OpackValue::from(u64::from(x.min(1000)))),
                ("_tPh", OpackValue::from(action as u64)),
                ("_cy", OpackValue::from(u64::from(y.min(1000)))),
            ]),
        )
        .await
    }

    /// Send a Companion media control command (`Play`, `Pause`, `NextTrack`, `PreviousTrack`).
    pub async fn media_control(&self, cmd: MediaControlCommand) -> Result<()> {
        self.request(
            "_mcc",
            OpackValue::dict([("_mcc", OpackValue::from(cmd as u64))]),
        )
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
}
