//! High-level typed TTP RPC client for Tobii EyeChip / IS5 devices.
//!
//! Opcodes and schemas verified against `tracker_usb_ttp_t` methods in
//! `platform_runtime_IS5LEYETRACKER5_service.exe` (`0x1402b5510`..`0x1402c72a0`).

use crate::auth::sign_ppu_challenge;
use crate::ttp::{parse_vec3, MessageType, TlvEncoder, TlvItem, TtpPacket, TtpReassembler, Vec3};
use crate::usb::UsbTransport;
use crate::{DriverError, Result};
use serde::Serialize;
use std::collections::{BTreeMap, VecDeque};
use std::time::{Duration, Instant};

pub const OP_PROTOCOL_UPGRADE: u32 = 1000;
pub const OP_ENUMERATE_STREAM_TYPES: u32 = 1200;
pub const OP_STREAM_SUBSCRIBE: u32 = 1220;
pub const OP_STREAM_UNSUBSCRIBE: u32 = 1230;
pub const OP_GET_TRACK_BOX: u32 = 1400;
pub const OP_GET_DEVICE_INFO: u32 = 1420;
pub const OP_GET_DISPLAY_AREA: u32 = 1430;
pub const OP_UNLOCK_PPU: u32 = 1600;
pub const OP_GET_OUTPUT_FREQUENCY: u32 = 1610;
pub const OP_SET_OUTPUT_FREQUENCY: u32 = 1620;
pub const OP_ENUMERATE_OUTPUT_FREQUENCIES: u32 = 1630;
pub const OP_OPEN_REALM_SALT: u32 = 1900;
pub const OP_WRITE_PROT_DATA: u32 = 1910;

/// Human-readable entry returned by `enumerate_stream_entries` (opcode `1200`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StreamTypeEntry {
    pub stream_id: u32,
    pub flags: u32,
    pub name: &'static str,
}

/// Map a known TTP stream ID to its human-readable description.
pub fn stream_type_name(stream_id: u32) -> &'static str {
    match stream_id {
        0x0500 => "gaze_and_head_pose",
        0x0501 => "ir_image_1_280x280",
        0x0504 => "presence_notify",
        0x0505 => "wearable_3d",
        0x0508 => "diagnostics_or_aux",
        0x0509 => "head_pose",
        0x050e => "ir_image_2_280x280",
        0x1770 => "user_presence",
        0x1771 => "is5_sync",
        0x1772 => "is5_meta_1772",
        0x1774 => "is5_meta_1774",
        _ => "unknown",
    }
}

/// Metadata returned by `get_device_info` (opcode `1420`).
#[derive(Debug, Clone, Serialize)]
pub struct DeviceInfo {
    pub serial_number: String,
    pub model: String,
    pub generation: String,
    pub firmware_version: String,
}

/// Active physical display geometry returned by `get_display_area` (opcode `1430`).
#[derive(Debug, Clone, Serialize)]
pub struct DisplayArea {
    pub top_left: Vec3,
    pub top_right: Vec3,
    pub bottom_left: Vec3,
}

/// 3D tracking volume frustum (8 corners, mm) returned by `get_track_box` (opcode `1400`).
#[derive(Debug, Clone, Serialize)]
pub struct TrackBox {
    pub corners: [Vec3; 8],
}

/// Result of `unlock_ppu` (opcode `1600`).
#[derive(Debug, Clone, Copy)]
struct PpuStatus {
    state: u32,
    realm_id: u32,
    auth_status: u32,
}

/// Stateful USB + TTP session client for a connected Tobii tracker.
pub struct TobiiClient {
    transport: UsbTransport,
    reassembler: TtpReassembler,
    pending_events: VecDeque<TtpPacket>,
    scp_props: BTreeMap<String, String>,
    next_seq: u32,
    protocol_version: u32,
    channel: u16,
}

impl TobiiClient {
    /// Open the USB tracker, perform SCP handshake + open channel 0, negotiate TTP version,
    /// and perform PPU HMAC-MD5 unlock if required.
    pub fn connect(pid_filter: Option<u16>, serial_filter: Option<&str>) -> Result<Self> {
        let transport = UsbTransport::open(pid_filter, serial_filter, 0)?;
        let scp_props = transport.scp_handshake()?;
        tracing::debug!("SCP properties: {:?}", scp_props);

        let channel = 0u16;
        transport.scp_open_channel(channel)?;

        let mut client = Self {
            transport,
            reassembler: TtpReassembler::new(),
            pending_events: VecDeque::new(),
            scp_props,
            next_seq: 1,
            protocol_version: 0,
            channel,
        };

        client.protocol_version = client.protocol_upgrade()?;
        tracing::info!("Negotiated TTP protocol version 0x{:x}", client.protocol_version);

        client.ensure_ppu_unlocked()?;
        Ok(client)
    }

    /// Key-value properties reported on `0xC1 / 0x30` during SCP handshake.
    pub fn scp_properties(&self) -> &BTreeMap<String, String> {
        &self.scp_props
    }

    /// Negotiated TTP protocol version.
    pub fn protocol_version(&self) -> u32 {
        self.protocol_version
    }

    /// Send a TTP Request and block until its matching Response (`seq_id`) arrives.
    /// Any asynchronous stream/notification packets seen in the meantime are buffered.
    pub fn request(&mut self, opcode: u32, body: &[u8], timeout: Duration) -> Result<TtpPacket> {
        let seq = self.next_seq;
        self.next_seq = self.next_seq.wrapping_add(1).max(1);

        let wire = TtpPacket::encode(MessageType::Request, seq, 0, opcode, body);
        self.transport.write_scp(self.channel, &wire)?;

        let deadline = Instant::now() + timeout;
        loop {
            while let Some(pkt) = self.reassembler.next_packet()? {
                let is_resp = pkt.header.msg_type() == Some(MessageType::Response)
                    && pkt.header.seq_id == seq;
                if is_resp {
                    if pkt.header.status != 0 {
                        return Err(DriverError::CommandStatus {
                            opcode,
                            status: pkt.header.status,
                        });
                    }
                    return Ok(pkt);
                }
                self.pending_events.push_back(pkt);
            }

            let now = Instant::now();
            if now >= deadline {
                return Err(DriverError::Timeout(seq));
            }
            let remaining = (deadline - now).min(Duration::from_millis(250));
            if let Some((_ch_mask, payload)) = self.transport.read_scp_frame(remaining)? {
                self.reassembler.push_bytes(&payload);
            }
        }
    }

    /// Read the next asynchronous packet (stream / notification / log), waiting up to `timeout`.
    pub fn next_async_packet(&mut self, timeout: Duration) -> Result<Option<TtpPacket>> {
        if let Some(pkt) = self.pending_events.pop_front() {
            return Ok(Some(pkt));
        }
        if let Some(pkt) = self.reassembler.next_packet()? {
            return Ok(Some(pkt));
        }
        if let Some((_ch_mask, payload)) = self.transport.read_scp_frame(timeout)? {
            self.reassembler.push_bytes(&payload);
            return self.reassembler.next_packet();
        }
        Ok(None)
    }

    /// Opcode `1000` (`protocol_upgrade`): offer `0x10000..=0x10008`.
    pub fn protocol_upgrade(&mut self) -> Result<u32> {
        let mut enc = TlvEncoder::new();
        let versions: Vec<u32> = (0x10000..=0x10008).collect();
        enc.push_u32_array(&versions);
        let resp = self.request(OP_PROTOCOL_UPGRADE, &enc.into_bytes(), Duration::from_secs(3))?;
        parse_protocol_upgrade_resp(&resp.decode_tlvs()?)
    }

    fn query_ppu_status(&mut self) -> Result<PpuStatus> {
        let resp = self.request(OP_UNLOCK_PPU, &[], Duration::from_secs(3))?;
        let tlvs = resp.decode_tlvs()?;
        parse_ppu_status(&tlvs)
    }

    /// Run `unlock_ppu` -> if locked, `open_realm_salt` -> HMAC-MD5 -> `write_prot_data`.
    pub fn ensure_ppu_unlocked(&mut self) -> Result<()> {
        let status = self.query_ppu_status()?;
        if status.state == 0 || status.auth_status != 0 {
            tracing::debug!(
                "PPU already ready (state={}, realm={}, auth={})",
                status.state,
                status.realm_id,
                status.auth_status
            );
            return Ok(());
        }

        let mut salt_req = TlvEncoder::new();
        salt_req.push_u32(status.realm_id);
        salt_req.push_u32_array(&[]);
        let salt_resp = self.request(
            OP_OPEN_REALM_SALT,
            &salt_req.into_bytes(),
            Duration::from_secs(3),
        )?;
        let salt_tlvs = salt_resp.decode_tlvs()?;
        let (key_id, realm_id, salt) = parse_realm_salt_resp(&salt_tlvs)?;

        let signature = sign_ppu_challenge(&salt);

        let mut auth_req = TlvEncoder::new();
        auth_req.push_u32(key_id);
        auth_req.push_u32(realm_id);
        auth_req.push_blob(&signature);
        let _ = self.request(
            OP_WRITE_PROT_DATA,
            &auth_req.into_bytes(),
            Duration::from_secs(3),
        )?;

        let verified = self.query_ppu_status()?;
        if verified.state != 0 && verified.auth_status == 0 {
            return Err(DriverError::AuthFailed {
                auth_status: verified.auth_status,
            });
        }
        tracing::info!("PPU unlocked (realm={})", realm_id);
        Ok(())
    }

    /// Opcode `1420` (`get_device_info`).
    pub fn get_device_info(&mut self) -> Result<DeviceInfo> {
        let resp = self.request(OP_GET_DEVICE_INFO, &[], Duration::from_secs(3))?;
        parse_device_info(&resp.decode_tlvs()?)
    }

    /// Opcode `1430` (`get_display_area`).
    pub fn get_display_area(&mut self) -> Result<DisplayArea> {
        let resp = self.request(OP_GET_DISPLAY_AREA, &[], Duration::from_secs(3))?;
        parse_display_area(&resp.decode_tlvs()?)
    }

    /// Opcode `1400` (`get_track_box`).
    pub fn get_track_box(&mut self) -> Result<TrackBox> {
        let resp = self.request(OP_GET_TRACK_BOX, &[], Duration::from_secs(3))?;
        parse_track_box(&resp.decode_tlvs()?)
    }

    /// Opcode `1200` (`enumerate_stream_types`).
    pub fn enumerate_stream_types(&mut self) -> Result<Vec<u32>> {
        let resp = self.request(OP_ENUMERATE_STREAM_TYPES, &[], Duration::from_secs(3))?;
        let tlvs = resp.decode_tlvs()?;
        let mut out = Vec::new();
        for item in tlvs {
            match item {
                TlvItem::U32(v) | TlvItem::Type01(v) => out.push(v),
                TlvItem::U32Array(arr) => out.extend_from_slice(&arr),
                _ => {}
            }
        }
        Ok(out)
    }

    /// Opcode `1200` (`enumerate_stream_types`) parsed into `(stream_id, flags)` entries.
    pub fn enumerate_stream_entries(&mut self) -> Result<Vec<StreamTypeEntry>> {
        let raw = self.enumerate_stream_types()?;
        Ok(parse_stream_entries(&raw))
    }

    /// Opcode `1610` (`get_output_frequency`): returns tracker output frequency in Hz.
    pub fn get_output_frequency(&mut self) -> Result<f32> {
        let resp = self.request(OP_GET_OUTPUT_FREQUENCY, &[], Duration::from_secs(3))?;
        parse_output_frequency(&resp.decode_tlvs()?)
    }

    /// Opcode `1630` (`enumerate_output_frequencies`): lists supported output frequencies in Hz.
    pub fn enumerate_output_frequencies(&mut self) -> Result<Vec<f32>> {
        let resp = self.request(OP_ENUMERATE_OUTPUT_FREQUENCIES, &[], Duration::from_secs(3))?;
        Ok(parse_output_frequencies(&resp.decode_tlvs()?))
    }

    /// Opcode `1620` (`set_frequencies_output`): sends a single `Fixed32` Hz value.
    pub fn set_output_frequency(&mut self, freq_hz: f32) -> Result<()> {
        let mut enc = TlvEncoder::new();
        enc.push_fixed32(freq_hz);
        let _ = self.request(OP_SET_OUTPUT_FREQUENCY, &enc.into_bytes(), Duration::from_secs(3))?;
        Ok(())
    }

    /// Opcode `1220` (`stream_subscribe`). Pass empty `columns` to receive all columns.
    pub fn subscribe_stream(&mut self, stream_id: u32, columns: &[u32]) -> Result<()> {
        let mut enc = TlvEncoder::new();
        enc.push_u32(stream_id);
        enc.push_u32_array(columns);
        let _ = self.request(OP_STREAM_SUBSCRIBE, &enc.into_bytes(), Duration::from_secs(3))?;
        Ok(())
    }

    /// Opcode `1230` (`stream_unsubscribe`).
    pub fn unsubscribe_stream(&mut self, stream_id: u32) -> Result<()> {
        let mut enc = TlvEncoder::new();
        enc.push_u32(stream_id);
        let _ = self.request(OP_STREAM_UNSUBSCRIBE, &enc.into_bytes(), Duration::from_secs(3))?;
        Ok(())
    }

    /// Send TTP Close (`0x43`) and close SCP channel (`0x41 / 0x42`).
    pub fn close(mut self) -> Result<()> {
        let close_pkt = TtpPacket::encode(MessageType::Close, self.next_seq, 0, 0, &[]);
        let _ = self.transport.write_scp(self.channel, &close_pkt);
        self.transport.scp_close_channel(self.channel)
    }
}

fn parse_protocol_upgrade_resp(tlvs: &[TlvItem]) -> Result<u32> {
    tlvs.iter()
        .find_map(TlvItem::as_u32)
        .ok_or_else(|| DriverError::Protocol("protocol_upgrade response missing u32 version".into()))
}

fn parse_ppu_status(tlvs: &[TlvItem]) -> Result<PpuStatus> {
    let vals: Vec<u32> = tlvs.iter().filter_map(TlvItem::as_u32).collect();
    if vals.len() < 3 {
        return Err(DriverError::Protocol(format!(
            "unlock_ppu expected >= 3 u32s, got {}",
            vals.len()
        )));
    }
    Ok(PpuStatus {
        state: vals[0],
        realm_id: vals[1],
        auth_status: vals[2],
    })
}

fn parse_realm_salt_resp(tlvs: &[TlvItem]) -> Result<(u32, u32, Vec<u8>)> {
    let u32s: Vec<u32> = tlvs.iter().filter_map(TlvItem::as_u32).collect();
    let salt = tlvs
        .iter()
        .find_map(TlvItem::as_blob)
        .ok_or_else(|| DriverError::Protocol("open_realm_salt response missing salt blob".into()))?;
    if u32s.len() < 2 {
        return Err(DriverError::Protocol(
            "open_realm_salt response missing key_id/realm_id".into(),
        ));
    }
    Ok((u32s[0], u32s[1], salt.to_vec()))
}

fn parse_device_info(tlvs: &[TlvItem]) -> Result<DeviceInfo> {
    let strs: Vec<&str> = tlvs.iter().filter_map(TlvItem::as_str).collect();
    if strs.len() < 4 {
        return Err(DriverError::Protocol(format!(
            "get_device_info expected 4 strings, got {}",
            strs.len()
        )));
    }
    Ok(DeviceInfo {
        serial_number: strs[0].to_string(),
        model: strs[1].to_string(),
        generation: strs[2].to_string(),
        firmware_version: strs[3].to_string(),
    })
}

fn parse_display_area(tlvs: &[TlvItem]) -> Result<DisplayArea> {
    let mut idx = 0usize;
    let top_left = parse_vec3(tlvs, &mut idx)?;
    let top_right = parse_vec3(tlvs, &mut idx)?;
    let bottom_left = parse_vec3(tlvs, &mut idx)?;
    Ok(DisplayArea {
        top_left,
        top_right,
        bottom_left,
    })
}

pub fn parse_stream_entries(raw: &[u32]) -> Vec<StreamTypeEntry> {
    let slice = match raw.first() {
        Some(&0x1389) => &raw[1..],
        _ => raw,
    };
    let mut entries = Vec::with_capacity(slice.len() / 2);
    let (pairs, _) = slice.as_chunks::<2>();
    for pair in pairs {
        let stream_id = pair[0];
        let flags = pair[1];
        entries.push(StreamTypeEntry {
            stream_id,
            flags,
            name: stream_type_name(stream_id),
        });
    }
    entries
}

pub fn parse_output_frequency(tlvs: &[TlvItem]) -> Result<f32> {
    tlvs.iter()
        .find_map(TlvItem::as_f32)
        .ok_or_else(|| DriverError::Protocol("get_output_frequency missing fixed32 value".into()))
}

pub fn parse_output_frequencies(tlvs: &[TlvItem]) -> Vec<f32> {
    tlvs.iter().filter_map(TlvItem::as_f32).collect()
}

fn parse_track_box(tlvs: &[TlvItem]) -> Result<TrackBox> {
    let mut idx = 0usize;
    let mut corners = Vec::with_capacity(8);
    for _ in 0..8 {
        corners.push(parse_vec3(tlvs, &mut idx)?);
    }
    let arr: [Vec3; 8] = corners
        .try_into()
        .map_err(|_| DriverError::Protocol("expected 8 track box corners".into()))?;
    Ok(TrackBox { corners: arr })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ttp::{TAG_VEC3_F64, TlvEncoder};

    #[test]
    fn decode_device_info_and_display_area() {
        let mut enc = TlvEncoder::new();
        enc.push_string("IS5FF-000000000001");
        enc.push_string("Tobii Eye Tracker 5");
        enc.push_string("IS5");
        enc.push_string("2.30.0-1234");
        let tlvs = crate::ttp::decode_tlvs(&enc.into_bytes()).unwrap();
        let info = parse_device_info(&tlvs).unwrap();
        assert_eq!(info.serial_number, "IS5FF-000000000001");
        assert_eq!(info.generation, "IS5");

        let mut d_enc = TlvEncoder::new();
        for &(x, y, z) in &[(-298.0, 350.0, 0.0), (298.0, 350.0, 0.0), (-298.0, 15.0, 0.0)] {
            d_enc.push_tag(TAG_VEC3_F64);
            d_enc.push_fixed64(x);
            d_enc.push_fixed64(y);
            d_enc.push_fixed64(z);
        }
        let d_tlvs = crate::ttp::decode_tlvs(&d_enc.into_bytes()).unwrap();
        let area = parse_display_area(&d_tlvs).unwrap();
        assert!((area.top_left.x - (-298.0)).abs() < 1e-6);
        assert!((area.top_right.x - 298.0).abs() < 1e-6);
    }

    #[test]
    fn parse_stream_entries_skips_header_and_names_streams() {
        let raw = [0x1389, 0x0500, 0, 0x0501, 0, 0x0508, 0x03e8, 0x1770, 0];
        let entries = parse_stream_entries(&raw);
        assert_eq!(entries.len(), 4);
        assert_eq!(entries[0].stream_id, 0x0500);
        assert_eq!(entries[0].name, "gaze_and_head_pose");
        assert_eq!(entries[2].stream_id, 0x0508);
        assert_eq!(entries[2].flags, 0x03e8);
        assert_eq!(entries[3].name, "user_presence");
    }

    #[test]
    fn parse_output_frequencies_extracts_fixed32_values() {
        let mut enc = TlvEncoder::new();
        enc.push_fixed32(33.0);
        enc.push_fixed32(60.0);
        enc.push_fixed32(133.0);
        let tlvs = crate::ttp::decode_tlvs(&enc.into_bytes()).unwrap();
        let freqs = parse_output_frequencies(&tlvs);
        assert_eq!(freqs.len(), 3);
        assert!((freqs[0] - 33.0).abs() < 1e-3);
        assert!((freqs[2] - 133.0).abs() < 1e-3);
    }
}
