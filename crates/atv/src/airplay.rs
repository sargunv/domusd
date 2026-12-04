//! Apple TV AirPlay 2 + Tunneled MRP protocol (`_airplay._tcp`, TCP port 7000):
//! HAP Pair-Setup (PIN), Pair-Verify, encrypted RTSP control session,
//! EventChannel, DataStreamChannel, 2-second `/feedback` keepalive, live
//! `NowPlaying` tracking, and MRP playback commands.

use std::collections::HashMap;
use std::io::Cursor;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use plist::{Dictionary, Value as PlistValue};
use rand::{Rng, RngExt};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot, watch};
use tracing::{debug, info, warn};
use uuid::Uuid;

use crate::hap::srp::{PairSetupState, PairVerifyState};
use crate::hap::tlv8::{check_tlv_error, read_tlv};
use crate::hap::{HapCredentials, HapStream};
use crate::mrp::{self, Artwork, MrpCommand, MrpVolumeState, NowPlaying, NowPlayingTracker};

const AIRPLAY_PAIR_UA: &str = "AirPlay/320.20";
const AIRPLAY_RTSP_UA: &str = "AirPlay/550.10";
const BPLIST_CONTENT_TYPE: &str = "application/x-apple-binary-plist";
const FEEDBACK_INTERVAL: Duration = Duration::from_secs(2);
const DATA_HEADER_LEN: usize = 32;
const MAX_HTTP_BODY: usize = 4 * 1024 * 1024;
const MAX_DATA_FRAME: usize = 4 * 1024 * 1024;

// ---------------------------------------------------------------------------
// Minimal HTTP / RTSP codec over HapStream
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct WireMessage {
    first_line: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

impl WireMessage {
    fn status_code(&self) -> Result<u16> {
        let mut parts = self.first_line.split_whitespace();
        let _proto = parts.next();
        let code = parts
            .next()
            .ok_or_else(|| anyhow!("malformed HTTP/RTSP status line: {}", self.first_line))?;
        code.parse::<u16>()
            .with_context(|| format!("invalid HTTP/RTSP status code: {code}"))
    }

    fn header(&self, name: &str) -> Option<&str> {
        let lower = name.to_ascii_lowercase();
        self.headers.get(&lower).map(String::as_str)
    }
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

async fn read_wire_message(stream: &mut HapStream) -> Result<WireMessage> {
    let header_end = loop {
        if let Some(pos) = find_header_end(stream.buffer()) {
            break pos;
        }
        if stream.buffer().len() > 64 * 1024 {
            bail!("HTTP/RTSP header exceeded 64 KiB");
        }
        stream.read_more().await?;
    };

    let header_bytes = stream.drain_prefix(header_end + 4);
    let header_str = String::from_utf8_lossy(&header_bytes[..header_end]);
    let mut lines = header_str.split("\r\n");
    let first_line = lines.next().unwrap_or_default().to_string();
    let mut headers = HashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }

    let content_len: usize = headers
        .get("content-length")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(0);
    if content_len > MAX_HTTP_BODY {
        bail!("HTTP/RTSP body too large: {content_len}");
    }

    while stream.buffer().len() < content_len {
        stream.read_more().await?;
    }
    let body = if content_len > 0 {
        stream.drain_prefix(content_len)
    } else {
        Vec::new()
    };

    Ok(WireMessage {
        first_line,
        headers,
        body,
    })
}

async fn send_http_request(
    stream: &mut HapStream,
    method: &str,
    uri: &str,
    protocol: &str,
    headers: &[(&str, String)],
    body: &[u8],
) -> Result<WireMessage> {
    let mut req = format!("{method} {uri} {protocol}\r\n");
    for (k, v) in headers {
        req.push_str(k);
        req.push_str(": ");
        req.push_str(v);
        req.push_str("\r\n");
    }
    if !body.is_empty() {
        req.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    req.push_str("\r\n");

    let mut raw = req.into_bytes();
    raw.extend_from_slice(body);
    stream.write_all_encrypted(&raw).await?;
    read_wire_message(stream).await
}

fn encode_bplist(val: &PlistValue) -> Result<Vec<u8>> {
    let mut buf = Vec::new();
    val.to_writer_binary(&mut buf)
        .context("encoding AirPlay binary plist")?;
    Ok(buf)
}

fn decode_bplist(bytes: &[u8]) -> Result<PlistValue> {
    plist::from_reader(Cursor::new(bytes)).context("decoding AirPlay binary plist")
}

// ---------------------------------------------------------------------------
// AirPlay 2 HAP Pair-Setup (PIN on TV)
// ---------------------------------------------------------------------------

/// Active AirPlay 2 HAP Pair-Setup session waiting for the 4-digit TV PIN.
pub struct AirPlayPairing {
    stream: HapStream,
    state: PairSetupState,
    m2_body: Vec<u8>,
}

impl AirPlayPairing {
    /// Start AirPlay 2 Pair-Setup against `host:port` (typically port 7000).
    /// This causes the Apple TV to display a 4-digit pairing PIN on screen.
    pub async fn start(host: &str, port: u16) -> Result<Self> {
        let tcp = TcpStream::connect((host, port))
            .await
            .with_context(|| format!("connecting to AirPlay at {host}:{port}"))?;
        let _ = tcp.set_nodelay(true);
        let mut stream = HapStream::new(tcp);

        let pair_headers = vec![
            ("User-Agent", AIRPLAY_PAIR_UA.to_string()),
            ("Connection", "keep-alive".to_string()),
            ("X-Apple-HKP", "3".to_string()),
            ("Content-Type", "application/octet-stream".to_string()),
        ];

        // Trigger on-screen PIN display.
        let pin_resp = send_http_request(
            &mut stream,
            "POST",
            "/pair-pin-start",
            "HTTP/1.1",
            &pair_headers,
            &[],
        )
        .await?;
        if pin_resp.status_code()? != 200 {
            bail!(
                "AirPlay /pair-pin-start failed with HTTP {}",
                pin_resp.status_code()?
            );
        }

        // M1 -> M2
        let state = PairSetupState::new();
        let m1 = state.m1_tlv();
        let m2_resp = send_http_request(
            &mut stream,
            "POST",
            "/pair-setup",
            "HTTP/1.1",
            &pair_headers,
            &m1,
        )
        .await?;
        if m2_resp.status_code()? != 200 {
            bail!(
                "AirPlay /pair-setup M1 failed with HTTP {}",
                m2_resp.status_code()?
            );
        }
        let tlv = read_tlv(&m2_resp.body)?;
        check_tlv_error(&tlv)?;

        Ok(Self {
            stream,
            state,
            m2_body: m2_resp.body,
        })
    }

    /// Finish AirPlay 2 Pair-Setup with the 4-digit PIN shown on screen.
    pub async fn finish(mut self, pin: &str, display_name: Option<&str>) -> Result<HapCredentials> {
        let pair_headers = vec![
            ("User-Agent", AIRPLAY_PAIR_UA.to_string()),
            ("Connection", "keep-alive".to_string()),
            ("X-Apple-HKP", "3".to_string()),
            ("Content-Type", "application/octet-stream".to_string()),
        ];

        // M3 -> M4
        let (m3, expected_m2) = self.state.process_m2_build_m3(&self.m2_body, pin)?;
        let m4_resp = send_http_request(
            &mut self.stream,
            "POST",
            "/pair-setup",
            "HTTP/1.1",
            &pair_headers,
            &m3,
        )
        .await?;
        if m4_resp.status_code()? != 200 {
            bail!(
                "AirPlay /pair-setup M3 failed with HTTP {}",
                m4_resp.status_code()?
            );
        }

        // M5 -> M6
        let m5 = self
            .state
            .process_m4_build_m5(&m4_resp.body, &expected_m2, display_name)?;
        let m6_resp = send_http_request(
            &mut self.stream,
            "POST",
            "/pair-setup",
            "HTTP/1.1",
            &pair_headers,
            &m5,
        )
        .await?;
        if m6_resp.status_code()? != 200 {
            bail!(
                "AirPlay /pair-setup M5 failed with HTTP {}",
                m6_resp.status_code()?
            );
        }
        self.state.process_m6(&m6_resp.body)
    }
}

// ---------------------------------------------------------------------------
// AirPlay 2 RTSP session + EventChannel + DataStreamChannel (MRP tunnel)
// ---------------------------------------------------------------------------

struct RtspClient {
    stream: HapStream,
    cseq: u32,
    session_id: u32,
    dacp_id: String,
    active_remote: u32,
}

impl RtspClient {
    fn new(stream: HapStream) -> Self {
        let mut rng = rand::rng();
        let session_id: u32 = rng.random();
        let dacp_raw: u64 = rng.random();
        let active_remote: u32 = rng.random();
        Self {
            stream,
            cseq: 0,
            session_id,
            dacp_id: format!("{dacp_raw:016X}"),
            active_remote,
        }
    }

    fn uri(&self) -> String {
        format!("rtsp://{}/{}", self.stream.local_ip(), self.session_id)
    }

    fn peer_ip(&self) -> String {
        self.stream.peer_ip()
    }

    async fn exchange(
        &mut self,
        method: &str,
        uri: Option<&str>,
        bplist_body: Option<&PlistValue>,
    ) -> Result<WireMessage> {
        let cseq = self.cseq;
        self.cseq = self.cseq.wrapping_add(1);
        let target_uri = uri.map(str::to_string).unwrap_or_else(|| self.uri());

        let mut headers = vec![
            ("User-Agent", AIRPLAY_RTSP_UA.to_string()),
            ("CSeq", cseq.to_string()),
            ("DACP-ID", self.dacp_id.clone()),
            ("Active-Remote", self.active_remote.to_string()),
            ("Client-Instance", self.dacp_id.clone()),
        ];

        let body = if let Some(val) = bplist_body {
            headers.push(("Content-Type", BPLIST_CONTENT_TYPE.to_string()));
            encode_bplist(val)?
        } else {
            Vec::new()
        };

        let resp = send_http_request(
            &mut self.stream,
            method,
            &target_uri,
            "RTSP/1.0",
            &headers,
            &body,
        )
        .await?;
        let code = resp.status_code()?;
        if code != 200 {
            bail!("RTSP {method} {target_uri} failed with status {code}");
        }
        Ok(resp)
    }

    async fn setup_plist(&mut self, dict: Dictionary) -> Result<Dictionary> {
        let resp = self
            .exchange("SETUP", None, Some(&PlistValue::Dictionary(dict)))
            .await?;
        let val = decode_bplist(&resp.body)?;
        val.into_dictionary()
            .ok_or_else(|| anyhow!("RTSP SETUP response was not a plist dictionary"))
    }

    async fn record(&mut self) -> Result<()> {
        self.exchange("RECORD", None, None).await?;
        Ok(())
    }

    async fn feedback(&mut self) -> Result<()> {
        self.exchange("POST", Some("/feedback"), None).await?;
        Ok(())
    }
}

/// Encode a 32-byte big-endian AirPlay 2 DataStream frame (`DataHeader` + payload).
fn encode_data_frame(
    msg_type: &[u8; 12],
    command: &[u8; 4],
    seqno: u64,
    payload: &[u8],
) -> Vec<u8> {
    let total_size = (DATA_HEADER_LEN + payload.len()) as u32;
    let mut out = Vec::with_capacity(DATA_HEADER_LEN + payload.len());
    out.extend_from_slice(&total_size.to_be_bytes());
    out.extend_from_slice(msg_type);
    out.extend_from_slice(command);
    out.extend_from_slice(&seqno.to_be_bytes());
    out.extend_from_slice(&0u32.to_be_bytes());
    out.extend_from_slice(payload);
    out
}

fn encode_data_reply(seqno: u64) -> Vec<u8> {
    encode_data_frame(b"rply\0\0\0\0\0\0\0\0", b"\0\0\0\0", seqno, &[])
}

fn encode_mrp_data_frame(seqno: u64, mrp_msg: &[u8]) -> Result<Vec<u8>> {
    let framed = mrp::frame_mrp_messages(&[mrp_msg.to_vec()]);
    let mut params = Dictionary::new();
    params.insert("data".to_string(), PlistValue::Data(framed));
    let mut root = Dictionary::new();
    root.insert("params".to_string(), PlistValue::Dictionary(params));
    let payload = encode_bplist(&PlistValue::Dictionary(root))?;
    Ok(encode_data_frame(
        b"sync\0\0\0\0\0\0\0\0",
        b"comm",
        seqno,
        &payload,
    ))
}

#[derive(Debug)]
struct DataFrame {
    msg_type: [u8; 12],
    seqno: u64,
    payload: Vec<u8>,
}

async fn read_data_frame(stream: &mut HapStream) -> Result<DataFrame> {
    while stream.buffer().len() < DATA_HEADER_LEN {
        stream.read_more().await?;
    }
    let header = &stream.buffer()[..DATA_HEADER_LEN];
    let total_size = u32::from_be_bytes(header[0..4].try_into().unwrap()) as usize;
    if !(DATA_HEADER_LEN..=MAX_DATA_FRAME).contains(&total_size) {
        bail!("invalid AirPlay DataStream frame size: {total_size}");
    }
    while stream.buffer().len() < total_size {
        stream.read_more().await?;
    }
    let frame = stream.drain_prefix(total_size);
    let mut msg_type = [0u8; 12];
    msg_type.copy_from_slice(&frame[4..16]);
    let seqno = u64::from_be_bytes(frame[20..28].try_into().unwrap());
    let payload = frame[DATA_HEADER_LEN..].to_vec();
    Ok(DataFrame {
        msg_type,
        seqno,
        payload,
    })
}

enum OutboundMrp {
    Send(Vec<u8>),
    Request {
        identifier: String,
        bytes: Vec<u8>,
        reply: oneshot::Sender<Result<Vec<u8>>>,
    },
}

/// Active AirPlay 2 + Tunneled MRP client.
///
/// Maintains the RTSP `/feedback` keepalive, the EventChannel responder, and the
/// encrypted DataStreamChannel decoding live MRP `NowPlaying`, artwork, and volume
/// state and sending playback commands.
pub struct AirPlayMrpClient {
    cmd_tx: mpsc::Sender<OutboundMrp>,
    now_playing_rx: watch::Receiver<NowPlaying>,
    artwork_rx: watch::Receiver<Option<Artwork>>,
    volume_rx: watch::Receiver<MrpVolumeState>,
    queue_location: Arc<AtomicU32>,
    tasks: Vec<tokio::task::JoinHandle<()>>,
}

impl AirPlayMrpClient {
    /// Connect to `host:port` (typically 7000), run HAP Pair-Verify, establish the
    /// AirPlay 2 EventChannel and DataStreamChannel, and perform the MRP startup
    /// handshake (`DeviceInfo`, `SetConnectionState`, `ClientUpdatesConfig`,
    /// `GetKeyboardSession`).
    pub async fn connect(
        host: &str,
        port: u16,
        creds: &HapCredentials,
        client_name: &str,
    ) -> Result<Self> {
        let tcp = TcpStream::connect((host, port))
            .await
            .with_context(|| format!("connecting to AirPlay at {host}:{port}"))?;
        let _ = tcp.set_nodelay(true);
        let mut control = HapStream::new(tcp);

        let verify_headers = vec![
            ("User-Agent", AIRPLAY_PAIR_UA.to_string()),
            ("Connection", "keep-alive".to_string()),
            ("X-Apple-HKP", "3".to_string()),
            ("Content-Type", "application/octet-stream".to_string()),
        ];

        // Pair-Verify M1 -> M2
        let mut verifier = PairVerifyState::new();
        let m1 = verifier.m1_tlv();
        let m2_resp = send_http_request(
            &mut control,
            "POST",
            "/pair-verify",
            "HTTP/1.1",
            &verify_headers,
            &m1,
        )
        .await?;
        if m2_resp.status_code()? != 200 {
            bail!(
                "AirPlay /pair-verify M1 failed with HTTP {}",
                m2_resp.status_code()?
            );
        }
        let m3 = verifier.process_m2_build_m3(&m2_resp.body, creds)?;

        // Pair-Verify M3 -> M4
        let m4_resp = send_http_request(
            &mut control,
            "POST",
            "/pair-verify",
            "HTTP/1.1",
            &verify_headers,
            &m3,
        )
        .await?;
        if m4_resp.status_code()? != 200 {
            bail!(
                "AirPlay /pair-verify M3 failed with HTTP {}",
                m4_resp.status_code()?
            );
        }
        let tlv4 = read_tlv(&m4_resp.body)?;
        check_tlv_error(&tlv4)?;

        // Enable HAP-IP encryption on the control socket.
        let (ctrl_out, ctrl_in) = verifier.derive_keys(
            b"Control-Salt",
            b"Control-Write-Encryption-Key",
            b"Control-Read-Encryption-Key",
        )?;
        control.enable_encryption(ctrl_out, ctrl_in);

        let mut rtsp = RtspClient::new(control);
        let peer_ip = rtsp.peer_ip();

        // Generate a stable-looking locally administered client MAC for AirPlay SETUP.
        let mut mac_bytes = [0u8; 6];
        rand::rng().fill_bytes(&mut mac_bytes);
        mac_bytes[0] = (mac_bytes[0] & 0xFE) | 0x02;
        let mac_str = format!(
            "{:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}",
            mac_bytes[0], mac_bytes[1], mac_bytes[2], mac_bytes[3], mac_bytes[4], mac_bytes[5]
        );

        // 1. SETUP EventChannel
        let mut event_req = Dictionary::new();
        event_req.insert("isRemoteControlOnly".into(), PlistValue::Boolean(true));
        event_req.insert("osName".into(), PlistValue::String("iPhone OS".into()));
        event_req.insert("sourceVersion".into(), PlistValue::String("550.10".into()));
        event_req.insert("timingProtocol".into(), PlistValue::String("None".into()));
        event_req.insert("model".into(), PlistValue::String("iPhone14,2".into()));
        event_req.insert("deviceID".into(), PlistValue::String(mac_str.clone()));
        event_req.insert("osVersion".into(), PlistValue::String("17.0".into()));
        event_req.insert("osBuildVersion".into(), PlistValue::String("21A329".into()));
        event_req.insert("macAddress".into(), PlistValue::String(mac_str));
        event_req.insert(
            "sessionUUID".into(),
            PlistValue::String(Uuid::new_v4().to_string().to_uppercase()),
        );
        event_req.insert("name".into(), PlistValue::String(client_name.to_string()));

        let event_resp = rtsp.setup_plist(event_req).await?;
        let event_port = event_resp
            .get("eventPort")
            .and_then(PlistValue::as_unsigned_integer)
            .and_then(|v| u16::try_from(v).ok())
            .ok_or_else(|| anyhow!("AirPlay SETUP response missing eventPort"))?;

        let event_tcp = TcpStream::connect((peer_ip.as_str(), event_port))
            .await
            .with_context(|| format!("connecting AirPlay EventChannel {peer_ip}:{event_port}"))?;
        let _ = event_tcp.set_nodelay(true);
        let mut event_stream = HapStream::new(event_tcp);
        // Note: Events read/write keys are intentionally swapped (receiver initiates events).
        let (ev_out, ev_in) = verifier.derive_keys(
            b"Events-Salt",
            b"Events-Read-Encryption-Key",
            b"Events-Write-Encryption-Key",
        )?;
        event_stream.enable_encryption(ev_out, ev_in);

        // 2. RECORD
        rtsp.record().await?;

        // 3. SETUP DataStreamChannel (MRP tunnel)
        // Keep seed within i64::MAX so binary plist encodes it unambiguously as a signed 64-bit integer.
        let seed: u64 = rand::rng().random_range(1..=(i64::MAX as u64));
        let mut stream_entry = Dictionary::new();
        stream_entry.insert("controlType".into(), PlistValue::Integer(2.into()));
        stream_entry.insert(
            "channelID".into(),
            PlistValue::String(Uuid::new_v4().to_string().to_uppercase()),
        );
        stream_entry.insert("seed".into(), PlistValue::Integer(seed.into()));
        stream_entry.insert(
            "clientUUID".into(),
            PlistValue::String(Uuid::new_v4().to_string().to_uppercase()),
        );
        stream_entry.insert("type".into(), PlistValue::Integer(130.into()));
        stream_entry.insert("wantsDedicatedSocket".into(), PlistValue::Boolean(true));
        stream_entry.insert(
            "clientTypeUUID".into(),
            PlistValue::String("1910A70F-DBC0-4242-AF95-115DB30604E1".into()),
        );

        let mut data_req = Dictionary::new();
        data_req.insert(
            "streams".into(),
            PlistValue::Array(vec![PlistValue::Dictionary(stream_entry)]),
        );
        let data_resp = rtsp.setup_plist(data_req).await?;
        let data_port = data_resp
            .get("streams")
            .and_then(PlistValue::as_array)
            .and_then(|arr| arr.first())
            .and_then(PlistValue::as_dictionary)
            .and_then(|d| d.get("dataPort"))
            .and_then(PlistValue::as_unsigned_integer)
            .and_then(|v| u16::try_from(v).ok())
            .ok_or_else(|| anyhow!("AirPlay SETUP response missing streams[0].dataPort"))?;

        let data_tcp = TcpStream::connect((peer_ip.as_str(), data_port))
            .await
            .with_context(|| format!("connecting AirPlay DataStream {peer_ip}:{data_port}"))?;
        let _ = data_tcp.set_nodelay(true);
        let mut data_stream = HapStream::new(data_tcp);
        let ds_salt = format!("DataStream-Salt{seed}");
        let (ds_out, ds_in) = verifier.derive_keys(
            ds_salt.as_bytes(),
            b"DataStream-Output-Encryption-Key",
            b"DataStream-Input-Encryption-Key",
        )?;
        data_stream.enable_encryption(ds_out, ds_in);

        info!(
            host,
            port, event_port, data_port, "AirPlay 2 + tunneled MRP channels established"
        );

        let (cmd_tx, mut cmd_rx) = mpsc::channel::<OutboundMrp>(32);
        let (now_playing_tx, now_playing_rx) = watch::channel(NowPlaying::default());
        let (artwork_tx, artwork_rx) = watch::channel(None);
        let (volume_tx, volume_rx) = watch::channel(MrpVolumeState::default());
        let queue_location = Arc::new(AtomicU32::new(0));
        let queue_location_bg = queue_location.clone();

        // Background EventChannel task: reply 200 OK to any incoming event notifications.
        let event_task = tokio::spawn(async move {
            loop {
                match read_wire_message(&mut event_stream).await {
                    Ok(req) => {
                        let proto = req
                            .first_line
                            .split_whitespace()
                            .nth(2)
                            .unwrap_or("RTSP/1.0");
                        let mut resp =
                            format!("{proto} 200 OK\r\nContent-Length: 0\r\nAudio-Latency: 0\r\n");
                        if let Some(server) = req.header("server") {
                            resp.push_str(&format!("Server: {server}\r\n"));
                        }
                        if let Some(cseq) = req.header("cseq") {
                            resp.push_str(&format!("CSeq: {cseq}\r\n"));
                        }
                        resp.push_str("\r\n");
                        if let Err(err) = event_stream.write_all_encrypted(resp.as_bytes()).await {
                            debug!(error = %err, "AirPlay EventChannel write ended");
                            break;
                        }
                    }
                    Err(err) => {
                        debug!(error = %err, "AirPlay EventChannel closed");
                        break;
                    }
                }
            }
        });

        // Background RTSP /feedback keepalive task (every 2 seconds).
        let feedback_task = tokio::spawn(async move {
            let mut ticker = tokio::time::interval(FEEDBACK_INTERVAL);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            ticker.tick().await; // skip immediate tick
            loop {
                ticker.tick().await;
                if let Err(err) = rtsp.feedback().await {
                    warn!(error = %err, "AirPlay RTSP /feedback keepalive failed");
                    break;
                }
            }
        });

        // Background DataStreamChannel task: MRP startup + NowPlaying/artwork/volume decode + outbound commands.
        let unique_id = creds.client_id_str();
        let client_name_owned = client_name.to_string();
        let data_task = tokio::spawn(async move {
            let mut seqno: u64 = rand::rng().random_range(0x1_0000_0000u64..=0x1_FFFF_FFFFu64);
            let mut tracker = NowPlayingTracker::default();
            let mut pending: HashMap<String, oneshot::Sender<Result<Vec<u8>>>> = HashMap::new();

            // Send MRP startup handshake sequence.
            let startup_msgs = [
                mrp::encode_device_info(&client_name_owned, &unique_id),
                mrp::encode_set_connection_state(),
                mrp::encode_client_updates_config(),
                mrp::encode_get_keyboard_session(),
            ];
            for msg in &startup_msgs {
                match encode_mrp_data_frame(seqno, msg) {
                    Ok(frame) => {
                        seqno = seqno.wrapping_add(1);
                        if let Err(err) = data_stream.write_all_encrypted(&frame).await {
                            warn!(error = %err, "AirPlay DataStream MRP startup send failed");
                            return;
                        }
                    }
                    Err(err) => {
                        warn!(error = %err, "AirPlay DataStream MRP startup encode failed");
                        return;
                    }
                }
            }

            loop {
                tokio::select! {
                    frame_res = read_data_frame(&mut data_stream) => {
                        match frame_res {
                            Ok(frame) => {
                                if !frame.payload.is_empty()
                                    && let Ok(PlistValue::Dictionary(root)) = decode_bplist(&frame.payload)
                                    && let Some(PlistValue::Dictionary(params)) = root.get("params")
                                    && let Some(PlistValue::Data(raw_mrp)) = params.get("data")
                                {
                                    match mrp::unframe_mrp_messages(raw_mrp) {
                                        Ok(msgs) => {
                                            let mut np_changed = false;
                                            let mut art_changed = false;
                                            let mut vol_changed = false;
                                            for m in msgs {
                                                if let Some(id) = mrp::extract_message_identifier(m)
                                                    && let Some(waiter) = pending.remove(&id)
                                                {
                                                    let _ = waiter.send(Ok(m.to_vec()));
                                                }
                                                let upd = tracker.apply_message_detailed(m);
                                                np_changed |= upd.now_playing_changed;
                                                art_changed |= upd.artwork_changed;
                                                vol_changed |= upd.volume_changed;
                                            }
                                            queue_location_bg.store(
                                                tracker.active_queue_location(),
                                                Ordering::Relaxed,
                                            );
                                            if np_changed {
                                                let _ = now_playing_tx.send(tracker.current());
                                            }
                                            if art_changed {
                                                let _ = artwork_tx.send(tracker.artwork());
                                            }
                                            if vol_changed {
                                                let _ = volume_tx.send(tracker.volume());
                                            }
                                        }
                                        Err(err) => {
                                            debug!(error = %err, "ignoring unparseable MRP payload");
                                        }
                                    }
                                }
                                if frame.msg_type.starts_with(b"sync") {
                                    let reply = encode_data_reply(frame.seqno);
                                    if let Err(err) = data_stream.write_all_encrypted(&reply).await {
                                        debug!(error = %err, "AirPlay DataStream reply failed");
                                        break;
                                    }
                                }
                            }
                            Err(err) => {
                                debug!(error = %err, "AirPlay DataStream read ended");
                                break;
                            }
                        }
                    }
                    maybe_cmd = cmd_rx.recv() => {
                        let Some(cmd) = maybe_cmd else {
                            break;
                        };
                        let (mrp_bytes, pending_id) = match cmd {
                            OutboundMrp::Send(bytes) => (bytes, None),
                            OutboundMrp::Request {
                                identifier,
                                bytes,
                                reply,
                            } => {
                                pending.insert(identifier.clone(), reply);
                                (bytes, Some(identifier))
                            }
                        };
                        match encode_mrp_data_frame(seqno, &mrp_bytes) {
                            Ok(frame) => {
                                seqno = seqno.wrapping_add(1);
                                if let Err(err) = data_stream.write_all_encrypted(&frame).await {
                                    warn!(error = %err, "AirPlay DataStream command send failed");
                                    if let Some(id) = pending_id
                                        && let Some(waiter) = pending.remove(&id)
                                    {
                                        let _ = waiter.send(Err(err));
                                    }
                                    break;
                                }
                            }
                            Err(err) => {
                                warn!(error = %err, "AirPlay DataStream command encode failed");
                                if let Some(id) = pending_id
                                    && let Some(waiter) = pending.remove(&id)
                                {
                                    let _ = waiter.send(Err(err));
                                }
                            }
                        }
                    }
                }
            }
            for (_, waiter) in pending.drain() {
                let _ = waiter.send(Err(anyhow!("AirPlay DataStream closed")));
            }
        });

        Ok(Self {
            cmd_tx,
            now_playing_rx,
            artwork_rx,
            volume_rx,
            queue_location,
            tasks: vec![event_task, feedback_task, data_task],
        })
    }

    /// Subscribe to live `NowPlaying` updates decoded from tunneled MRP.
    pub fn now_playing_watch(&self) -> watch::Receiver<NowPlaying> {
        self.now_playing_rx.clone()
    }

    /// Return the latest `NowPlaying` snapshot.
    pub fn now_playing(&self) -> NowPlaying {
        self.now_playing_rx.borrow().clone()
    }

    /// Subscribe to live cover [`Artwork`] updates decoded from tunneled MRP.
    pub fn artwork_watch(&self) -> watch::Receiver<Option<Artwork>> {
        self.artwork_rx.clone()
    }

    /// Return the latest cached cover [`Artwork`], if available.
    pub fn artwork(&self) -> Option<Artwork> {
        self.artwork_rx.borrow().clone()
    }

    /// Actively request cover [`Artwork`] for the current queue item via MRP
    /// `PLAYBACK_QUEUE_REQUEST_MESSAGE` (useful when tvOS omits inline artwork
    /// until requested with target dimensions, e.g. `600.0 x 600.0` or `-1.0 x 400.0`).
    pub async fn fetch_artwork(&self, width: f64, height: f64) -> Result<Option<Artwork>> {
        let location = self.queue_location.load(Ordering::Relaxed);
        let (identifier, bytes) = mrp::encode_playback_queue_request(location, width, height)?;
        let (reply_tx, reply_rx) = oneshot::channel();
        self.cmd_tx
            .send(OutboundMrp::Request {
                identifier,
                bytes,
                reply: reply_tx,
            })
            .await
            .map_err(|_| anyhow!("AirPlay MRP session closed"))?;
        let resp = tokio::time::timeout(Duration::from_secs(5), reply_rx)
            .await
            .context("timed out waiting for MRP PlaybackQueueRequest artwork response")?
            .map_err(|_| anyhow!("AirPlay MRP dropped artwork response"))??;
        let mut art = mrp::parse_artwork_from_message(&resp);
        if let Some(ref mut a) = art
            && a.mime_type.is_none()
        {
            a.mime_type = self.now_playing_rx.borrow().artwork_mime_type.clone();
        }
        Ok(art)
    }

    /// Subscribe to live MRP volume availability and level updates.
    pub fn volume_watch(&self) -> watch::Receiver<MrpVolumeState> {
        self.volume_rx.clone()
    }

    /// Return the latest MRP volume state.
    pub fn volume(&self) -> MrpVolumeState {
        self.volume_rx.borrow().clone()
    }

    /// Set the Apple TV / AirPlay output volume (`0.0..=1.0`) via MRP `SET_VOLUME_MESSAGE`.
    /// Rejects non-finite values and requires an observed `output_device_uid`.
    pub async fn set_volume(&self, level: f32) -> Result<()> {
        let uid = self
            .volume_rx
            .borrow()
            .output_device_uid
            .clone()
            .ok_or_else(|| anyhow!("MRP output device UID is not yet known"))?;
        let bytes = mrp::encode_set_volume(&uid, level)?;
        self.cmd_tx
            .send(OutboundMrp::Send(bytes))
            .await
            .map_err(|_| anyhow!("AirPlay MRP session closed"))
    }

    /// Send an MRP playback command (`Play`, `Pause`, `Stop`, `NextTrack`, `Seek`, etc.).
    pub async fn send_command(&self, cmd: MrpCommand) -> Result<()> {
        match cmd {
            MrpCommand::SkipForward(s) | MrpCommand::SkipBackward(s) if !s.is_finite() => {
                bail!("MRP skip interval must be finite (got {s})");
            }
            MrpCommand::SeekToPosition(p) if !p.is_finite() => {
                bail!("MRP seek position must be finite (got {p})");
            }
            _ => {}
        }
        let bytes = mrp::encode_send_command(cmd);
        self.cmd_tx
            .send(OutboundMrp::Send(bytes))
            .await
            .map_err(|_| anyhow!("AirPlay MRP session closed"))
    }

    /// Send an MRP `WAKE_DEVICE_MESSAGE`.
    pub async fn wake(&self) -> Result<()> {
        let bytes = mrp::encode_wake_device();
        self.cmd_tx
            .send(OutboundMrp::Send(bytes))
            .await
            .map_err(|_| anyhow!("AirPlay MRP session closed"))
    }

    /// Check whether the underlying MRP data channel is still alive.
    pub fn is_alive(&self) -> bool {
        !self.cmd_tx.is_closed() && self.tasks.iter().all(|t| !t.is_finished())
    }

    /// Stop all background AirPlay/MRP tasks immediately.
    pub fn disconnect(&self) {
        for task in &self.tasks {
            task.abort();
        }
    }
}

impl Drop for AirPlayMrpClient {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_32_byte_data_stream_header_big_endian() {
        let frame = encode_data_reply(0x0102_0304_0506_0708);
        assert_eq!(frame.len(), 32);
        assert_eq!(&frame[0..4], &32u32.to_be_bytes());
        assert_eq!(&frame[4..8], b"rply");
        assert_eq!(&frame[20..28], &0x0102_0304_0506_0708u64.to_be_bytes());
        assert_eq!(&frame[28..32], &0u32.to_be_bytes());
    }

    #[test]
    fn encodes_mrp_data_frame_as_bplist_params_data() {
        let msg = mrp::encode_send_command(MrpCommand::Pause);
        let frame = encode_mrp_data_frame(42, &msg).unwrap();
        assert_eq!(
            u32::from_be_bytes(frame[0..4].try_into().unwrap()) as usize,
            frame.len()
        );
        assert_eq!(&frame[4..8], b"sync");
        assert_eq!(&frame[16..20], b"comm");
        let plist = decode_bplist(&frame[32..]).unwrap();
        let data = plist
            .as_dictionary()
            .and_then(|d| d.get("params"))
            .and_then(PlistValue::as_dictionary)
            .and_then(|d| d.get("data"))
            .and_then(PlistValue::as_data)
            .unwrap();
        let unframed = mrp::unframe_mrp_messages(data).unwrap();
        assert_eq!(unframed, vec![msg.as_slice()]);
    }
}
