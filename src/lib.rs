//! User-space USB driver library for the Tobii Eye Tracker 5 (`IS5LEYETRACKER5`)
//! and compatible Tobii EyeChip devices on Linux.

pub mod auth;
pub mod bridge_proto;
pub mod calibration;
pub mod commands;
pub mod config;
pub mod outputs;
pub mod power;
pub mod streams;
pub mod ttp;
pub mod usb;

#[allow(dead_code, unused_parens, unused_variables, unused_mut, clippy::all)]
pub mod verified;

use thiserror::Error;

/// Tobii Technology AB USB Vendor ID.
pub const TOBII_VID: u16 = 0x2104;

/// Supported Tobii IS5 / EyeChip USB Product IDs extracted from `tobii_generic.inf`.
pub const TOBII_PIDS: &[(u16, &str)] = &[
    (0x0313, "Tobii Eye Tracker 5 (IS5LEYETRACKER5)"),
    (0x0102, "Tobii EyeChip (0x0102)"),
    (0x0127, "Tobii EyeChip (0x0127)"),
    (0x0307, "Tobii EyeChip (0x0307)"),
    (0x0308, "Tobii EyeChip (0x0308)"),
    (0x0309, "Tobii EyeChip (0x0309)"),
    (0x0311, "Tobii EyeChip (0x0311)"),
    (0x0312, "Tobii EyeChip (0x0312)"),
    (0x0314, "Tobii EyeChip (0x0314)"),
    (0x0318, "Tobii EyeChip (0x0318)"),
];

/// Look up a human-readable model description for a Tobii PID.
pub fn pid_description(pid: u16) -> Option<&'static str> {
    TOBII_PIDS
        .iter()
        .find(|&&(id, _)| id == pid)
        .map(|&(_, desc)| desc)
}

/// Errors produced by the Tobii user-space driver.
#[derive(Debug, Error)]
pub enum DriverError {
    #[error("no matching Tobii USB device found")]
    DeviceNotFound,

    #[error("USB error: {0}")]
    Usb(String),

    #[error("USB transfer error: {0}")]
    Transfer(#[from] nusb::transfer::TransferError),

    #[error("bulk endpoint missing on interface {0}")]
    MissingEndpoints(u8),

    #[error("TTP protocol error: {0}")]
    Protocol(String),

    #[error("device returned non-zero TTP status 0x{status:08x} for opcode {opcode}")]
    CommandStatus { opcode: u32, status: u32 },

    #[error("timed out waiting for response to seq {0}")]
    Timeout(u32),

    #[error("PPU authentication failed (status={auth_status})")]
    AuthFailed { auth_status: u32 },

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, DriverError>;
