//! Apple OPACK binary serialization format used by Companion Link and HAP pairing.

use std::collections::BTreeMap;

use anyhow::{Result, bail};
use uuid::Uuid;

/// Dynamically typed OPACK value.
#[derive(Debug, Clone, PartialEq)]
pub enum OpackValue {
    Null,
    Bool(bool),
    Int(i64),
    Uint(u64),
    Float(f64),
    Uuid(Uuid),
    String(String),
    Bytes(Vec<u8>),
    Array(Vec<OpackValue>),
    /// Preserves insertion order (matches Apple/pyatv OPACK dict encoding).
    Dict(Vec<(OpackValue, OpackValue)>),
}

impl OpackValue {
    pub fn dict<I, K, V>(iter: I) -> Self
    where
        I: IntoIterator<Item = (K, V)>,
        K: Into<OpackValue>,
        V: Into<OpackValue>,
    {
        Self::Dict(
            iter.into_iter()
                .map(|(k, v)| (k.into(), v.into()))
                .collect(),
        )
    }

    pub fn as_dict(&self) -> Option<&[(OpackValue, OpackValue)]> {
        match self {
            Self::Dict(entries) => Some(entries),
            _ => None,
        }
    }

    pub fn get(&self, key: &str) -> Option<&OpackValue> {
        self.as_dict()?.iter().find_map(|(k, v)| match k {
            OpackValue::String(s) if s == key => Some(v),
            _ => None,
        })
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            Self::Bytes(b) => Some(b.as_slice()),
            _ => None,
        }
    }

    pub fn as_u64(&self) -> Option<u64> {
        match self {
            Self::Uint(u) => Some(*u),
            Self::Int(i) if *i >= 0 => Some(*i as u64),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Self::Int(i) => Some(*i),
            Self::Uint(u) => i64::try_from(*u).ok(),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Float(f) if f.is_finite() => Some(*f),
            Self::Int(i) => Some(*i as f64),
            Self::Uint(u) => Some(*u as f64),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_string_map(&self) -> Option<BTreeMap<String, String>> {
        let entries = self.as_dict()?;
        let mut out = BTreeMap::new();
        for (k, v) in entries {
            if let (Some(ks), Some(vs)) = (k.as_str(), v.as_str()) {
                out.insert(ks.to_string(), vs.to_string());
            }
        }
        Some(out)
    }
}

impl From<bool> for OpackValue {
    fn from(v: bool) -> Self {
        Self::Bool(v)
    }
}

impl From<i64> for OpackValue {
    fn from(v: i64) -> Self {
        if v >= 0 {
            Self::Uint(v as u64)
        } else {
            Self::Int(v)
        }
    }
}

impl From<i32> for OpackValue {
    fn from(v: i32) -> Self {
        Self::from(i64::from(v))
    }
}

impl From<u32> for OpackValue {
    fn from(v: u32) -> Self {
        Self::Uint(u64::from(v))
    }
}

impl From<u64> for OpackValue {
    fn from(v: u64) -> Self {
        Self::Uint(v)
    }
}

impl From<f64> for OpackValue {
    fn from(v: f64) -> Self {
        Self::Float(v)
    }
}

impl From<f32> for OpackValue {
    fn from(v: f32) -> Self {
        Self::Float(f64::from(v))
    }
}

impl From<&str> for OpackValue {
    fn from(v: &str) -> Self {
        Self::String(v.to_string())
    }
}

impl From<String> for OpackValue {
    fn from(v: String) -> Self {
        Self::String(v)
    }
}

impl From<Vec<u8>> for OpackValue {
    fn from(v: Vec<u8>) -> Self {
        Self::Bytes(v)
    }
}

impl From<&[u8]> for OpackValue {
    fn from(v: &[u8]) -> Self {
        Self::Bytes(v.to_vec())
    }
}

impl From<Uuid> for OpackValue {
    fn from(v: Uuid) -> Self {
        Self::Uuid(v)
    }
}

impl From<Vec<OpackValue>> for OpackValue {
    fn from(v: Vec<OpackValue>) -> Self {
        Self::Array(v)
    }
}

/// Encode an `OpackValue` into OPACK binary wire format.
pub fn pack(value: &OpackValue) -> Vec<u8> {
    let mut table: Vec<Vec<u8>> = Vec::new();
    pack_inner(value, &mut table)
}

fn pack_inner(value: &OpackValue, table: &mut Vec<Vec<u8>>) -> Vec<u8> {
    let mut encoded = match value {
        OpackValue::Null => vec![0x04],
        OpackValue::Bool(true) => vec![0x01],
        OpackValue::Bool(false) => vec![0x02],
        OpackValue::Uuid(u) => {
            let mut buf = Vec::with_capacity(17);
            buf.push(0x05);
            buf.extend_from_slice(u.as_bytes());
            buf
        }
        OpackValue::Int(v) => encode_uint(*v as u64),
        OpackValue::Uint(v) => encode_uint(*v),
        OpackValue::Float(f) => {
            let mut buf = Vec::with_capacity(9);
            buf.push(0x36);
            buf.extend_from_slice(&f.to_le_bytes());
            buf
        }
        OpackValue::String(s) => {
            let bytes = s.as_bytes();
            let len = bytes.len();
            let mut buf = Vec::with_capacity(len + 5);
            if len <= 0x20 {
                buf.push(0x40 + len as u8);
            } else if len <= 0xFF {
                buf.push(0x61);
                buf.push(len as u8);
            } else if len <= 0xFFFF {
                buf.push(0x62);
                buf.extend_from_slice(&(len as u16).to_le_bytes());
            } else if len <= 0xFF_FFFF {
                buf.push(0x63);
                buf.extend_from_slice(&(len as u32).to_le_bytes()[..3]);
            } else {
                buf.push(0x64);
                buf.extend_from_slice(&(len as u32).to_le_bytes());
            }
            buf.extend_from_slice(bytes);
            buf
        }
        OpackValue::Bytes(bytes) => {
            let len = bytes.len();
            let mut buf = Vec::with_capacity(len + 9);
            if len <= 0x20 {
                buf.push(0x70 + len as u8);
            } else if len <= 0xFF {
                buf.push(0x91);
                buf.push(len as u8);
            } else if len <= 0xFFFF {
                buf.push(0x92);
                buf.extend_from_slice(&(len as u16).to_le_bytes());
            } else if len <= u32::MAX as usize {
                buf.push(0x93);
                buf.extend_from_slice(&(len as u32).to_le_bytes());
            } else {
                buf.push(0x94);
                buf.extend_from_slice(&(len as u64).to_le_bytes());
            }
            buf.extend_from_slice(bytes);
            buf
        }
        OpackValue::Array(items) => {
            let mut buf = Vec::new();
            buf.push(0xD0 + items.len().min(0x0F) as u8);
            for item in items {
                buf.extend_from_slice(&pack_inner(item, table));
            }
            if items.len() >= 0x0F {
                buf.push(0x03);
            }
            return buf;
        }
        OpackValue::Dict(entries) => {
            let mut buf = Vec::new();
            buf.push(0xE0 + entries.len().min(0x0F) as u8);
            for (k, v) in entries {
                buf.extend_from_slice(&pack_inner(k, table));
                buf.extend_from_slice(&pack_inner(v, table));
            }
            if entries.len() >= 0x0F {
                buf.push(0x03);
            }
            return buf;
        }
    };

    if let Some(idx) = table.iter().position(|existing| existing == &encoded) {
        encoded = if idx < 0x21 {
            vec![0xA0 + idx as u8]
        } else if idx <= 0xFF {
            vec![0xC1, idx as u8]
        } else if idx <= 0xFFFF {
            let mut b = vec![0xC2];
            b.extend_from_slice(&(idx as u16).to_le_bytes());
            b
        } else {
            let mut b = vec![0xC3];
            b.extend_from_slice(&(idx as u32).to_le_bytes());
            b
        };
    } else if encoded.len() > 1 {
        table.push(encoded.clone());
    }

    encoded
}

fn encode_uint(v: u64) -> Vec<u8> {
    if v < 0x28 {
        vec![(v as u8) + 8]
    } else if v <= 0xFF {
        vec![0x30, v as u8]
    } else if v <= 0xFFFF {
        let mut b = Vec::with_capacity(3);
        b.push(0x31);
        b.extend_from_slice(&(v as u16).to_le_bytes());
        b
    } else if v <= 0xFFFF_FFFF {
        let mut b = Vec::with_capacity(5);
        b.push(0x32);
        b.extend_from_slice(&(v as u32).to_le_bytes());
        b
    } else {
        let mut b = Vec::with_capacity(9);
        b.push(0x33);
        b.extend_from_slice(&v.to_le_bytes());
        b
    }
}

/// Decode an OPACK binary buffer into `(OpackValue, remaining_bytes)`.
pub fn unpack(data: &[u8]) -> Result<(OpackValue, &[u8])> {
    let mut table: Vec<OpackValue> = Vec::new();
    unpack_inner(data, &mut table)
}

fn read_le_uint(slice: &[u8]) -> u64 {
    let mut bytes = [0u8; 8];
    bytes[..slice.len()].copy_from_slice(slice);
    u64::from_le_bytes(bytes)
}

fn unpack_inner<'a>(data: &'a [u8], table: &mut Vec<OpackValue>) -> Result<(OpackValue, &'a [u8])> {
    let Some(&tag) = data.first() else {
        bail!("unexpected EOF in OPACK payload");
    };
    let mut add_to_table = true;
    let (value, rest): (OpackValue, &'a [u8]) = match tag {
        0x01 => {
            add_to_table = false;
            (OpackValue::Bool(true), &data[1..])
        }
        0x02 => {
            add_to_table = false;
            (OpackValue::Bool(false), &data[1..])
        }
        0x04 => {
            add_to_table = false;
            (OpackValue::Null, &data[1..])
        }
        0x05 => {
            if data.len() < 17 {
                bail!("truncated OPACK UUID");
            }
            let bytes: [u8; 16] = data[1..17].try_into().unwrap();
            (OpackValue::Uuid(Uuid::from_bytes(bytes)), &data[17..])
        }
        0x06 => {
            // Apple absolute time (8-byte little-endian)
            if data.len() < 9 {
                bail!("truncated OPACK timestamp");
            }
            let raw = u64::from_le_bytes(data[1..9].try_into().unwrap());
            (OpackValue::Uint(raw), &data[9..])
        }
        0x08..=0x2F => {
            add_to_table = false;
            (OpackValue::Uint(u64::from(tag - 8)), &data[1..])
        }
        0x30..=0x33 => {
            let nbytes = 1usize << (tag & 0x0F);
            if data.len() < 1 + nbytes {
                bail!("truncated OPACK integer (expected {nbytes} bytes)");
            }
            let v = read_le_uint(&data[1..1 + nbytes]);
            (OpackValue::Uint(v), &data[1 + nbytes..])
        }
        0x35 => {
            if data.len() < 5 {
                bail!("truncated OPACK f32");
            }
            let f = f32::from_le_bytes(data[1..5].try_into().unwrap());
            (OpackValue::Float(f64::from(f)), &data[5..])
        }
        0x36 => {
            if data.len() < 9 {
                bail!("truncated OPACK f64");
            }
            let f = f64::from_le_bytes(data[1..9].try_into().unwrap());
            (OpackValue::Float(f), &data[9..])
        }
        0x40..=0x60 => {
            let len = usize::from(tag - 0x40);
            if data.len() < 1 + len {
                bail!("truncated OPACK short string");
            }
            let s = std::str::from_utf8(&data[1..1 + len])?.to_string();
            (OpackValue::String(s), &data[1 + len..])
        }
        0x61..=0x64 => {
            let len_bytes = usize::from(tag & 0x0F);
            if data.len() < 1 + len_bytes {
                bail!("truncated OPACK string length");
            }
            let len = read_le_uint(&data[1..1 + len_bytes]) as usize;
            if data.len() < 1 + len_bytes + len {
                bail!("truncated OPACK string body");
            }
            let s = std::str::from_utf8(&data[1 + len_bytes..1 + len_bytes + len])?.to_string();
            (OpackValue::String(s), &data[1 + len_bytes + len..])
        }
        0x70..=0x90 => {
            let len = usize::from(tag - 0x70);
            if data.len() < 1 + len {
                bail!("truncated OPACK short bytes");
            }
            (
                OpackValue::Bytes(data[1..1 + len].to_vec()),
                &data[1 + len..],
            )
        }
        0x91..=0x94 => {
            let len_bytes = 1usize << ((tag & 0x0F) - 1);
            if data.len() < 1 + len_bytes {
                bail!("truncated OPACK bytes length");
            }
            let len = read_le_uint(&data[1..1 + len_bytes]) as usize;
            if data.len() < 1 + len_bytes + len {
                bail!("truncated OPACK bytes body");
            }
            (
                OpackValue::Bytes(data[1 + len_bytes..1 + len_bytes + len].to_vec()),
                &data[1 + len_bytes + len..],
            )
        }
        0xA0..=0xC0 => {
            add_to_table = false;
            let idx = usize::from(tag - 0xA0);
            let Some(v) = table.get(idx).cloned() else {
                bail!(
                    "OPACK back-reference index {idx} out of bounds ({})",
                    table.len()
                );
            };
            (v, &data[1..])
        }
        0xC1..=0xC4 => {
            add_to_table = false;
            let len_bytes = usize::from(tag - 0xC0);
            if data.len() < 1 + len_bytes {
                bail!("truncated OPACK extended back-reference");
            }
            let idx = read_le_uint(&data[1..1 + len_bytes]) as usize;
            let Some(v) = table.get(idx).cloned() else {
                bail!(
                    "OPACK back-reference index {idx} out of bounds ({})",
                    table.len()
                );
            };
            (v, &data[1 + len_bytes..])
        }
        0xD0..=0xDF => {
            add_to_table = false;
            let count = usize::from(tag & 0x0F);
            let mut ptr = &data[1..];
            let mut out = Vec::new();
            if count == 0x0F {
                loop {
                    let Some(&next) = ptr.first() else {
                        bail!("unterminated OPACK array");
                    };
                    if next == 0x03 {
                        ptr = &ptr[1..];
                        break;
                    }
                    let (item, next_ptr) = unpack_inner(ptr, table)?;
                    out.push(item);
                    ptr = next_ptr;
                }
            } else {
                for _ in 0..count {
                    let (item, next_ptr) = unpack_inner(ptr, table)?;
                    out.push(item);
                    ptr = next_ptr;
                }
            }
            (OpackValue::Array(out), ptr)
        }
        0xE0..=0xEF => {
            add_to_table = false;
            let count = usize::from(tag & 0x0F);
            let mut ptr = &data[1..];
            let mut out = Vec::new();
            if count == 0x0F {
                loop {
                    let Some(&next) = ptr.first() else {
                        bail!("unterminated OPACK dict");
                    };
                    if next == 0x03 {
                        ptr = &ptr[1..];
                        break;
                    }
                    let (k, p1) = unpack_inner(ptr, table)?;
                    let (v, p2) = unpack_inner(p1, table)?;
                    out.push((k, v));
                    ptr = p2;
                }
            } else {
                for _ in 0..count {
                    let (k, p1) = unpack_inner(ptr, table)?;
                    let (v, p2) = unpack_inner(p1, table)?;
                    out.push((k, v));
                    ptr = p2;
                }
            }
            (OpackValue::Dict(out), ptr)
        }
        other => bail!("unsupported OPACK tag byte {other:#04x}"),
    };

    if add_to_table && !table.contains(&value) {
        table.push(value.clone());
    }

    Ok((value, rest))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_opack_nested_dict_and_backrefs() {
        let msg = OpackValue::dict([
            ("_i", OpackValue::from("_systemInfo")),
            ("_t", OpackValue::from(2u32)),
            ("_x", OpackValue::from(12345u32)),
            (
                "_c",
                OpackValue::dict([
                    ("name", OpackValue::from("domusd")),
                    ("model", OpackValue::from("domusd")), // triggers back-ref!
                    ("flag", OpackValue::from(true)),
                    ("bytes", OpackValue::from(vec![1u8, 2, 3, 4])),
                    (
                        "list",
                        OpackValue::Array(vec![OpackValue::from("a"), OpackValue::from("a")]),
                    ),
                ]),
            ),
        ]);

        let bytes = pack(&msg);
        let (decoded, rest) = unpack(&bytes).unwrap();
        assert!(rest.is_empty());
        assert_eq!(decoded, msg);
    }

    #[test]
    fn roundtrip_large_dict_with_sentinel() {
        let entries: Vec<(OpackValue, OpackValue)> = (0..20)
            .map(|i| {
                (
                    OpackValue::from(format!("key_{i}")),
                    OpackValue::from(i as u64),
                )
            })
            .collect();
        let dict = OpackValue::Dict(entries);
        let bytes = pack(&dict);
        assert_eq!(bytes[0], 0xEF);
        assert_eq!(*bytes.last().unwrap(), 0x03);
        let (decoded, rest) = unpack(&bytes).unwrap();
        assert!(rest.is_empty());
        assert_eq!(decoded, dict);
    }

    #[test]
    fn roundtrip_negative_floats_and_signed_ints() {
        let msg = OpackValue::dict([
            ("_skpS", OpackValue::from(-15.5f64)),
            ("_vol", OpackValue::from(0.75f32)),
            ("neg", OpackValue::from(-42i64)),
        ]);
        let bytes = pack(&msg);
        let (decoded, rest) = unpack(&bytes).unwrap();
        assert!(rest.is_empty());
        assert_eq!(
            decoded.get("_skpS").and_then(OpackValue::as_f64),
            Some(-15.5)
        );
        assert_eq!(decoded.get("_vol").and_then(OpackValue::as_f64), Some(0.75));
        assert_eq!(
            decoded.get("neg").and_then(OpackValue::as_u64),
            Some((-42i64) as u64)
        );
    }
}
