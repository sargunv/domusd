//! Native local LAN Tuya Wi-Fi driver (TCP port 6668, protocols v3.3 / v3.4 / v3.5).
//!
//! Talks directly to Tuya smart plugs, switches, and relays on the local LAN
//! using their 16-byte `local_key` — zero cloud polling, zero Home Assistant.
//!
//! Protocol overview:
//! - **v3.3**: `0x000055AA` frames, AES-128-ECB (PKCS#7) with `local_key`, IEEE CRC-32.
//! - **v3.4**: `0x000055AA` frames, AES-128-ECB (PKCS#7) with negotiated session key, HMAC-SHA256.
//! - **v3.5**: `0x00006699` frames, AES-128-GCM (12-byte IV, 14-byte header AAD, 16-byte tag)
//!   with negotiated session key.

use std::collections::BTreeMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use aes::Aes128;
use aes_gcm::aead::{Aead, Payload};
use aes_gcm::{Aes128Gcm, Nonce};
use anyhow::{Context, Result, bail};
use chrono::Utc;
use cipher::{Array, BlockCipherDecrypt, BlockCipherEncrypt, KeyInit};
use domus_core::{
    DiscoveredDevice, DriverHealth, DriverStatus, TraitKind, TraitValue, ValueQuality,
};
use hmac::{Hmac, KeyInit as HmacKeyInit, Mac};
use rand::Rng;
use serde_json::{Map, Value, json};
use sha2::Sha256;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot};
use tracing::{debug, info, warn};

use crate::DriverEvent;

type HmacSha256 = Hmac<Sha256>;

const PREFIX_55AA: u32 = 0x0000_55AA;
const SUFFIX_AA55: u32 = 0x0000_AA55;
const PREFIX_6699: u32 = 0x0000_6699;
const SUFFIX_9966: u32 = 0x0000_9966;

const CMD_SESS_KEY_NEG_START: u32 = 0x03;
const CMD_SESS_KEY_NEG_RESP: u32 = 0x04;
const CMD_SESS_KEY_NEG_FINISH: u32 = 0x05;
const CMD_CONTROL: u32 = 0x07;
#[cfg(test)]
const CMD_STATUS: u32 = 0x08;
const CMD_HEART_BEAT: u32 = 0x09;
const CMD_DP_QUERY: u32 = 0x0A;
const CMD_CONTROL_NEW: u32 = 0x0D;
const CMD_DP_QUERY_NEW: u32 = 0x10;
const CMD_UPDATEDPS: u32 = 0x12;

const MAX_FRAME_LEN: usize = 64 * 1024;

/// Supported Tuya LAN protocol versions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TuyaVersion {
    V33,
    V34,
    V35,
}

impl TuyaVersion {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::V33 => "3.3",
            Self::V34 => "3.4",
            Self::V35 => "3.5",
        }
    }

    pub fn version_header(self) -> [u8; 15] {
        let mut hdr = [0u8; 15];
        hdr[..3].copy_from_slice(self.as_str().as_bytes());
        hdr
    }
}

/// Configured version mode (explicit version or auto-negotiate 3.5 -> 3.4 -> 3.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TuyaVersionPref {
    Auto,
    Fixed(TuyaVersion),
}

impl TuyaVersionPref {
    pub fn parse(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "" | "auto" => Ok(Self::Auto),
            "3.3" => Ok(Self::Fixed(TuyaVersion::V33)),
            "3.4" => Ok(Self::Fixed(TuyaVersion::V34)),
            "3.5" => Ok(Self::Fixed(TuyaVersion::V35)),
            other => bail!(
                "unsupported Tuya protocol version '{other}' (expected auto, 3.3, 3.4, or 3.5)"
            ),
        }
    }

    fn candidates(self) -> &'static [TuyaVersion] {
        match self {
            Self::Auto => &[TuyaVersion::V35, TuyaVersion::V34, TuyaVersion::V33],
            Self::Fixed(TuyaVersion::V35) => &[TuyaVersion::V35],
            Self::Fixed(TuyaVersion::V34) => &[TuyaVersion::V34],
            Self::Fixed(TuyaVersion::V33) => &[TuyaVersion::V33],
        }
    }
}

#[derive(Debug, Clone)]
pub struct TuyaDeviceTarget {
    pub id: String,
    pub host: String,
    pub port: u16,
    pub device_id: String,
    pub local_key: [u8; 16],
    pub version: TuyaVersionPref,
    pub poll_interval_secs: u64,
    pub switch_dp: String,
    pub power_dp: Option<String>,
    pub power_scale: f64,
    pub energy_dp: Option<String>,
    pub energy_scale: f64,
}

/// Parse a Tuya local key (16 raw UTF-8/ASCII bytes as issued by Tuya, or 32 hex chars).
pub fn parse_tuya_local_key(raw: &str) -> Result<[u8; 16]> {
    let trimmed = raw.trim();
    if trimmed.len() == 16 {
        let mut key = [0u8; 16];
        key.copy_from_slice(trimmed.as_bytes());
        return Ok(key);
    }
    if trimmed.len() == 32 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        let mut key = [0u8; 16];
        for (i, chunk) in trimmed.as_bytes().as_chunks::<2>().0.iter().enumerate() {
            let s = std::str::from_utf8(chunk)?;
            key[i] = u8::from_str_radix(s, 16)?;
        }
        return Ok(key);
    }
    bail!(
        "Tuya local_key must be 16 characters (or 32 hex characters), got {} bytes",
        trimmed.len()
    )
}

/// Parse an external device selector (`"<id>"`, `"<id>:dp<N>"`, or `"<id>:<N>"`)
/// into `(target_id, optional_dp_id)`.
pub fn parse_tuya_device_selector(external_device: &str) -> (&str, Option<&str>) {
    let trimmed = external_device.trim();
    if let Some((target_id, rest)) = trimmed.split_once(':') {
        let dp = rest.strip_prefix("dp").unwrap_or(rest).trim();
        if !dp.is_empty() {
            return (target_id.trim(), Some(dp));
        }
        return (target_id.trim(), None);
    }
    (trimmed, None)
}

struct TuyaCommandReq {
    dp_id: Option<String>,
    value: Value,
    reply: oneshot::Sender<Result<()>>,
}

/// Cloneable handle for sending local DPS write commands to a Tuya device.
#[derive(Clone)]
pub struct TuyaCommandHandle {
    tx: mpsc::Sender<TuyaCommandReq>,
}

impl TuyaCommandHandle {
    pub async fn set_switch(&self, dp_override: Option<&str>, on: bool) -> Result<()> {
        self.set_dp(dp_override.map(str::to_string), Value::Bool(on))
            .await
    }

    pub async fn set_dp(&self, dp_id: Option<String>, value: Value) -> Result<()> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.tx
            .send(TuyaCommandReq {
                dp_id,
                value,
                reply: reply_tx,
            })
            .await
            .map_err(|_| anyhow::anyhow!("Tuya driver task is not running"))?;
        reply_rx
            .await
            .map_err(|_| anyhow::anyhow!("Tuya driver dropped command response"))?
    }
}

// ---------------------------------------------------------------------------
// Low-level crypto & framing helpers
// ---------------------------------------------------------------------------

fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut mac = <HmacSha256 as HmacKeyInit>::new_from_slice(key)
        .expect("HMAC-SHA256 accepts any key length");
    mac.update(data);
    let out = mac.finalize().into_bytes();
    let mut arr = [0u8; 32];
    arr.copy_from_slice(&out);
    arr
}

fn pkcs7_pad(data: &[u8]) -> Vec<u8> {
    let pad_len = 16 - (data.len() % 16);
    let mut out = Vec::with_capacity(data.len() + pad_len);
    out.extend_from_slice(data);
    out.resize(data.len() + pad_len, pad_len as u8);
    out
}

fn pkcs7_unpad(data: &[u8]) -> Result<&[u8]> {
    if data.is_empty() || !data.len().is_multiple_of(16) {
        bail!("invalid AES-ECB padded buffer length {}", data.len());
    }
    let pad = *data.last().unwrap() as usize;
    if pad == 0 || pad > 16 || pad > data.len() {
        bail!("invalid PKCS#7 padding byte {pad}");
    }
    if !data[data.len() - pad..]
        .iter()
        .all(|&b| usize::from(b) == pad)
    {
        bail!("corrupted PKCS#7 padding");
    }
    Ok(&data[..data.len() - pad])
}

fn aes128_ecb_encrypt_block(key: &[u8; 16], block: [u8; 16]) -> [u8; 16] {
    let cipher = Aes128::new(&Array::from(*key));
    let mut arr = Array::from(block);
    cipher.encrypt_block(&mut arr);
    let mut out = [0u8; 16];
    out.copy_from_slice(&arr);
    out
}

fn aes128_ecb_encrypt(key: &[u8; 16], plaintext: &[u8]) -> Vec<u8> {
    let cipher = Aes128::new(&Array::from(*key));
    let mut buf = pkcs7_pad(plaintext);
    for chunk in buf.as_chunks_mut::<16>().0 {
        let mut block = Array::from(*chunk);
        cipher.encrypt_block(&mut block);
        chunk.copy_from_slice(&block);
    }
    buf
}

fn aes128_ecb_decrypt(key: &[u8; 16], ciphertext: &[u8]) -> Result<Vec<u8>> {
    if ciphertext.is_empty() || !ciphertext.len().is_multiple_of(16) {
        bail!("invalid AES-ECB ciphertext length {}", ciphertext.len());
    }
    let cipher = Aes128::new(&Array::from(*key));
    let mut buf = ciphertext.to_vec();
    for chunk in buf.as_chunks_mut::<16>().0 {
        let mut block = Array::from(*chunk);
        cipher.decrypt_block(&mut block);
        chunk.copy_from_slice(&block);
    }
    Ok(pkcs7_unpad(&buf)?.to_vec())
}

fn aes128_gcm_encrypt(
    key: &[u8; 16],
    iv: &[u8; 12],
    aad: &[u8],
    plaintext: &[u8],
) -> Result<(Vec<u8>, [u8; 16])> {
    let cipher = Aes128Gcm::new(&Array::from(*key));
    let nonce = Nonce::from(*iv);
    let ct_and_tag = cipher
        .encrypt(
            &nonce,
            Payload {
                msg: plaintext,
                aad,
            },
        )
        .map_err(|_| anyhow::anyhow!("AES-128-GCM encryption failed"))?;
    if ct_and_tag.len() < 16 {
        bail!("AES-128-GCM output shorter than tag");
    }
    let split = ct_and_tag.len() - 16;
    let mut tag = [0u8; 16];
    tag.copy_from_slice(&ct_and_tag[split..]);
    Ok((ct_and_tag[..split].to_vec(), tag))
}

fn aes128_gcm_decrypt(
    key: &[u8; 16],
    iv: &[u8; 12],
    aad: &[u8],
    ciphertext: &[u8],
    tag: &[u8; 16],
) -> Result<Vec<u8>> {
    let cipher = Aes128Gcm::new(&Array::from(*key));
    let nonce = Nonce::from(*iv);
    let mut combined = Vec::with_capacity(ciphertext.len() + 16);
    combined.extend_from_slice(ciphertext);
    combined.extend_from_slice(tag);
    cipher
        .decrypt(
            &nonce,
            Payload {
                msg: &combined,
                aad,
            },
        )
        .map_err(|_| anyhow::anyhow!("AES-128-GCM authentication failed (wrong local_key?)"))
}

fn derive_session_key_v34(
    local_key: &[u8; 16],
    local_nonce: &[u8; 16],
    remote_nonce: &[u8; 16],
) -> [u8; 16] {
    let mut xored = [0u8; 16];
    for i in 0..16 {
        xored[i] = local_nonce[i] ^ remote_nonce[i];
    }
    aes128_ecb_encrypt_block(local_key, xored)
}

fn derive_session_key_v35(
    local_key: &[u8; 16],
    local_nonce: &[u8; 16],
    remote_nonce: &[u8; 16],
) -> Result<[u8; 16]> {
    let mut xored = [0u8; 16];
    for i in 0..16 {
        xored[i] = local_nonce[i] ^ remote_nonce[i];
    }
    let mut iv = [0u8; 12];
    iv.copy_from_slice(&local_nonce[..12]);
    let (ct, _tag) = aes128_gcm_encrypt(local_key, &iv, &[], &xored)?;
    let mut out = [0u8; 16];
    out.copy_from_slice(&ct[..16]);
    Ok(out)
}

fn random_bytes<const N: usize>() -> [u8; 16] {
    let mut buf = [0u8; 16];
    rand::rng().fill_bytes(&mut buf);
    let _ = N;
    buf
}

fn random_iv12() -> [u8; 12] {
    let mut buf = [0u8; 12];
    rand::rng().fill_bytes(&mut buf);
    buf
}

fn unix_timestamp() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

// ---------------------------------------------------------------------------
// Frame encoding / decoding
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct DecodedFrame {
    cmd: u32,
    retcode: u32,
    payload: Vec<u8>,
}

fn encode_55aa_v33(seq: u32, cmd: u32, payload: &[u8]) -> Vec<u8> {
    let total_len = (payload.len() + 8) as u32;
    let mut out = Vec::with_capacity(16 + payload.len() + 8);
    out.extend_from_slice(&PREFIX_55AA.to_be_bytes());
    out.extend_from_slice(&seq.to_be_bytes());
    out.extend_from_slice(&cmd.to_be_bytes());
    out.extend_from_slice(&total_len.to_be_bytes());
    out.extend_from_slice(payload);
    let crc = crc32_ieee(&out);
    out.extend_from_slice(&crc.to_be_bytes());
    out.extend_from_slice(&SUFFIX_AA55.to_be_bytes());
    out
}

fn encode_55aa_v34(seq: u32, cmd: u32, payload: &[u8], hmac_key: &[u8; 16]) -> Vec<u8> {
    let total_len = (payload.len() + 36) as u32;
    let mut out = Vec::with_capacity(16 + payload.len() + 36);
    out.extend_from_slice(&PREFIX_55AA.to_be_bytes());
    out.extend_from_slice(&seq.to_be_bytes());
    out.extend_from_slice(&cmd.to_be_bytes());
    out.extend_from_slice(&total_len.to_be_bytes());
    out.extend_from_slice(payload);
    let mac = hmac_sha256(hmac_key, &out);
    out.extend_from_slice(&mac);
    out.extend_from_slice(&SUFFIX_AA55.to_be_bytes());
    out
}

fn encode_6699_v35(seq: u32, cmd: u32, plaintext: &[u8], key: &[u8; 16]) -> Result<Vec<u8>> {
    let iv = random_iv12();
    let payload_len = (12 + plaintext.len() + 16) as u32;
    let mut header = Vec::with_capacity(18);
    header.extend_from_slice(&PREFIX_6699.to_be_bytes());
    header.extend_from_slice(&0u16.to_be_bytes());
    header.extend_from_slice(&seq.to_be_bytes());
    header.extend_from_slice(&cmd.to_be_bytes());
    header.extend_from_slice(&payload_len.to_be_bytes());
    let aad = &header[4..18];
    let (ct, tag) = aes128_gcm_encrypt(key, &iv, aad, plaintext)?;

    let mut out = Vec::with_capacity(18 + 12 + ct.len() + 16 + 4);
    out.extend_from_slice(&header);
    out.extend_from_slice(&iv);
    out.extend_from_slice(&ct);
    out.extend_from_slice(&tag);
    out.extend_from_slice(&SUFFIX_9966.to_be_bytes());
    Ok(out)
}

async fn read_frame(
    stream: &mut TcpStream,
    version: TuyaVersion,
    key: &[u8; 16],
) -> Result<DecodedFrame> {
    let mut prefix_buf = [0u8; 4];
    stream.read_exact(&mut prefix_buf).await?;
    let prefix = u32::from_be_bytes(prefix_buf);

    match prefix {
        PREFIX_55AA => {
            let mut rest_hdr = [0u8; 12];
            stream.read_exact(&mut rest_hdr).await?;
            let seq = u32::from_be_bytes(rest_hdr[0..4].try_into().unwrap());
            let cmd = u32::from_be_bytes(rest_hdr[4..8].try_into().unwrap());
            let length = u32::from_be_bytes(rest_hdr[8..12].try_into().unwrap()) as usize;
            if !(8..=MAX_FRAME_LEN).contains(&length) {
                bail!("invalid Tuya 55AA frame length {length}");
            }
            let mut body = vec![0u8; length];
            stream.read_exact(&mut body).await?;
            let suffix = u32::from_be_bytes(body[length - 4..length].try_into().unwrap());
            if suffix != SUFFIX_AA55 {
                bail!("invalid Tuya 55AA suffix {suffix:#010x}");
            }

            let mut full_hdr = [0u8; 16];
            full_hdr[0..4].copy_from_slice(&prefix_buf);
            full_hdr[4..8].copy_from_slice(&seq.to_be_bytes());
            full_hdr[8..12].copy_from_slice(&cmd.to_be_bytes());
            full_hdr[12..16].copy_from_slice(&(length as u32).to_be_bytes());

            let (raw_payload, retcode) = match version {
                TuyaVersion::V33 => {
                    let payload_end = length - 8;
                    let expected_crc =
                        u32::from_be_bytes(body[payload_end..payload_end + 4].try_into().unwrap());
                    let mut check_buf = Vec::with_capacity(16 + payload_end);
                    check_buf.extend_from_slice(&full_hdr);
                    check_buf.extend_from_slice(&body[..payload_end]);
                    let actual_crc = crc32_ieee(&check_buf);
                    if expected_crc != actual_crc {
                        bail!(
                            "Tuya v3.3 CRC mismatch: expected {expected_crc:#x}, got {actual_crc:#x}"
                        );
                    }
                    split_retcode(&body[..payload_end])
                }
                TuyaVersion::V34 => {
                    if length < 36 {
                        bail!("Tuya v3.4 frame too short ({length} bytes)");
                    }
                    let payload_end = length - 36;
                    let recv_mac = &body[payload_end..payload_end + 32];
                    let mut check_buf = Vec::with_capacity(16 + payload_end);
                    check_buf.extend_from_slice(&full_hdr);
                    check_buf.extend_from_slice(&body[..payload_end]);
                    let expected_mac = hmac_sha256(key, &check_buf);
                    if recv_mac != expected_mac {
                        bail!("Tuya v3.4 HMAC-SHA256 mismatch (wrong local_key?)");
                    }
                    split_retcode(&body[..payload_end])
                }
                TuyaVersion::V35 => {
                    bail!("received 0x55AA frame on v3.5 connection");
                }
            };

            Ok(DecodedFrame {
                cmd,
                retcode,
                payload: raw_payload.to_vec(),
            })
        }
        PREFIX_6699 => {
            if version != TuyaVersion::V35 {
                bail!("received 0x6699 frame on {} connection", version.as_str());
            }
            let mut rest_hdr = [0u8; 14];
            stream.read_exact(&mut rest_hdr).await?;
            let cmd = u32::from_be_bytes(rest_hdr[6..10].try_into().unwrap());
            let length = u32::from_be_bytes(rest_hdr[10..14].try_into().unwrap()) as usize;
            if !(28..=MAX_FRAME_LEN).contains(&length) {
                bail!("invalid Tuya 6699 frame length {length}");
            }
            let mut body = vec![0u8; length + 4];
            stream.read_exact(&mut body).await?;
            let suffix = u32::from_be_bytes(body[length..length + 4].try_into().unwrap());
            if suffix != SUFFIX_9966 {
                bail!("invalid Tuya 6699 suffix {suffix:#010x}");
            }
            let mut iv = [0u8; 12];
            iv.copy_from_slice(&body[0..12]);
            let ct = &body[12..length - 16];
            let mut tag = [0u8; 16];
            tag.copy_from_slice(&body[length - 16..length]);
            let decrypted = aes128_gcm_decrypt(key, &iv, &rest_hdr, ct, &tag)?;
            let (payload, retcode) = split_retcode(&decrypted);
            Ok(DecodedFrame {
                cmd,
                retcode,
                payload: payload.to_vec(),
            })
        }
        other => bail!("unexpected Tuya frame prefix {other:#010x}"),
    }
}

fn split_retcode(data: &[u8]) -> (&[u8], u32) {
    if data.len() >= 4 {
        let rc = u32::from_be_bytes(data[0..4].try_into().unwrap());
        (&data[4..], rc)
    } else {
        (data, 0)
    }
}

// ---------------------------------------------------------------------------
// Live session state machine (v3.3 / v3.4 / v3.5)
// ---------------------------------------------------------------------------

struct TuyaSession {
    stream: TcpStream,
    version: TuyaVersion,
    device_id: String,
    session_key: [u8; 16],
    seq: u32,
}

impl TuyaSession {
    async fn connect(target: &TuyaDeviceTarget) -> Result<Self> {
        let mut last_err = None;
        for &ver in target.version.candidates() {
            match Self::connect_version(target, ver).await {
                Ok(sess) => return Ok(sess),
                Err(err) => {
                    debug!(
                        target = %target.id,
                        version = ver.as_str(),
                        error = %err,
                        "Tuya handshake attempt failed"
                    );
                    last_err = Some(err);
                }
            }
        }
        Err(last_err.unwrap_or_else(|| anyhow::anyhow!("no Tuya protocol candidates")))
    }

    async fn connect_version(target: &TuyaDeviceTarget, version: TuyaVersion) -> Result<Self> {
        let addr = format!("{}:{}", target.host, target.port);
        let stream = tokio::time::timeout(Duration::from_secs(5), TcpStream::connect(&addr))
            .await
            .with_context(|| format!("connecting to Tuya device {addr} timed out"))?
            .with_context(|| format!("connecting to Tuya device {addr}"))?;
        let _ = stream.set_nodelay(true);

        let mut sess = Self {
            stream,
            version,
            device_id: target.device_id.clone(),
            session_key: target.local_key,
            seq: 1,
        };

        match version {
            TuyaVersion::V33 => {
                // Verify connectivity + key with an immediate DP_QUERY.
                sess.send_dp_query().await?;
                let _ = tokio::time::timeout(Duration::from_secs(4), sess.read_next_frame())
                    .await
                    .context("timed out waiting for Tuya v3.3 initial response")??;
            }
            TuyaVersion::V34 => {
                sess.negotiate_session_key_v34(&target.local_key).await?;
            }
            TuyaVersion::V35 => {
                sess.negotiate_session_key_v35(&target.local_key).await?;
            }
        }

        Ok(sess)
    }

    fn next_seq(&mut self) -> u32 {
        let s = self.seq;
        self.seq = self.seq.wrapping_add(1).max(1);
        s
    }

    async fn negotiate_session_key_v34(&mut self, local_key: &[u8; 16]) -> Result<()> {
        let local_nonce = random_bytes::<16>();
        let enc_nonce = aes128_ecb_encrypt(local_key, &local_nonce);
        let seq = self.next_seq();
        let frame = encode_55aa_v34(seq, CMD_SESS_KEY_NEG_START, &enc_nonce, local_key);
        self.stream.write_all(&frame).await?;

        let resp = tokio::time::timeout(
            Duration::from_secs(4),
            read_frame(&mut self.stream, TuyaVersion::V34, local_key),
        )
        .await
        .context("timed out waiting for Tuya v3.4 SESS_KEY_NEG_RESP")??;
        if resp.cmd != CMD_SESS_KEY_NEG_RESP {
            bail!("expected Tuya v3.4 cmd 0x04, got {:#x}", resp.cmd);
        }
        let plain = aes128_ecb_decrypt(local_key, &resp.payload)?;
        if plain.len() < 48 {
            bail!(
                "Tuya v3.4 SESS_KEY_NEG_RESP payload too short ({} bytes)",
                plain.len()
            );
        }
        let mut remote_nonce = [0u8; 16];
        remote_nonce.copy_from_slice(&plain[0..16]);
        let recv_hmac = &plain[16..48];
        let expected_hmac = hmac_sha256(local_key, &local_nonce);
        if recv_hmac != expected_hmac {
            bail!("Tuya v3.4 remote nonce HMAC verification failed");
        }

        let finish_hmac = hmac_sha256(local_key, &remote_nonce);
        let enc_finish = aes128_ecb_encrypt(local_key, &finish_hmac);
        let seq2 = self.next_seq();
        let finish_frame = encode_55aa_v34(seq2, CMD_SESS_KEY_NEG_FINISH, &enc_finish, local_key);
        self.stream.write_all(&finish_frame).await?;
        tokio::time::sleep(Duration::from_millis(50)).await;

        self.session_key = derive_session_key_v34(local_key, &local_nonce, &remote_nonce);
        Ok(())
    }

    async fn negotiate_session_key_v35(&mut self, local_key: &[u8; 16]) -> Result<()> {
        let local_nonce = random_bytes::<16>();
        let seq = self.next_seq();
        let frame = encode_6699_v35(seq, CMD_SESS_KEY_NEG_START, &local_nonce, local_key)?;
        self.stream.write_all(&frame).await?;

        let resp = tokio::time::timeout(
            Duration::from_secs(4),
            read_frame(&mut self.stream, TuyaVersion::V35, local_key),
        )
        .await
        .context("timed out waiting for Tuya v3.5 SESS_KEY_NEG_RESP")??;
        if resp.cmd != CMD_SESS_KEY_NEG_RESP {
            bail!("expected Tuya v3.5 cmd 0x04, got {:#x}", resp.cmd);
        }
        if resp.payload.len() < 48 {
            bail!(
                "Tuya v3.5 SESS_KEY_NEG_RESP payload too short ({} bytes)",
                resp.payload.len()
            );
        }
        let mut remote_nonce = [0u8; 16];
        remote_nonce.copy_from_slice(&resp.payload[0..16]);
        let recv_hmac = &resp.payload[16..48];
        let expected_hmac = hmac_sha256(local_key, &local_nonce);
        if recv_hmac != expected_hmac {
            bail!("Tuya v3.5 remote nonce HMAC verification failed");
        }

        let finish_hmac = hmac_sha256(local_key, &remote_nonce);
        let seq2 = self.next_seq();
        let finish_frame = encode_6699_v35(seq2, CMD_SESS_KEY_NEG_FINISH, &finish_hmac, local_key)?;
        self.stream.write_all(&finish_frame).await?;
        tokio::time::sleep(Duration::from_millis(50)).await;

        self.session_key = derive_session_key_v35(local_key, &local_nonce, &remote_nonce)?;
        Ok(())
    }

    async fn send_heartbeat(&mut self) -> Result<()> {
        let seq = self.next_seq();
        let frame = match self.version {
            TuyaVersion::V33 => encode_55aa_v33(seq, CMD_HEART_BEAT, &[]),
            TuyaVersion::V34 => encode_55aa_v34(seq, CMD_HEART_BEAT, &[], &self.session_key),
            TuyaVersion::V35 => encode_6699_v35(seq, CMD_HEART_BEAT, &[], &self.session_key)?,
        };
        self.stream.write_all(&frame).await?;
        Ok(())
    }

    async fn send_dp_query(&mut self) -> Result<()> {
        let seq = self.next_seq();
        let frame = match self.version {
            TuyaVersion::V33 => {
                let body = json!({
                    "gwId": self.device_id,
                    "devId": self.device_id,
                    "uid": self.device_id,
                    "t": unix_timestamp().to_string(),
                })
                .to_string();
                let enc = aes128_ecb_encrypt(&self.session_key, body.as_bytes());
                encode_55aa_v33(seq, CMD_DP_QUERY, &enc)
            }
            TuyaVersion::V34 => {
                let enc = aes128_ecb_encrypt(&self.session_key, b"{}");
                encode_55aa_v34(seq, CMD_DP_QUERY_NEW, &enc, &self.session_key)
            }
            TuyaVersion::V35 => encode_6699_v35(seq, CMD_DP_QUERY_NEW, b"{}", &self.session_key)?,
        };
        self.stream.write_all(&frame).await?;
        Ok(())
    }

    async fn send_update_dps(&mut self, dps: &[u32]) -> Result<()> {
        if dps.is_empty() {
            return Ok(());
        }
        let body = json!({ "dpId": dps }).to_string();
        let seq = self.next_seq();
        let frame = match self.version {
            TuyaVersion::V33 => {
                let enc = aes128_ecb_encrypt(&self.session_key, body.as_bytes());
                encode_55aa_v33(seq, CMD_UPDATEDPS, &enc)
            }
            TuyaVersion::V34 => {
                let enc = aes128_ecb_encrypt(&self.session_key, body.as_bytes());
                encode_55aa_v34(seq, CMD_UPDATEDPS, &enc, &self.session_key)
            }
            TuyaVersion::V35 => {
                encode_6699_v35(seq, CMD_UPDATEDPS, body.as_bytes(), &self.session_key)?
            }
        };
        self.stream.write_all(&frame).await?;
        Ok(())
    }

    async fn send_control(&mut self, dp_id: &str, value: Value) -> Result<()> {
        let mut dps = Map::new();
        dps.insert(dp_id.to_string(), value);
        let seq = self.next_seq();
        let frame = match self.version {
            TuyaVersion::V33 => {
                let body = json!({
                    "devId": self.device_id,
                    "uid": self.device_id,
                    "t": unix_timestamp().to_string(),
                    "dps": dps,
                })
                .to_string();
                let mut payload = Vec::with_capacity(15 + body.len() + 16);
                payload.extend_from_slice(&TuyaVersion::V33.version_header());
                payload.extend_from_slice(&aes128_ecb_encrypt(&self.session_key, body.as_bytes()));
                encode_55aa_v33(seq, CMD_CONTROL, &payload)
            }
            TuyaVersion::V34 => {
                let body = json!({
                    "protocol": 5,
                    "t": unix_timestamp(),
                    "data": { "dps": dps },
                })
                .to_string();
                let mut inner = Vec::with_capacity(15 + body.len());
                inner.extend_from_slice(&TuyaVersion::V34.version_header());
                inner.extend_from_slice(body.as_bytes());
                let enc = aes128_ecb_encrypt(&self.session_key, &inner);
                encode_55aa_v34(seq, CMD_CONTROL_NEW, &enc, &self.session_key)
            }
            TuyaVersion::V35 => {
                let body = json!({
                    "protocol": 5,
                    "t": unix_timestamp(),
                    "data": { "dps": dps },
                })
                .to_string();
                let mut inner = Vec::with_capacity(15 + body.len());
                inner.extend_from_slice(&TuyaVersion::V35.version_header());
                inner.extend_from_slice(body.as_bytes());
                encode_6699_v35(seq, CMD_CONTROL_NEW, &inner, &self.session_key)?
            }
        };
        self.stream.write_all(&frame).await?;
        Ok(())
    }

    async fn read_next_frame(&mut self) -> Result<Option<BTreeMap<String, Value>>> {
        let frame = read_frame(&mut self.stream, self.version, &self.session_key).await?;
        if frame.payload.is_empty() || frame.cmd == CMD_HEART_BEAT {
            return Ok(None);
        }
        if frame.retcode != 0 {
            debug!(
                cmd = frame.cmd,
                retcode = frame.retcode,
                "Tuya returned non-zero retcode"
            );
        }
        let plain = match self.version {
            TuyaVersion::V33 => {
                let raw = strip_version_header(&frame.payload, b"3.3");
                if raw.starts_with(b"{") {
                    raw.to_vec()
                } else {
                    aes128_ecb_decrypt(&self.session_key, raw)?
                }
            }
            TuyaVersion::V34 => {
                let dec = aes128_ecb_decrypt(&self.session_key, &frame.payload)?;
                strip_version_header(&dec, b"3.4").to_vec()
            }
            TuyaVersion::V35 => strip_version_header(&frame.payload, b"3.5").to_vec(),
        };
        if plain.is_empty() {
            return Ok(None);
        }
        Ok(extract_dps_map(&plain))
    }
}

fn strip_version_header<'a>(data: &'a [u8], ver: &[u8; 3]) -> &'a [u8] {
    if data.len() >= 15 && &data[..3] == ver {
        &data[15..]
    } else {
        data
    }
}

/// Extract the `"dps"` JSON object from either `{"dps": {...}}` or `{"data": {"dps": {...}}}`.
pub fn extract_dps_map(payload: &[u8]) -> Option<BTreeMap<String, Value>> {
    let text = std::str::from_utf8(payload).ok()?.trim();
    let start = text.find('{')?;
    let parsed: Value = serde_json::from_str(&text[start..]).ok()?;
    let dps_obj = parsed.get("dps").and_then(Value::as_object).or_else(|| {
        parsed
            .get("data")
            .and_then(|d| d.get("dps"))
            .and_then(Value::as_object)
    })?;
    let mut out = BTreeMap::new();
    for (k, v) in dps_obj {
        out.insert(k.clone(), v.clone());
    }
    Some(out)
}

/// Map a Tuya DPS map into `(external_device, TraitValues)` observations for `domusd`.
pub fn dps_to_observations(
    target: &TuyaDeviceTarget,
    dps: &BTreeMap<String, Value>,
) -> Vec<(String, Vec<TraitValue>)> {
    let mut out = Vec::new();
    let mut primary_values = Vec::new();

    if let Some(on) = dps.get(&target.switch_dp).and_then(Value::as_bool) {
        primary_values.push(TraitValue::Switchable { on });
    }

    let power_w = target
        .power_dp
        .as_deref()
        .and_then(|dp| dps.get(dp))
        .and_then(Value::as_f64)
        .map(|raw| raw * target.power_scale);
    let energy_kwh = target
        .energy_dp
        .as_deref()
        .and_then(|dp| dps.get(dp))
        .and_then(Value::as_f64)
        .map(|raw| raw * target.energy_scale);
    if power_w.is_some() || energy_kwh.is_some() {
        primary_values.push(TraitValue::EnergyMeter {
            power_w,
            energy_kwh,
        });
    }

    if !primary_values.is_empty() {
        out.push((target.id.clone(), primary_values));
    }

    // Also emit per-DP boolean observations (`<id>:dp<N>`) for multi-gang devices.
    for (dp_id, val) in dps {
        if let Some(on) = val.as_bool() {
            out.push((
                format!("{}:dp{dp_id}", target.id),
                vec![TraitValue::Switchable { on }],
            ));
        }
    }

    out
}

/// Spawn a persistent local LAN Tuya driver task and return its join handle + command handle.
pub fn spawn_tuya_driver(
    target: TuyaDeviceTarget,
    tx: mpsc::Sender<DriverEvent>,
) -> (tokio::task::JoinHandle<()>, TuyaCommandHandle) {
    let (cmd_tx, mut cmd_rx) = mpsc::channel::<TuyaCommandReq>(64);
    let handle = TuyaCommandHandle { tx: cmd_tx };

    let join = tokio::spawn(async move {
        let driver_name = format!("tuya:{}", target.id);
        let poll_secs = target.poll_interval_secs.max(5);
        let mut backoff_secs: u64 = 2;
        let mut discovered = false;
        let mut known_dps: BTreeMap<String, Value> = BTreeMap::new();

        loop {
            match TuyaSession::connect(&target).await {
                Ok(mut sess) => {
                    backoff_secs = 2;
                    let ver_str = sess.version.as_str();
                    info!(
                        target = %target.id,
                        host = %target.host,
                        port = target.port,
                        version = ver_str,
                        "connected to local Tuya device"
                    );
                    let now = Utc::now();
                    let _ = tx
                        .send(DriverEvent::Health(DriverHealth {
                            driver: driver_name.clone(),
                            status: DriverStatus::Healthy,
                            message: Some(format!(
                                "Tuya v{ver_str} connected at {}:{}",
                                target.host, target.port
                            )),
                            last_seen: now,
                        }))
                        .await;

                    if !discovered {
                        discovered = true;
                        let mut suggested_traits = vec![TraitKind::Switchable];
                        if target.power_dp.is_some() || target.energy_dp.is_some() {
                            suggested_traits.push(TraitKind::EnergyMeter);
                        }
                        let _ = tx
                            .send(DriverEvent::Discovery(DiscoveredDevice {
                                driver: "tuya".to_string(),
                                external_id: target.id.clone(),
                                name: format!("Tuya {}", target.id),
                                manufacturer: Some("Tuya".to_string()),
                                model: Some(format!("Tuya LAN v{ver_str}")),
                                suggested_traits,
                                first_seen: now,
                                last_seen: now,
                            }))
                            .await;
                    }

                    // Trigger initial DP query right after handshake (for v3.4/v3.5; harmless refresh for v3.3).
                    if let Err(err) = sess.send_dp_query().await {
                        warn!(target = %target.id, error = %err, "initial Tuya DP query failed");
                        continue;
                    }

                    let mut poll_ticker = tokio::time::interval(Duration::from_secs(poll_secs));
                    poll_ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                    // Skip the immediate tick since we just queried.
                    poll_ticker.tick().await;

                    let mut hb_ticker = tokio::time::interval(Duration::from_secs(10));
                    hb_ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                    hb_ticker.tick().await;

                    let mut dp_refresh_ids: Vec<u32> = Vec::new();
                    if let Some(dp) = target
                        .power_dp
                        .as_deref()
                        .and_then(|s| s.parse::<u32>().ok())
                    {
                        dp_refresh_ids.push(dp);
                    }
                    if let Some(dp) = target
                        .energy_dp
                        .as_deref()
                        .and_then(|s| s.parse::<u32>().ok())
                    {
                        dp_refresh_ids.push(dp);
                    }

                    let disconnect_err: anyhow::Error = loop {
                        tokio::select! {
                            frame_res = sess.read_next_frame() => {
                                match frame_res {
                                    Ok(Some(dps)) => {
                                        for (k, v) in dps {
                                            known_dps.insert(k, v);
                                        }
                                        for (ext_dev, vals) in dps_to_observations(&target, &known_dps) {
                                            let _ = tx.send(DriverEvent::Observation {
                                                driver: "tuya".to_string(),
                                                external_device: ext_dev,
                                                values: vals,
                                                quality: ValueQuality::Ok,
                                            }).await;
                                        }
                                    }
                                    Ok(None) => {}
                                    Err(err) => break err,
                                }
                            }
                            _ = hb_ticker.tick() => {
                                if let Err(err) = sess.send_heartbeat().await {
                                    break err;
                                }
                            }
                            _ = poll_ticker.tick() => {
                                if !dp_refresh_ids.is_empty()
                                    && let Err(err) = sess.send_update_dps(&dp_refresh_ids).await
                                {
                                    break err;
                                }
                                if let Err(err) = sess.send_dp_query().await {
                                    break err;
                                }
                            }
                            req = cmd_rx.recv() => {
                                match req {
                                    Some(req) => {
                                        let dp = req.dp_id.as_deref().unwrap_or(&target.switch_dp);
                                        let res = sess.send_control(dp, req.value.clone()).await;
                                        let failed = res.is_err();
                                        let _ = req.reply.send(res);
                                        if failed {
                                            break anyhow::anyhow!("Tuya control write failed");
                                        }
                                        // Follow up with a DP query shortly so state reflects immediately even on silent acks.
                                        let _ = sess.send_dp_query().await;
                                    }
                                    None => return,
                                }
                            }
                        }
                    };

                    warn!(
                        target = %target.id,
                        error = %disconnect_err,
                        "Tuya LAN connection lost; reconnecting"
                    );
                    let _ = tx
                        .send(DriverEvent::Health(DriverHealth {
                            driver: driver_name.clone(),
                            status: DriverStatus::Degraded,
                            message: Some(format!("disconnected: {disconnect_err}")),
                            last_seen: Utc::now(),
                        }))
                        .await;
                    let _ = tx
                        .send(DriverEvent::Observation {
                            driver: "tuya".to_string(),
                            external_device: target.id.clone(),
                            values: Vec::new(),
                            quality: ValueQuality::Unavailable,
                        })
                        .await;
                }
                Err(err) => {
                    warn!(
                        target = %target.id,
                        host = %target.host,
                        error = %err,
                        backoff_secs,
                        "failed to connect to local Tuya device"
                    );
                    let _ = tx
                        .send(DriverEvent::Health(DriverHealth {
                            driver: driver_name.clone(),
                            status: DriverStatus::Degraded,
                            message: Some(err.to_string()),
                            last_seen: Utc::now(),
                        }))
                        .await;
                    // Fail any queued commands immediately while disconnected.
                    while let Ok(req) = cmd_rx.try_recv() {
                        let _ = req.reply.send(Err(anyhow::anyhow!(
                            "Tuya device '{}' is offline",
                            target.id
                        )));
                    }
                }
            }

            tokio::time::sleep(Duration::from_secs(backoff_secs)).await;
            backoff_secs = (backoff_secs * 2).min(30);
        }
    });

    (join, handle)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    const TEST_KEY: [u8; 16] = *b"0123456789abcdef";

    #[test]
    fn parses_local_keys_and_device_selectors() {
        assert_eq!(parse_tuya_local_key("0123456789abcdef").unwrap(), TEST_KEY);
        assert_eq!(
            parse_tuya_local_key("30313233343536373839616263646566").unwrap(),
            TEST_KEY
        );
        assert!(parse_tuya_local_key("short").is_err());

        assert_eq!(
            parse_tuya_device_selector("towel_warmer"),
            ("towel_warmer", None)
        );
        assert_eq!(
            parse_tuya_device_selector("strip:dp2"),
            ("strip", Some("2"))
        );
        assert_eq!(parse_tuya_device_selector("strip:3"), ("strip", Some("3")));
    }

    #[test]
    fn maps_switch_and_energy_dps_observations() {
        let target = TuyaDeviceTarget {
            id: "towel_warmer".to_string(),
            host: "127.0.0.1".to_string(),
            port: 6668,
            device_id: "dev123".to_string(),
            local_key: TEST_KEY,
            version: TuyaVersionPref::Auto,
            poll_interval_secs: 15,
            switch_dp: "1".to_string(),
            power_dp: Some("19".to_string()),
            power_scale: 0.1,
            energy_dp: Some("17".to_string()),
            energy_scale: 0.01,
        };
        let dps = extract_dps_map(br#"{"dps":{"1":true,"19":1455,"17":250}}"#).unwrap();
        let obs = dps_to_observations(&target, &dps);
        let primary = obs.iter().find(|(id, _)| id == "towel_warmer").unwrap();
        assert_eq!(primary.1.len(), 2);
        assert_eq!(primary.1[0], TraitValue::Switchable { on: true });
        match primary.1[1] {
            TraitValue::EnergyMeter {
                power_w,
                energy_kwh,
            } => {
                assert!((power_w.unwrap() - 145.5).abs() < 0.001);
                assert!((energy_kwh.unwrap() - 2.5).abs() < 0.001);
            }
            _ => panic!("expected EnergyMeter"),
        }
        let dp1 = obs.iter().find(|(id, _)| id == "towel_warmer:dp1").unwrap();
        assert_eq!(dp1.1, vec![TraitValue::Switchable { on: true }]);
    }

    fn encode_55aa_v33_resp(seq: u32, cmd: u32, payload: &[u8]) -> Vec<u8> {
        let mut with_rc = Vec::with_capacity(4 + payload.len());
        with_rc.extend_from_slice(&0u32.to_be_bytes());
        with_rc.extend_from_slice(payload);
        encode_55aa_v33(seq, cmd, &with_rc)
    }

    fn encode_55aa_v34_resp(seq: u32, cmd: u32, payload: &[u8], key: &[u8; 16]) -> Vec<u8> {
        let mut with_rc = Vec::with_capacity(4 + payload.len());
        with_rc.extend_from_slice(&0u32.to_be_bytes());
        with_rc.extend_from_slice(payload);
        encode_55aa_v34(seq, cmd, &with_rc, key)
    }

    fn encode_6699_v35_resp(seq: u32, cmd: u32, plaintext: &[u8], key: &[u8; 16]) -> Vec<u8> {
        let mut with_rc = Vec::with_capacity(4 + plaintext.len());
        with_rc.extend_from_slice(&0u32.to_be_bytes());
        with_rc.extend_from_slice(plaintext);
        encode_6699_v35(seq, cmd, &with_rc, key).unwrap()
    }

    async fn read_client_55aa(
        stream: &mut TcpStream,
        version: TuyaVersion,
        key: &[u8; 16],
    ) -> (u32, Vec<u8>) {
        let mut hdr = [0u8; 16];
        stream.read_exact(&mut hdr).await.unwrap();
        assert_eq!(
            u32::from_be_bytes(hdr[0..4].try_into().unwrap()),
            PREFIX_55AA
        );
        let cmd = u32::from_be_bytes(hdr[8..12].try_into().unwrap());
        let len = u32::from_be_bytes(hdr[12..16].try_into().unwrap()) as usize;
        let mut body = vec![0u8; len];
        stream.read_exact(&mut body).await.unwrap();
        let payload = match version {
            TuyaVersion::V33 => body[..len - 8].to_vec(),
            TuyaVersion::V34 => {
                let end = len - 36;
                let mut check = Vec::with_capacity(16 + end);
                check.extend_from_slice(&hdr);
                check.extend_from_slice(&body[..end]);
                assert_eq!(&body[end..end + 32], &hmac_sha256(key, &check));
                body[..end].to_vec()
            }
            TuyaVersion::V35 => unreachable!(),
        };
        (cmd, payload)
    }

    async fn read_client_6699(stream: &mut TcpStream, key: &[u8; 16]) -> (u32, Vec<u8>) {
        let mut hdr = [0u8; 18];
        stream.read_exact(&mut hdr).await.unwrap();
        assert_eq!(
            u32::from_be_bytes(hdr[0..4].try_into().unwrap()),
            PREFIX_6699
        );
        let cmd = u32::from_be_bytes(hdr[10..14].try_into().unwrap());
        let len = u32::from_be_bytes(hdr[14..18].try_into().unwrap()) as usize;
        let mut body = vec![0u8; len + 4];
        stream.read_exact(&mut body).await.unwrap();
        let iv: [u8; 12] = body[0..12].try_into().unwrap();
        let ct = &body[12..len - 16];
        let tag: [u8; 16] = body[len - 16..len].try_into().unwrap();
        let plain = aes128_gcm_decrypt(key, &iv, &hdr[4..18], ct, &tag).unwrap();
        (cmd, plain)
    }

    #[tokio::test]
    async fn roundtrip_v33_query_and_control() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let (cmd, _) = read_client_55aa(&mut sock, TuyaVersion::V33, &TEST_KEY).await;
            assert_eq!(cmd, CMD_DP_QUERY);
            let enc = aes128_ecb_encrypt(&TEST_KEY, br#"{"dps":{"1":false}}"#);
            sock.write_all(&encode_55aa_v33_resp(1, CMD_DP_QUERY, &enc))
                .await
                .unwrap();

            let (cmd2, payload2) = read_client_55aa(&mut sock, TuyaVersion::V33, &TEST_KEY).await;
            assert_eq!(cmd2, CMD_CONTROL);
            assert_eq!(&payload2[..3], b"3.3");
            let dec = aes128_ecb_decrypt(&TEST_KEY, &payload2[15..]).unwrap();
            let v: Value = serde_json::from_slice(&dec).unwrap();
            assert_eq!(v["dps"]["1"], json!(true));
            let enc2 = aes128_ecb_encrypt(&TEST_KEY, br#"{"dps":{"1":true}}"#);
            let mut status_payload = Vec::new();
            status_payload.extend_from_slice(&TuyaVersion::V33.version_header());
            status_payload.extend_from_slice(&enc2);
            sock.write_all(&encode_55aa_v33_resp(2, CMD_STATUS, &status_payload))
                .await
                .unwrap();
        });

        let target = TuyaDeviceTarget {
            id: "plug".to_string(),
            host: "127.0.0.1".to_string(),
            port,
            device_id: "dev33".to_string(),
            local_key: TEST_KEY,
            version: TuyaVersionPref::Fixed(TuyaVersion::V33),
            poll_interval_secs: 60,
            switch_dp: "1".to_string(),
            power_dp: None,
            power_scale: 0.1,
            energy_dp: None,
            energy_scale: 0.01,
        };
        let mut sess = TuyaSession::connect(&target).await.unwrap();
        sess.send_control("1", Value::Bool(true)).await.unwrap();
        let dps = sess.read_next_frame().await.unwrap().unwrap();
        assert_eq!(dps.get("1"), Some(&Value::Bool(true)));
        server.await.unwrap();
    }

    #[tokio::test]
    async fn roundtrip_v34_handshake_query_and_control() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let (cmd, p1) = read_client_55aa(&mut sock, TuyaVersion::V34, &TEST_KEY).await;
            assert_eq!(cmd, CMD_SESS_KEY_NEG_START);
            let local_nonce: [u8; 16] = aes128_ecb_decrypt(&TEST_KEY, &p1)
                .unwrap()
                .try_into()
                .unwrap();
            let remote_nonce = *b"fedcba9876543210";
            let mut resp_plain = Vec::with_capacity(48);
            resp_plain.extend_from_slice(&remote_nonce);
            resp_plain.extend_from_slice(&hmac_sha256(&TEST_KEY, &local_nonce));
            let enc_resp = aes128_ecb_encrypt(&TEST_KEY, &resp_plain);
            sock.write_all(&encode_55aa_v34_resp(
                1,
                CMD_SESS_KEY_NEG_RESP,
                &enc_resp,
                &TEST_KEY,
            ))
            .await
            .unwrap();

            let (cmd_fin, p_fin) = read_client_55aa(&mut sock, TuyaVersion::V34, &TEST_KEY).await;
            assert_eq!(cmd_fin, CMD_SESS_KEY_NEG_FINISH);
            let fin_mac = aes128_ecb_decrypt(&TEST_KEY, &p_fin).unwrap();
            assert_eq!(fin_mac, hmac_sha256(&TEST_KEY, &remote_nonce));

            let sess_key = derive_session_key_v34(&TEST_KEY, &local_nonce, &remote_nonce);
            let (cmd_q, _) = read_client_55aa(&mut sock, TuyaVersion::V34, &sess_key).await;
            assert_eq!(cmd_q, CMD_DP_QUERY_NEW);
            let enc_q = aes128_ecb_encrypt(&sess_key, br#"{"dps":{"1":false}}"#);
            sock.write_all(&encode_55aa_v34_resp(
                2,
                CMD_DP_QUERY_NEW,
                &enc_q,
                &sess_key,
            ))
            .await
            .unwrap();

            let (cmd_c, p_c) = read_client_55aa(&mut sock, TuyaVersion::V34, &sess_key).await;
            assert_eq!(cmd_c, CMD_CONTROL_NEW);
            let dec_c = aes128_ecb_decrypt(&sess_key, &p_c).unwrap();
            assert_eq!(&dec_c[..3], b"3.4");
            let v: Value = serde_json::from_slice(&dec_c[15..]).unwrap();
            assert_eq!(v["data"]["dps"]["1"], json!(true));
        });

        let target = TuyaDeviceTarget {
            id: "plug34".to_string(),
            host: "127.0.0.1".to_string(),
            port,
            device_id: "dev34".to_string(),
            local_key: TEST_KEY,
            version: TuyaVersionPref::Fixed(TuyaVersion::V34),
            poll_interval_secs: 60,
            switch_dp: "1".to_string(),
            power_dp: None,
            power_scale: 0.1,
            energy_dp: None,
            energy_scale: 0.01,
        };
        let mut sess = TuyaSession::connect(&target).await.unwrap();
        sess.send_dp_query().await.unwrap();
        let dps = sess.read_next_frame().await.unwrap().unwrap();
        assert_eq!(dps.get("1"), Some(&Value::Bool(false)));
        sess.send_control("1", Value::Bool(true)).await.unwrap();
        server.await.unwrap();
    }

    #[tokio::test]
    async fn roundtrip_v35_handshake_query_and_control() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();

        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let (cmd, p1) = read_client_6699(&mut sock, &TEST_KEY).await;
            assert_eq!(cmd, CMD_SESS_KEY_NEG_START);
            let local_nonce: [u8; 16] = p1.try_into().unwrap();
            let remote_nonce = *b"fedcba9876543210";
            let mut resp_plain = Vec::with_capacity(48);
            resp_plain.extend_from_slice(&remote_nonce);
            resp_plain.extend_from_slice(&hmac_sha256(&TEST_KEY, &local_nonce));
            sock.write_all(&encode_6699_v35_resp(
                1,
                CMD_SESS_KEY_NEG_RESP,
                &resp_plain,
                &TEST_KEY,
            ))
            .await
            .unwrap();

            let (cmd_fin, fin_mac) = read_client_6699(&mut sock, &TEST_KEY).await;
            assert_eq!(cmd_fin, CMD_SESS_KEY_NEG_FINISH);
            assert_eq!(fin_mac, hmac_sha256(&TEST_KEY, &remote_nonce));

            let sess_key = derive_session_key_v35(&TEST_KEY, &local_nonce, &remote_nonce).unwrap();
            let (cmd_q, _) = read_client_6699(&mut sock, &sess_key).await;
            assert_eq!(cmd_q, CMD_DP_QUERY_NEW);
            sock.write_all(&encode_6699_v35_resp(
                2,
                CMD_DP_QUERY_NEW,
                br#"{"dps":{"1":true}}"#,
                &sess_key,
            ))
            .await
            .unwrap();

            let (cmd_c, p_c) = read_client_6699(&mut sock, &sess_key).await;
            assert_eq!(cmd_c, CMD_CONTROL_NEW);
            assert_eq!(&p_c[..3], b"3.5");
            let v: Value = serde_json::from_slice(&p_c[15..]).unwrap();
            assert_eq!(v["data"]["dps"]["1"], json!(false));
        });

        let target = TuyaDeviceTarget {
            id: "plug35".to_string(),
            host: "127.0.0.1".to_string(),
            port,
            device_id: "dev35".to_string(),
            local_key: TEST_KEY,
            version: TuyaVersionPref::Fixed(TuyaVersion::V35),
            poll_interval_secs: 60,
            switch_dp: "1".to_string(),
            power_dp: None,
            power_scale: 0.1,
            energy_dp: None,
            energy_scale: 0.01,
        };
        let mut sess = TuyaSession::connect(&target).await.unwrap();
        sess.send_dp_query().await.unwrap();
        let dps = sess.read_next_frame().await.unwrap().unwrap();
        assert_eq!(dps.get("1"), Some(&Value::Bool(true)));
        sess.send_control("1", Value::Bool(false)).await.unwrap();
        server.await.unwrap();
    }
}
