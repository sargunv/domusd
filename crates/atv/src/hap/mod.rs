//! HomeKit Accessory Protocol (HAP) pairing credentials, ChaCha20-Poly1305 cipher,
//! and 1024-byte framed encrypted TCP session shared by Companion Link and AirPlay 2.

pub mod srp;
pub mod tlv8;

use anyhow::{Result, bail};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Nonce};
use cipher::Array;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// Persistent HAP Ed25519 credentials (`ltpk:ltsk:atv_id:client_id` hex format,
/// 100% compatible with `pyatv` and Home Assistant's `apple_tv` storage).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HapCredentials {
    pub ltpk: [u8; 32],
    pub ltsk: [u8; 32],
    pub atv_id: Vec<u8>,
    pub client_id: Vec<u8>,
}

impl HapCredentials {
    /// Parse `pyatv` / Home Assistant colon-separated hex credential string.
    pub fn parse(raw: &str) -> Result<Self> {
        let parts: Vec<&str> = raw.trim().split(':').collect();
        if parts.len() != 4 {
            bail!(
                "HAP credentials must have 4 colon-separated hex fields (ltpk:ltsk:atv_id:client_id), got {}",
                parts.len()
            );
        }
        let ltpk_vec = hex::decode(parts[0])?;
        let ltsk_vec = hex::decode(parts[1])?;
        let atv_id = hex::decode(parts[2])?;
        let client_id = hex::decode(parts[3])?;
        let ltpk: [u8; 32] = ltpk_vec
            .try_into()
            .map_err(|_| anyhow::anyhow!("HAP ltpk must be 32 bytes"))?;
        let ltsk: [u8; 32] = ltsk_vec
            .try_into()
            .map_err(|_| anyhow::anyhow!("HAP ltsk must be 32 bytes"))?;
        Ok(Self {
            ltpk,
            ltsk,
            atv_id,
            client_id,
        })
    }

    /// Format as `pyatv`-compatible `ltpk:ltsk:atv_id:client_id` lowercase hex.
    pub fn to_credential_string(&self) -> String {
        format!(
            "{}:{}:{}:{}",
            hex::encode(self.ltpk),
            hex::encode(self.ltsk),
            hex::encode(&self.atv_id),
            hex::encode(&self.client_id),
        )
    }

    pub fn client_id_str(&self) -> String {
        String::from_utf8_lossy(&self.client_id).to_string()
    }
}

/// Bidirectional ChaCha20-Poly1305 cipher with counter nonces.
///
/// - `8-byte` nonce mode (`[0,0,0,0] || le_u64(counter)`): HAP Pair-Setup, Pair-Verify, AirPlay 2 channels.
/// - `12-byte` nonce mode (`le_u64(counter) || [0,0,0,0]`): Companion Link encrypted frames.
pub struct HapCipher {
    out_cipher: ChaCha20Poly1305,
    in_cipher: ChaCha20Poly1305,
    out_counter: u64,
    in_counter: u64,
    nonce_12byte_le: bool,
}

impl HapCipher {
    pub fn new_8byte_nonce(out_key: [u8; 32], in_key: [u8; 32]) -> Self {
        Self {
            out_cipher: ChaCha20Poly1305::new(&Array::from(out_key)),
            in_cipher: ChaCha20Poly1305::new(&Array::from(in_key)),
            out_counter: 0,
            in_counter: 0,
            nonce_12byte_le: false,
        }
    }

    pub fn new_12byte_nonce(out_key: [u8; 32], in_key: [u8; 32]) -> Self {
        Self {
            out_cipher: ChaCha20Poly1305::new(&Array::from(out_key)),
            in_cipher: ChaCha20Poly1305::new(&Array::from(in_key)),
            out_counter: 0,
            in_counter: 0,
            nonce_12byte_le: true,
        }
    }

    fn counter_nonce(&self, counter: u64) -> [u8; 12] {
        let mut nonce = [0u8; 12];
        if self.nonce_12byte_le {
            nonce[..8].copy_from_slice(&counter.to_le_bytes());
        } else {
            nonce[4..12].copy_from_slice(&counter.to_le_bytes());
        }
        nonce
    }

    fn pad_explicit_nonce(raw: &[u8]) -> [u8; 12] {
        let mut nonce = [0u8; 12];
        if raw.len() >= 12 {
            nonce.copy_from_slice(&raw[..12]);
        } else {
            let start = 12 - raw.len();
            nonce[start..].copy_from_slice(raw);
        }
        nonce
    }

    pub fn encrypt(&mut self, plaintext: &[u8], aad: &[u8]) -> Result<Vec<u8>> {
        let n = self.counter_nonce(self.out_counter);
        self.out_counter = self.out_counter.wrapping_add(1);
        self.out_cipher
            .encrypt(
                &Nonce::from(n),
                Payload {
                    msg: plaintext,
                    aad,
                },
            )
            .map_err(|_| anyhow::anyhow!("HAP ChaCha20-Poly1305 encrypt failed"))
    }

    pub fn decrypt(&mut self, ciphertext: &[u8], aad: &[u8]) -> Result<Vec<u8>> {
        let n = self.counter_nonce(self.in_counter);
        self.in_counter = self.in_counter.wrapping_add(1);
        self.in_cipher
            .decrypt(
                &Nonce::from(n),
                Payload {
                    msg: ciphertext,
                    aad,
                },
            )
            .map_err(|_| anyhow::anyhow!("HAP ChaCha20-Poly1305 decrypt failed"))
    }

    pub fn encrypt_with_nonce(
        &mut self,
        plaintext: &[u8],
        nonce_bytes: &[u8],
        aad: &[u8],
    ) -> Result<Vec<u8>> {
        let n = Self::pad_explicit_nonce(nonce_bytes);
        self.out_cipher
            .encrypt(
                &Nonce::from(n),
                Payload {
                    msg: plaintext,
                    aad,
                },
            )
            .map_err(|_| anyhow::anyhow!("HAP ChaCha20-Poly1305 encrypt failed"))
    }

    pub fn decrypt_with_nonce(
        &mut self,
        ciphertext: &[u8],
        nonce_bytes: &[u8],
        aad: &[u8],
    ) -> Result<Vec<u8>> {
        let n = Self::pad_explicit_nonce(nonce_bytes);
        self.in_cipher
            .decrypt(
                &Nonce::from(n),
                Payload {
                    msg: ciphertext,
                    aad,
                },
            )
            .map_err(|_| anyhow::anyhow!("HAP ChaCha20-Poly1305 decrypt failed"))
    }
}

/// HAP-IP 1024-byte framed encrypted TCP stream (used by AirPlay 2 control,
/// event, and data channels after Pair-Verify).
pub struct HapStream {
    stream: TcpStream,
    cipher: Option<HapCipher>,
    read_buf: Vec<u8>,
}

impl HapStream {
    pub fn new(stream: TcpStream) -> Self {
        Self {
            stream,
            cipher: None,
            read_buf: Vec::new(),
        }
    }

    pub fn enable_encryption(&mut self, out_key: [u8; 32], in_key: [u8; 32]) {
        self.cipher = Some(HapCipher::new_8byte_nonce(out_key, in_key));
    }

    pub fn local_ip(&self) -> String {
        self.stream
            .local_addr()
            .map(|a| a.ip().to_string())
            .unwrap_or_else(|_| "127.0.0.1".to_string())
    }

    pub fn peer_ip(&self) -> String {
        self.stream
            .peer_addr()
            .map(|a| a.ip().to_string())
            .unwrap_or_else(|_| "127.0.0.1".to_string())
    }

    pub async fn write_all_encrypted(&mut self, data: &[u8]) -> Result<()> {
        let Some(ref mut cipher) = self.cipher else {
            self.stream.write_all(data).await?;
            return Ok(());
        };
        let mut out = Vec::with_capacity(data.len() + (data.len() / 1024 + 1) * 18);
        for chunk in data.chunks(1024) {
            let len_bytes = (chunk.len() as u16).to_le_bytes();
            let enc = cipher.encrypt(chunk, &len_bytes)?;
            out.extend_from_slice(&len_bytes);
            out.extend_from_slice(&enc);
        }
        self.stream.write_all(&out).await?;
        Ok(())
    }

    /// Read at least one decrypted chunk into `self.read_buf` and return the number of bytes added.
    pub async fn read_more(&mut self) -> Result<usize> {
        if let Some(ref mut cipher) = self.cipher {
            let mut len_bytes = [0u8; 2];
            self.stream.read_exact(&mut len_bytes).await?;
            let plain_len = usize::from(u16::from_le_bytes(len_bytes));
            let mut block = vec![0u8; plain_len + 16];
            self.stream.read_exact(&mut block).await?;
            let plain = cipher.decrypt(&block, &len_bytes)?;
            let n = plain.len();
            self.read_buf.extend_from_slice(&plain);
            Ok(n)
        } else {
            let mut tmp = [0u8; 4096];
            let n = self.stream.read(&mut tmp).await?;
            if n == 0 {
                bail!("EOF on HAP stream");
            }
            self.read_buf.extend_from_slice(&tmp[..n]);
            Ok(n)
        }
    }

    pub fn buffer(&self) -> &[u8] {
        &self.read_buf
    }

    pub fn drain_prefix(&mut self, n: usize) -> Vec<u8> {
        self.read_buf.drain(..n).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_hap_credentials_string() {
        let creds = HapCredentials {
            ltpk: [0x11; 32],
            ltsk: [0x22; 32],
            atv_id: b"AA:BB:CC:DD:EE:FF".to_vec(),
            client_id: b"12345678-1234-1234-1234-1234567890ab".to_vec(),
        };
        let encoded = creds.to_credential_string();
        let parsed = HapCredentials::parse(&encoded).unwrap();
        assert_eq!(parsed, creds);
    }

    #[test]
    fn roundtrip_chacha20_8byte_and_12byte_nonces() {
        let key = [0x42; 32];
        let mut c1 = HapCipher::new_8byte_nonce(key, key);
        let ct1 = c1.encrypt(b"hello hap", b"aad1").unwrap();
        assert_eq!(c1.decrypt(&ct1, b"aad1").unwrap(), b"hello hap");

        let mut c2 = HapCipher::new_12byte_nonce(key, key);
        let ct2 = c2.encrypt(b"hello companion", b"hdr4").unwrap();
        assert_eq!(c2.decrypt(&ct2, b"hdr4").unwrap(), b"hello companion");
    }
}
