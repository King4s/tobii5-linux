//! Low-level USB transport and Tobii Serial-over-USB Command Protocol (SCP) framing.
//!
//! Verified against `TobiiVirtualDevice.exe` (`FUN_1400083c0`, `0x1400460b8`)
//! and `platform_runtime_IS5LEYETRACKER5_service.exe` (`FUN_1402d3270`,
//! `FUN_1402d3490`, `FUN_1402d3740`, `FUN_1402d3980`, `FUN_1402d4090`).

use crate::verified;
use crate::{pid_description, DriverError, Result, TOBII_PIDS, TOBII_VID};
use nusb::transfer::{Bulk, ControlIn, ControlOut, ControlType, Direction, In, Out, Recipient, TransferError};
use nusb::{Endpoint, Interface, MaybeFuture};
use serde::Serialize;
use std::collections::BTreeMap;
use std::time::Duration;

/// Default USB control/bulk timeout (`5000 ms`, matching `PIPE_TRANSFER_TIMEOUT` `0x1388`).
pub const USB_TIMEOUT: Duration = Duration::from_millis(5000);

/// Maximum SCP bulk OUT payload per frame (`0x0FF7 = 4087` bytes, `FUN_1402d3490`).
pub const SCP_MAX_CHUNK: usize = 0x0FF7;

/// Number of pipelined Bulk IN USB transfers (`FUN_1402d2f79` keeps up to 4 active).
const RX_QUEUE_DEPTH: usize = 4;

/// 24-byte vendor request payload sent on `0x41 / 0x30` (`[1, 0, 1, 4, 0, 0]` LE u32s).
const SCP_HANDSHAKE_INIT_PAYLOAD: [u8; 24] = [
    1, 0, 0, 0, // 1
    0, 0, 0, 0, // 0
    1, 0, 0, 0, // 1
    4, 0, 0, 0, // 4
    0, 0, 0, 0, // 0
    0, 0, 0, 0, // 0
];

/// Summary of an attached Tobii USB device gathered strictly from descriptors.
#[derive(Debug, Clone, Serialize)]
pub struct ProbedDevice {
    pub vendor_id: u16,
    pub product_id: u16,
    pub description: String,
    pub manufacturer: Option<String>,
    pub product: Option<String>,
    pub serial_number: Option<String>,
    pub bus_id: String,
    pub interfaces: Vec<ProbedInterface>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProbedInterface {
    pub number: u8,
    pub class: u8,
    pub subclass: u8,
    pub protocol: u8,
}

/// Enumerate attached Tobii USB devices without claiming interfaces or altering OS drivers.
pub fn probe_devices() -> Result<Vec<ProbedDevice>> {
    let iter = nusb::list_devices()
        .wait()
        .map_err(|e| DriverError::Usb(e.to_string()))?;

    let mut found = Vec::new();
    for info in iter {
        if info.vendor_id() != TOBII_VID {
            continue;
        }
        let pid = info.product_id();
        let desc = pid_description(pid)
            .unwrap_or("Tobii USB Device (unlisted PID)")
            .to_string();

        let interfaces = info
            .interfaces()
            .map(|i| ProbedInterface {
                number: i.interface_number(),
                class: i.class(),
                subclass: i.subclass(),
                protocol: i.protocol(),
            })
            .collect();

        found.push(ProbedDevice {
            vendor_id: info.vendor_id(),
            product_id: pid,
            description: desc,
            manufacturer: info.manufacturer_string().map(str::to_owned),
            product: info.product_string().map(str::to_owned),
            serial_number: info.serial_number().map(str::to_owned),
            bus_id: info.bus_id().to_owned(),
            interfaces,
        });
    }
    Ok(found)
}

/// Encode a single payload slice into one or more 8-byte LE SCP bulk OUT frames
/// matching `FUN_1402d3490` using the Fang-verified chunk length kernel.
pub fn encode_scp_frames(channel: u16, mut payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len() + 32);
    while !payload.is_empty() {
        let n = verified::scp_chunk_len(payload.len());
        out.extend_from_slice(&channel.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(n as u32).to_le_bytes());
        out.extend_from_slice(&payload[..n]);
        payload = &payload[n..];
    }
    out
}

/// Stateful demuxer for 8-byte LE SCP bulk IN headers (`[ch_mask: u32 LE][total_len: u32 LE][payload]`,
/// verified in `FUN_1402d3740`).
#[derive(Debug, Default)]
pub struct ScpRxDemux {
    buf: Vec<u8>,
}

impl ScpRxDemux {
    pub fn new() -> Self {
        Self { buf: Vec::new() }
    }

    pub fn push(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
    }

    /// Pop next complete `(channel_mask, payload)` packet from the SCP IN buffer.
    pub fn next_frame(&mut self) -> Result<Option<(u32, Vec<u8>)>> {
        if self.buf.len() < 8 {
            return Ok(None);
        }
        let ch_mask = u32::from_le_bytes(self.buf[0..4].try_into().unwrap());
        let total_len = u32::from_le_bytes(self.buf[4..8].try_into().unwrap()) as usize;
        if !(8..=16 * 1024 * 1024).contains(&total_len) {
            self.buf.clear();
            return Err(DriverError::Protocol(format!(
                "invalid SCP IN frame total_len={total_len}"
            )));
        }
        if self.buf.len() < total_len {
            return Ok(None);
        }
        let payload = self.buf[8..total_len].to_vec();
        self.buf.drain(..total_len);
        Ok(Some((ch_mask, payload)))
    }
}

/// Live USB + SCP connection to a Tobii `MI_00` (`EyeChip`) interface.
pub struct UsbTransport {
    interface: Interface,
    interface_num: u8,
    ep_out: Endpoint<Bulk, Out>,
    ep_in: Endpoint<Bulk, In>,
    rx_demux: ScpRxDemux,
    read_buf_size: usize,
}

impl UsbTransport {
    /// Discover, open, claim `interface_num` (normally `0` / `MI_00`), and locate Bulk endpoints.
    pub fn open(
        pid_filter: Option<u16>,
        serial_filter: Option<&str>,
        interface_num: u8,
    ) -> Result<Self> {
        let info = nusb::list_devices()
            .wait()
            .map_err(|e| DriverError::Usb(e.to_string()))?
            .find(|d| {
                if d.vendor_id() != TOBII_VID {
                    return false;
                }
                if let Some(pid) = pid_filter {
                    if d.product_id() != pid {
                        return false;
                    }
                } else if !TOBII_PIDS.iter().any(|&(p, _)| p == d.product_id()) {
                    return false;
                }
                if let Some(ser) = serial_filter {
                    if d.serial_number() != Some(ser) {
                        return false;
                    }
                }
                true
            })
            .ok_or(DriverError::DeviceNotFound)?;

        let device = info
            .open()
            .wait()
            .map_err(|e| DriverError::Usb(e.to_string()))?;

        let interface = device
            .detach_and_claim_interface(interface_num)
            .wait()
            .map_err(|e| DriverError::Usb(e.to_string()))?;

        let desc = interface
            .descriptor()
            .ok_or(DriverError::MissingEndpoints(interface_num))?;

        let mut out_addr = None;
        let mut in_addr = None;
        let mut in_mps = 512usize;

        for ep in desc.endpoints() {
            if ep.transfer_type() == nusb::descriptors::TransferType::Bulk {
                match ep.direction() {
                    Direction::Out => {
                        if ep.address() == 0x05 || out_addr.is_none() {
                            out_addr = Some(ep.address());
                        }
                    }
                    Direction::In => {
                        if ep.address() == 0x83 || in_addr.is_none() {
                            in_addr = Some(ep.address());
                            in_mps = ep.max_packet_size().max(64);
                        }
                    }
                }
            }
        }

        let out_addr = out_addr.ok_or(DriverError::MissingEndpoints(interface_num))?;
        let in_addr = in_addr.ok_or(DriverError::MissingEndpoints(interface_num))?;

        let ep_out = interface
            .endpoint::<Bulk, Out>(out_addr)
            .map_err(|e| DriverError::Usb(e.to_string()))?;
        let ep_in = interface
            .endpoint::<Bulk, In>(in_addr)
            .map_err(|e| DriverError::Usb(e.to_string()))?;

        // Multiple of endpoint max_packet_size required by nusb Bulk IN (`16 KiB` matches Windows 0x4000).
        let read_buf_size = (16384 / in_mps).max(1) * in_mps;

        tracing::info!(
            "Opened VID={:04x} PID={:04x} intf={} EP_OUT=0x{:02x} EP_IN=0x{:02x} (mps={})",
            info.vendor_id(),
            info.product_id(),
            interface_num,
            out_addr,
            in_addr,
            in_mps
        );

        Ok(Self {
            interface,
            interface_num,
            ep_out,
            ep_in,
            rx_demux: ScpRxDemux::new(),
            read_buf_size,
        })
    }

    fn ctrl_out(&self, request: u8, value: u16, data: &[u8]) -> Result<()> {
        self.interface
            .control_out(
                ControlOut {
                    control_type: ControlType::Vendor,
                    recipient: Recipient::Interface,
                    request,
                    value,
                    index: u16::from(self.interface_num),
                    data,
                },
                USB_TIMEOUT,
            )
            .wait()?;
        Ok(())
    }

    fn ctrl_in(&self, request: u8, value: u16, length: u16) -> Result<Vec<u8>> {
        let data = self
            .interface
            .control_in(
                ControlIn {
                    control_type: ControlType::Vendor,
                    recipient: Recipient::Interface,
                    request,
                    value,
                    index: u16::from(self.interface_num),
                    length,
                },
                USB_TIMEOUT,
            )
            .wait()?;
        Ok(data)
    }

    /// Run SCP vendor control handshake (`0x41/0x30` + `0xC1/0x30`) and return `/hw/...` properties.
    pub fn scp_handshake(&self) -> Result<BTreeMap<String, String>> {
        self.ctrl_out(0x30, 0, &SCP_HANDSHAKE_INIT_PAYLOAD)?;
        let raw = self.ctrl_in(0x30, 0, 512)?;
        if raw.len() <= 24 {
            return Ok(BTreeMap::new());
        }
        let text = String::from_utf8_lossy(&raw[24..]);
        let mut props = BTreeMap::new();
        for line in text.lines() {
            let trimmed = line.trim_end_matches('\0').trim();
            if let Some((k, v)) = trimmed.split_once('=') {
                props.insert(k.to_string(), v.to_string());
            }
        }
        Ok(props)
    }

    /// Send SCP reset/init control request (`0x41 / 0x31`).
    pub fn scp_reset(&self) -> Result<()> {
        self.ctrl_out(0x31, 0, &[])
    }

    /// Open SCP channel (`0x41 / 0x41`, `wValue = channel_id`, `FUN_1402d3270`).
    pub fn scp_open_channel(&self, channel: u16) -> Result<()> {
        self.ctrl_out(0x41, channel, &[])
    }

    /// Close SCP channel (`0x41 / 0x42`, `wValue = channel_id`, `FUN_1402d3980`).
    pub fn scp_close_channel(&self, channel: u16) -> Result<()> {
        self.ctrl_out(0x42, channel, &[])
    }

    /// Query 64-bit hardware timestamp (`0xC1 / 0x46`, `FUN_1402d4090`).
    pub fn scp_read_timestamp(&self) -> Result<u64> {
        let raw = self.ctrl_in(0x46, 0, 8)?;
        if raw.len() < 8 {
            return Err(DriverError::Protocol("short SCP timestamp response".into()));
        }
        Ok(u64::from_le_bytes(raw[0..8].try_into().unwrap()))
    }

    /// Write raw TTP bytes over SCP bulk OUT channel (`FUN_1402d3490`).
    pub fn write_scp(&mut self, channel: u16, payload: &[u8]) -> Result<()> {
        let framed = encode_scp_frames(channel, payload);
        for chunk in framed.chunks(4096) {
            let completion = self
                .ep_out
                .transfer_blocking(chunk.to_vec().into(), USB_TIMEOUT);
            completion.status?;
        }
        Ok(())
    }

    /// Ensure the Bulk IN transfer queue stays filled up to `RX_QUEUE_DEPTH`.
    fn fill_rx_queue(&mut self) {
        while self.ep_in.pending() < RX_QUEUE_DEPTH {
            let buf = self.ep_in.allocate(self.read_buf_size);
            self.ep_in.submit(buf);
        }
    }

    /// Read the next complete SCP IN `(channel_mask, payload)` frame within `timeout`.
    /// Returns `Ok(None)` if no frame arrives before `timeout` elapses.
    pub fn read_scp_frame(&mut self, timeout: Duration) -> Result<Option<(u32, Vec<u8>)>> {
        if let Some(frame) = self.rx_demux.next_frame()? {
            return Ok(Some(frame));
        }

        self.fill_rx_queue();
        let Some(completion) = self.ep_in.wait_next_complete(timeout) else {
            return Ok(None);
        };
        match completion.status {
            Ok(()) => {
                self.rx_demux.push(&completion.buffer[..]);
                self.ep_in.submit(completion.buffer);
                self.rx_demux.next_frame()
            }
            Err(TransferError::Cancelled) => {
                self.ep_in.submit(completion.buffer);
                Ok(None)
            }
            Err(e) => Err(DriverError::Transfer(e)),
        }
    }
}

impl Drop for UsbTransport {
    fn drop(&mut self) {
        if self.ep_in.pending() > 0 {
            self.ep_in.cancel_all();
            let mut spins = 0u32;
            while self.ep_in.pending() > 0 && spins < 8 {
                if self.ep_in.wait_next_complete(Duration::from_millis(250)).is_none() {
                    spins += 1;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scp_out_chunking_respects_max_and_512_rule() {
        let payload: Vec<u8> = (0..9000).map(|i| (i % 251) as u8).collect();
        let wire = encode_scp_frames(0, &payload);

        let mut offset = 0usize;
        let mut reassembled = Vec::new();
        let mut frame_count = 0usize;
        while offset < wire.len() {
            let ch = u16::from_le_bytes(wire[offset..offset + 2].try_into().unwrap());
            let reserved = u16::from_le_bytes(wire[offset + 2..offset + 4].try_into().unwrap());
            let chunk_len = u32::from_le_bytes(wire[offset + 4..offset + 8].try_into().unwrap()) as usize;
            assert_eq!(ch, 0);
            assert_eq!(reserved, 0);
            assert!(chunk_len <= SCP_MAX_CHUNK);
            assert_ne!(chunk_len & 0x1ff, 0);
            assert_ne!((chunk_len + 8) & 0x1ff, 0);
            reassembled.extend_from_slice(&wire[offset + 8..offset + 8 + chunk_len]);
            offset += 8 + chunk_len;
            frame_count += 1;
        }
        assert!(frame_count >= 3);
        assert_eq!(reassembled, payload);
    }

    #[test]
    fn scp_in_demux_reassembles_fragmented_frames() {
        let payload1: Vec<u8> = (0..600).map(|i| (i % 199) as u8).collect();
        let payload2: Vec<u8> = b"tobii-in-frame-2".to_vec();

        let mut stream = Vec::new();
        for p in [&payload1, &payload2] {
            stream.extend_from_slice(&1u32.to_le_bytes()); // ch_mask
            stream.extend_from_slice(&((p.len() + 8) as u32).to_le_bytes()); // total_len
            stream.extend_from_slice(p);
        }

        let mut demux = ScpRxDemux::new();
        let mut frames = Vec::new();
        for chunk in stream.chunks(97) {
            demux.push(chunk);
            while let Some(frame) = demux.next_frame().unwrap() {
                frames.push(frame);
            }
        }
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0], (1, payload1));
        assert_eq!(frames[1], (1, payload2));
    }
}
