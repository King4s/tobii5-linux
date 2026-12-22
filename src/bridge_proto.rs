//! Shared 96-byte little-endian localhost UDP bridge packet (`TB5B`) emitted by
//! `tobii5d stream --bridge 127.0.0.1:4243` and consumed by both
//! `liblinuxtrack.so.0` (native Linux ETS2) and `tobii_gameintegration_x64.dll` (Proton).

/// 4-byte ASCII magic identifying a Tobii5 bridge packet.
pub const BRIDGE_MAGIC: &[u8; 4] = b"TB5B";

/// Exact wire size of `BridgeFrame` in bytes.
pub const BRIDGE_FRAME_LEN: usize = 96;

/// Default localhost UDP address for the bridge.
pub const DEFAULT_BRIDGE_ADDR: &str = "127.0.0.1:4243";

/// Bitflags for `BridgeFrame::flags`.
pub const FLAG_GAZE_VALID: u32 = 1 << 0;
pub const FLAG_HEAD_VALID: u32 = 1 << 1;
pub const FLAG_PRESENT: u32 = 1 << 2;
pub const FLAG_LEFT_EYE_VALID: u32 = 1 << 3;
pub const FLAG_RIGHT_EYE_VALID: u32 = 1 << 4;

/// Decoded 96-byte bridge telemetry frame.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct BridgeFrame {
    pub flags: u32,
    pub timestamp_us: i64,
    /// Normalized screen gaze coordinates `[0.0, 1.0]` (top-left origin).
    pub gaze_x: f32,
    pub gaze_y: f32,
    /// Absolute/centered head position in millimeters.
    pub head_x_mm: f32,
    pub head_y_mm: f32,
    pub head_z_mm: f32,
    /// Head orientation in degrees (relative to center if `--auto-center`).
    pub head_yaw_deg: f32,
    pub head_pitch_deg: f32,
    pub head_roll_deg: f32,
    /// Filtered extended-view orientation in degrees (head + deadzone-scaled gaze).
    pub ext_yaw_deg: f32,
    pub ext_pitch_deg: f32,
    pub ext_roll_deg: f32,
    /// Filtered extended-view position in millimeters.
    pub ext_x_mm: f32,
    pub ext_y_mm: f32,
    pub ext_z_mm: f32,
    /// Pupil diameters in millimeters (0.0 when unavailable).
    pub left_pupil_mm: f32,
    pub right_pupil_mm: f32,
}

impl BridgeFrame {
    /// Serialize into exactly 96 little-endian bytes.
    pub fn to_bytes(&self) -> [u8; BRIDGE_FRAME_LEN] {
        let mut buf = [0u8; BRIDGE_FRAME_LEN];
        buf[0..4].copy_from_slice(BRIDGE_MAGIC);
        buf[4..8].copy_from_slice(&self.flags.to_le_bytes());
        buf[8..16].copy_from_slice(&self.timestamp_us.to_le_bytes());
        let floats = [
            self.gaze_x,
            self.gaze_y,
            self.head_x_mm,
            self.head_y_mm,
            self.head_z_mm,
            self.head_yaw_deg,
            self.head_pitch_deg,
            self.head_roll_deg,
            self.ext_yaw_deg,
            self.ext_pitch_deg,
            self.ext_roll_deg,
            self.ext_x_mm,
            self.ext_y_mm,
            self.ext_z_mm,
            self.left_pupil_mm,
            self.right_pupil_mm,
        ];
        for (i, val) in floats.iter().enumerate() {
            let off = 16 + i * 4;
            buf[off..off + 4].copy_from_slice(&val.to_le_bytes());
        }
        // Bytes 80..96 are reserved zeroes.
        buf
    }

    /// Deserialize from a 96-byte little-endian buffer.
    pub fn from_bytes(buf: &[u8]) -> Option<Self> {
        if !crate::verified::tb5b_header_valid(buf) {
            return None;
        }
        let f = |i: usize| -> f32 {
            let off = crate::verified::tb5b_field_offset(i);
            f32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
        };
        Some(Self {
            flags: u32::from_le_bytes([buf[4], buf[5], buf[6], buf[7]]),
            timestamp_us: i64::from_le_bytes(buf[8..16].try_into().ok()?),
            gaze_x: f(0),
            gaze_y: f(1),
            head_x_mm: f(2),
            head_y_mm: f(3),
            head_z_mm: f(4),
            head_yaw_deg: f(5),
            head_pitch_deg: f(6),
            head_roll_deg: f(7),
            ext_yaw_deg: f(8),
            ext_pitch_deg: f(9),
            ext_roll_deg: f(10),
            ext_x_mm: f(11),
            ext_y_mm: f(12),
            ext_z_mm: f(13),
            left_pupil_mm: f(14),
            right_pupil_mm: f(15),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bridge_frame_roundtrip_96_bytes() {
        let frame = BridgeFrame {
            flags: FLAG_GAZE_VALID | FLAG_HEAD_VALID | FLAG_PRESENT,
            timestamp_us: 1_234_567_890_123,
            gaze_x: 0.42,
            gaze_y: 0.73,
            head_x_mm: -12.5,
            head_y_mm: 34.0,
            head_z_mm: 605.25,
            head_yaw_deg: 8.5,
            head_pitch_deg: -3.25,
            head_roll_deg: 1.5,
            ext_yaw_deg: 12.0,
            ext_pitch_deg: -4.0,
            ext_roll_deg: 1.5,
            ext_x_mm: -12.5,
            ext_y_mm: 34.0,
            ext_z_mm: 605.25,
            left_pupil_mm: 4.5,
            right_pupil_mm: 4.6,
        };
        let bytes = frame.to_bytes();
        assert_eq!(bytes.len(), 96);
        assert_eq!(&bytes[0..4], b"TB5B");
        assert_eq!(BridgeFrame::from_bytes(&bytes), Some(frame));
        assert_eq!(BridgeFrame::from_bytes(&bytes[..48]), None);
    }
}
