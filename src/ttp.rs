//! Tobii Transfer Protocol (TTP) packet framing, reassembly, and TLV codec.
//!
//! Verified against `FUN_1403af650` (RX) and `FUN_1403afb50` (TX) for the
//! 24-byte header + 2-byte `0x0000` payload prefix, `FUN_1403afc40`/`0x1403b0700`
//! (writers), and `FUN_1402cc1c0`/`0x1402ce2a0` (TLV decoders) in
//! `platform_runtime_IS5LEYETRACKER5_service.exe`.

use crate::verified;
use crate::{DriverError, Result};
use serde::Serialize;

/// 24-byte big-endian TTP header size.
pub const TTP_HEADER_LEN: usize = 24;

/// 2-byte big-endian `0x0000` payload prefix inserted after the 24-byte header when `payload_len > 0`.
pub const TTP_PREFIX_LEN: usize = 2;

/// Fixed-point Q16.16 scale factor (`1 << 16`, `FUN_1403afe10`).
pub const Q16_16_SCALE: f64 = 65_536.0;

/// Fixed-point Q22.42 scale factor (`1 << 42`, `FUN_1403afea0`).
pub const Q22_42_SCALE: f64 = 4_398_046_511_104.0;

/// Standard composite TLV tags observed in commands and streams.
pub const TAG_STREAM_COLUMN: u32 = 0x0002_0BB9;
pub const TAG_VEC2_F64: u32 = 0x0002_1F40;
pub const TAG_VEC3_F64: u32 = 0x0003_1F41;
pub const TAG_VEC3_F32: u32 = 0x0003_1F42;
pub const TAG_PAIR_START: u32 = 0x0001_0001;
pub const TAG_PAIR_END: u32 = 0x0001_0002;
pub const TAG_TIMESTAMP: u32 = 0x0004_0000;

/// 32-bit big-endian TTP message type discriminator (`FUN_1402cb510`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum MessageType {
    Request = 0x51,      // 'Q'
    Response = 0x52,     // 'R'
    Stream = 0x53,       // 'S'
    Notification = 0x4E, // 'N'
    Log = 0x4C,          // 'L'
    Close = 0x43,        // 'C'
}

impl MessageType {
    pub fn from_u32(v: u32) -> Option<Self> {
        match v {
            0x51 => Some(Self::Request),
            0x52 => Some(Self::Response),
            0x53 => Some(Self::Stream),
            0x4E => Some(Self::Notification),
            0x4C => Some(Self::Log),
            0x43 => Some(Self::Close),
            _ => None,
        }
    }
}

/// Decoded 24-byte TTP packet header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TtpHeader {
    pub msg_type_raw: u32,
    pub seq_id: u32,
    pub flags: u32,
    pub opcode: u32,
    pub status: u32,
    pub payload_len: u32,
}

impl TtpHeader {
    pub fn msg_type(&self) -> Option<MessageType> {
        MessageType::from_u32(self.msg_type_raw)
    }

    pub fn to_bytes(&self) -> [u8; TTP_HEADER_LEN] {
        let mut buf = [0u8; TTP_HEADER_LEN];
        buf[0..4].copy_from_slice(&self.msg_type_raw.to_be_bytes());
        buf[4..8].copy_from_slice(&self.seq_id.to_be_bytes());
        buf[8..12].copy_from_slice(&self.flags.to_be_bytes());
        buf[12..16].copy_from_slice(&self.opcode.to_be_bytes());
        buf[16..20].copy_from_slice(&self.status.to_be_bytes());
        buf[20..24].copy_from_slice(&self.payload_len.to_be_bytes());
        buf
    }

    pub fn parse(buf: &[u8]) -> Result<Self> {
        if buf.len() < TTP_HEADER_LEN {
            return Err(DriverError::Protocol("truncated TTP header".into()));
        }
        Ok(Self {
            msg_type_raw: u32::from_be_bytes(buf[0..4].try_into().unwrap()),
            seq_id: u32::from_be_bytes(buf[4..8].try_into().unwrap()),
            flags: u32::from_be_bytes(buf[8..12].try_into().unwrap()),
            opcode: u32::from_be_bytes(buf[12..16].try_into().unwrap()),
            status: u32::from_be_bytes(buf[16..20].try_into().unwrap()),
            payload_len: u32::from_be_bytes(buf[20..24].try_into().unwrap()),
        })
    }
}

/// Complete TTP packet with header and TLV body (with 2-byte `0x0000` prefix stripped).
#[derive(Debug, Clone, PartialEq)]
pub struct TtpPacket {
    pub header: TtpHeader,
    pub body: Vec<u8>,
}

impl TtpPacket {
    /// Encode a TTP request/packet into wire bytes.
    pub fn encode(msg_type: MessageType, seq_id: u32, flags: u32, opcode: u32, body: &[u8]) -> Vec<u8> {
        let payload_len = if body.len() <= 16_777_213 {
            verified::ttp_payload_len(body.len()) as u32
        } else {
            (TTP_PREFIX_LEN + body.len()) as u32
        };
        let header = TtpHeader {
            msg_type_raw: msg_type as u32,
            seq_id,
            flags,
            opcode,
            status: 0,
            payload_len,
        };
        let mut out = Vec::with_capacity(TTP_HEADER_LEN + payload_len as usize);
        out.extend_from_slice(&header.to_bytes());
        if !body.is_empty() {
            out.extend_from_slice(&[0u8, 0u8]);
            out.extend_from_slice(body);
        }
        out
    }

    pub fn decode_tlvs(&self) -> Result<Vec<TlvItem>> {
        decode_tlvs(&self.body)
    }
}

/// Streaming reassembler turning arbitrary-sized SCP channel chunks into complete `TtpPacket`s.
#[derive(Debug, Default)]
pub struct TtpReassembler {
    buf: Vec<u8>,
}

impl TtpReassembler {
    pub fn new() -> Self {
        Self { buf: Vec::new() }
    }

    pub fn push_bytes(&mut self, data: &[u8]) {
        self.buf.extend_from_slice(data);
    }

    /// Pop the next complete packet if enough bytes have arrived.
    pub fn next_packet(&mut self) -> Result<Option<TtpPacket>> {
        if self.buf.len() < TTP_HEADER_LEN {
            return Ok(None);
        }
        let header = TtpHeader::parse(&self.buf)?;
        let plen = header.payload_len as usize;
        // Sanity check to prevent runaway allocation on corrupt input
        if !verified::ttp_payload_len_valid(header.payload_len) && plen > 16 * 1024 * 1024 {
            self.buf.clear();
            return Err(DriverError::Protocol(format!(
                "unreasonable TTP payload_len {plen}"
            )));
        }
        let total = TTP_HEADER_LEN + plen;
        if self.buf.len() < total {
            return Ok(None);
        }

        let body = if plen == 0 {
            Vec::new()
        } else if !verified::ttp_payload_len_valid(header.payload_len) {
            self.buf.drain(..total);
            return Err(DriverError::Protocol(format!(
                "invalid non-zero payload_len {plen} (< 2)"
            )));
        } else {
            if !verified::ttp_prefix_is_zero(&self.buf) {
                tracing::debug!(
                    "non-zero TTP prefix {:02x}{:02x} for opcode {}",
                    self.buf[TTP_HEADER_LEN],
                    self.buf[TTP_HEADER_LEN + 1],
                    header.opcode
                );
            }
            self.buf[TTP_HEADER_LEN + TTP_PREFIX_LEN..total].to_vec()
        };

        self.buf.drain(..total);
        Ok(Some(TtpPacket { header, body }))
    }
}

/// Decoded TTP TLV item (`[type: u8][len: u32 BE][value: len bytes]`).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub enum TlvItem {
    Type01(u32),
    U32(u32),
    Fixed32(f32),
    Fixed64(f64),
    Tag(u32),
    U64(u64),
    I64(i64),
    String(String),
    Blob(Vec<u8>),
    U32Array(Vec<u32>),
    Unknown { tag: u8, raw: Vec<u8> },
}

impl TlvItem {
    pub fn as_u32(&self) -> Option<u32> {
        match *self {
            Self::Type01(v) | Self::U32(v) | Self::Tag(v) => Some(v),
            _ => None,
        }
    }

    pub fn as_u64(&self) -> Option<u64> {
        match *self {
            Self::U64(v) => Some(v),
            Self::I64(v) => u64::try_from(v).ok(),
            Self::Type01(v) | Self::U32(v) => Some(u64::from(v)),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match *self {
            Self::Fixed64(v) => Some(v),
            Self::Fixed32(v) => Some(f64::from(v)),
            _ => None,
        }
    }

    pub fn as_f32(&self) -> Option<f32> {
        match *self {
            Self::Fixed32(v) => Some(v),
            Self::Fixed64(v) => Some(v as f32),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_blob(&self) -> Option<&[u8]> {
        match self {
            Self::Blob(b) => Some(b.as_slice()),
            _ => None,
        }
    }

    pub fn as_u32_array(&self) -> Option<&[u32]> {
        match self {
            Self::U32Array(v) => Some(v.as_slice()),
            _ => None,
        }
    }
}

/// Builder for big-endian TTP TLV payloads.
#[derive(Debug, Default)]
pub struct TlvEncoder {
    buf: Vec<u8>,
}

impl TlvEncoder {
    pub fn new() -> Self {
        Self { buf: Vec::new() }
    }

    pub fn push_raw(&mut self, tlv_type: u8, payload: &[u8]) {
        self.buf.push(tlv_type);
        self.buf.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        self.buf.extend_from_slice(payload);
    }

    pub fn push_type01(&mut self, val: u32) {
        self.push_raw(0x01, &val.to_be_bytes());
    }

    pub fn push_u32(&mut self, val: u32) {
        self.push_raw(0x02, &val.to_be_bytes());
    }

    pub fn push_fixed32(&mut self, val: f32) {
        let q = (f64::from(val) * Q16_16_SCALE).round() as i32;
        self.push_raw(0x03, &q.to_be_bytes());
    }

    pub fn push_fixed64(&mut self, val: f64) {
        let q = (val * Q22_42_SCALE).round() as i64;
        self.push_raw(0x04, &q.to_be_bytes());
    }

    pub fn push_tag(&mut self, tag: u32) {
        self.push_raw(0x05, &tag.to_be_bytes());
    }

    pub fn push_u64(&mut self, val: u64) {
        self.push_raw(0x06, &val.to_be_bytes());
    }

    pub fn push_i64(&mut self, val: i64) {
        self.push_raw(0x07, &val.to_be_bytes());
    }

    pub fn push_string(&mut self, s: &str) {
        let b = s.as_bytes();
        let mut payload = Vec::with_capacity(4 + b.len());
        payload.extend_from_slice(&(b.len() as u32).to_be_bytes());
        payload.extend_from_slice(b);
        self.push_raw(0x14, &payload);
    }

    pub fn push_blob(&mut self, bytes: &[u8]) {
        let mut payload = Vec::with_capacity(4 + bytes.len());
        payload.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
        payload.extend_from_slice(bytes);
        self.push_raw(0x15, &payload);
    }

    pub fn push_u32_array(&mut self, values: &[u32]) {
        let mut payload = Vec::with_capacity(4 + values.len() * 4);
        payload.extend_from_slice(&(values.len() as u32).to_be_bytes());
        for &v in values {
            payload.extend_from_slice(&v.to_be_bytes());
        }
        self.push_raw(0x17, &payload);
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.buf
    }
}

/// Decode a TLV sequence (`FUN_1403af8f0`..`FUN_1403b0880`).
pub fn decode_tlvs(mut bytes: &[u8]) -> Result<Vec<TlvItem>> {
    let mut items = Vec::new();
    while !bytes.is_empty() {
        if bytes.len() < 5 {
            return Err(DriverError::Protocol(format!(
                "truncated TLV header ({} bytes left)",
                bytes.len()
            )));
        }
        let tlv_type = bytes[0];
        let len = u32::from_be_bytes(bytes[1..5].try_into().unwrap()) as usize;
        bytes = &bytes[5..];
        if bytes.len() < len {
            return Err(DriverError::Protocol(format!(
                "truncated TLV 0x{tlv_type:02x} value: expected {len} bytes, got {}",
                bytes.len()
            )));
        }
        let val = &bytes[..len];
        bytes = &bytes[len..];
        items.push(parse_tlv_value(tlv_type, val)?);
    }
    Ok(items)
}

fn parse_tlv_value(tlv_type: u8, val: &[u8]) -> Result<TlvItem> {
    match tlv_type {
        0x01 if val.len() == 4 => Ok(TlvItem::Type01(u32::from_be_bytes(val.try_into().unwrap()))),
        0x02 if val.len() == 4 => Ok(TlvItem::U32(u32::from_be_bytes(val.try_into().unwrap()))),
        0x03 if val.len() == 4 => {
            let raw = i32::from_be_bytes(val.try_into().unwrap());
            Ok(TlvItem::Fixed32(verified::q16_to_f64(i64::from(raw)) as f32))
        }
        0x04 if val.len() == 8 => {
            let raw = i64::from_be_bytes(val.try_into().unwrap());
            Ok(TlvItem::Fixed64(verified::q22_42_to_f64(raw)))
        }
        0x05 if val.len() == 4 => Ok(TlvItem::Tag(u32::from_be_bytes(val.try_into().unwrap()))),
        0x06 if val.len() == 8 => Ok(TlvItem::U64(u64::from_be_bytes(val.try_into().unwrap()))),
        0x07 if val.len() == 8 => Ok(TlvItem::I64(i64::from_be_bytes(val.try_into().unwrap()))),
        0x14 => {
            if val.len() < 4 {
                return Err(DriverError::Protocol("TLV 0x14 missing length prefix".into()));
            }
            let n = u32::from_be_bytes(val[0..4].try_into().unwrap()) as usize;
            if val.len() < 4 + n {
                return Err(DriverError::Protocol("TLV 0x14 truncated string".into()));
            }
            let s = String::from_utf8_lossy(&val[4..4 + n]).into_owned();
            Ok(TlvItem::String(s))
        }
        0x15 => {
            if val.len() < 4 {
                return Err(DriverError::Protocol("TLV 0x15 missing length prefix".into()));
            }
            let n = u32::from_be_bytes(val[0..4].try_into().unwrap()) as usize;
            if val.len() < 4 + n {
                return Err(DriverError::Protocol("TLV 0x15 truncated blob".into()));
            }
            Ok(TlvItem::Blob(val[4..4 + n].to_vec()))
        }
        0x17 => {
            if val.len() < 4 {
                return Err(DriverError::Protocol("TLV 0x17 missing count prefix".into()));
            }
            let count = u32::from_be_bytes(val[0..4].try_into().unwrap()) as usize;
            if val.len() < 4 + count.saturating_mul(4) {
                return Err(DriverError::Protocol("TLV 0x17 truncated u32 array".into()));
            }
            let mut out = Vec::with_capacity(count);
            for i in 0..count {
                let off = 4 + i * 4;
                out.push(u32::from_be_bytes(val[off..off + 4].try_into().unwrap()));
            }
            Ok(TlvItem::U32Array(out))
        }
        _ => Ok(TlvItem::Unknown {
            tag: tlv_type,
            raw: val.to_vec(),
        }),
    }
}

/// 3D vector encoded with `TAG_VEC3_F64` (`0x00031F41`) or `TAG_VEC3_F32` (`0x00031F42`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Vec3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

/// Extract a composite `Vec2` (`TAG_VEC2_F64` + 2× `Fixed64`/`Fixed32`) starting at `items[idx]`.
pub fn parse_vec2(items: &[TlvItem], idx: &mut usize) -> Result<[f64; 2]> {
    if *idx + 2 < items.len() {
        if let TlvItem::Tag(tag) = items[*idx] {
            if tag == TAG_VEC2_F64 {
                let x = items[*idx + 1]
                    .as_f64()
                    .ok_or_else(|| DriverError::Protocol("expected f64/f32 x in Vec2".into()))?;
                let y = items[*idx + 2]
                    .as_f64()
                    .ok_or_else(|| DriverError::Protocol("expected f64/f32 y in Vec2".into()))?;
                *idx += 3;
                return Ok([x, y]);
            }
        }
    }
    Err(DriverError::Protocol(format!(
        "expected Vec2 tag at TLV index {}",
        *idx
    )))
}

/// Extract a composite `Vec3` starting at `items[idx]`, advancing `idx`.
pub fn parse_vec3(items: &[TlvItem], idx: &mut usize) -> Result<Vec3> {
    if *idx + 3 < items.len() {
        if let TlvItem::Tag(tag) = items[*idx] {
            if tag == TAG_VEC3_F64 || tag == TAG_VEC3_F32 {
                let x = items[*idx + 1]
                    .as_f64()
                    .ok_or_else(|| DriverError::Protocol("expected f64/f32 x in Vec3".into()))?;
                let y = items[*idx + 2]
                    .as_f64()
                    .ok_or_else(|| DriverError::Protocol("expected f64/f32 y in Vec3".into()))?;
                let z = items[*idx + 3]
                    .as_f64()
                    .ok_or_else(|| DriverError::Protocol("expected f64/f32 z in Vec3".into()))?;
                *idx += 4;
                return Ok(Vec3 { x, y, z });
            }
        }
    }
    Err(DriverError::Protocol(format!(
        "expected Vec3 tag at TLV index {}",
        *idx
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tlv_roundtrip_and_fixed_point() {
        let mut enc = TlvEncoder::new();
        enc.push_type01(7);
        enc.push_u32(1280);
        enc.push_fixed32(0.5);
        enc.push_fixed64(-125.25);
        enc.push_tag(TAG_VEC3_F64);
        enc.push_u64(987_654_321_012);
        enc.push_i64(-42);
        enc.push_string("IS5FF-000000000001");
        enc.push_blob(&[0xde, 0xad, 0xbe, 0xef]);
        enc.push_u32_array(&[0x10000, 0x10008]);

        let raw = enc.into_bytes();
        let decoded = decode_tlvs(&raw).unwrap();
        assert_eq!(decoded.len(), 10);
        assert_eq!(decoded[0], TlvItem::Type01(7));
        assert_eq!(decoded[1], TlvItem::U32(1280));
        assert!((decoded[2].as_f32().unwrap() - 0.5).abs() < 1e-4);
        assert!((decoded[3].as_f64().unwrap() - (-125.25)).abs() < 1e-9);
        assert_eq!(decoded[4], TlvItem::Tag(TAG_VEC3_F64));
        assert_eq!(decoded[5], TlvItem::U64(987_654_321_012));
        assert_eq!(decoded[6], TlvItem::I64(-42));
        assert_eq!(decoded[7].as_str(), Some("IS5FF-000000000001"));
        assert_eq!(decoded[8].as_blob(), Some(&[0xde, 0xad, 0xbe, 0xef][..]));
        assert_eq!(decoded[9].as_u32_array(), Some(&[0x10000, 0x10008][..]));
    }

    #[test]
    fn ttp_packet_fragmented_reassembly() {
        let mut enc = TlvEncoder::new();
        enc.push_u32(100);
        let wire1 = TtpPacket::encode(MessageType::Request, 1, 0, 1000, &enc.into_bytes());
        assert!(verified::ttp_header_valid(&wire1));
        assert!(verified::ttp_prefix_is_zero(&wire1));
        assert_eq!(&wire1[24..26], &[0x00, 0x00]);
        assert_eq!(wire1[26], 0x02);
        let wire2 = TtpPacket::encode(MessageType::Response, 2, 0, 1600, &[]);
        assert!(verified::ttp_header_valid(&wire2));

        let mut combined = Vec::new();
        combined.extend_from_slice(&wire1);
        combined.extend_from_slice(&wire2);

        let mut rx = TtpReassembler::new();
        // Feed 7 bytes at a time
        let mut packets = Vec::new();
        for chunk in combined.chunks(7) {
            rx.push_bytes(chunk);
            while let Some(pkt) = rx.next_packet().unwrap() {
                packets.push(pkt);
            }
        }
        assert_eq!(packets.len(), 2);
        assert_eq!(packets[0].header.opcode, 1000);
        assert_eq!(packets[0].decode_tlvs().unwrap(), vec![TlvItem::U32(100)]);
        assert_eq!(packets[1].header.opcode, 1600);
        assert!(packets[1].body.is_empty());
    }
}
