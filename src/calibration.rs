//! Display setup ("moving lines") and eye calibration ("eye sync") protocol support.
//!
//! Opcodes, TLV layouts, and physical IS5 constants reverse-engineered from
//! `platform_runtime_IS5LEYETRACKER5_service.exe` (`FUN_1402c4a20`..`FUN_1402c6f40`)
//! and `Tobii.Configuration.exe` (`EyeTrackerStaticSpecificationsProvider`,
//! `MovingLinesScreenPlaneSetup`).

use crate::commands::{DisplayArea, TobiiClient};
use crate::ttp::{parse_vec3, TlvEncoder, TlvItem, Vec3, TAG_VEC3_F64};
use crate::{DriverError, Result};
use serde::Serialize;
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

pub const OP_CALIBRATION_START: u32 = 1010; // 0x03F2 (FUN_1402c5120)
pub const OP_CALIBRATION_START_PER_EYE: u32 = 1011; // 0x03F3 (FUN_1402c5140)
pub const OP_CALIBRATION_STOP: u32 = 1020; // 0x03FC (FUN_1402c5200)
pub const OP_CALIBRATION_COLLECT_DATA_2D: u32 = 1030; // 0x0406 (FUN_1402c4a20)
pub const OP_CALIBRATION_ADD_POINT_PER_EYE: u32 = 1032; // 0x0408 (FUN_1402c4c70)
pub const OP_CALIBRATION_CLEAR: u32 = 1060; // 0x0424 (FUN_1402c4dc0)
pub const OP_CALIBRATION_COMPUTE_AND_APPLY: u32 = 1070; // 0x042E (FUN_1402c4d80)
pub const OP_CALIBRATION_COMPUTE_AND_APPLY_PER_EYE: u32 = 1071; // 0x042F (FUN_1402c4da0)
pub const OP_CALIBRATION_DISCARD_DATA_2D: u32 = 1080; // 0x0438 (FUN_1402c4e00)
pub const OP_CALIBRATION_RETRIEVE: u32 = 1100; // 0x044C (FUN_1402c4de0)
pub const OP_CALIBRATION_APPLY: u32 = 1110; // 0x0456 (FUN_1402c5050)
pub const OP_GET_CALIBRATION_STIMULUS_PTS: u32 = 1120; // 0x0460 (FUN_1402c5bb0)
pub const OP_SET_DISPLAY_AREA: u32 = 1440; // 0x05A0 (FUN_1402c6f40)
pub const OP_GET_GEOMETRY_MOUNTING: u32 = 1480; // 0x05C8

/// Trailing tag + constant emitted by `FUN_1402c6f40` for `set_display_area`.
const TAG_SET_DISPLAY_AREA_META: u32 = 0x0001_0100;
const SET_DISPLAY_AREA_META_VALUE: u32 = 0x0000_3039;

/// Physical spacing between the two white alignment markers on `IS5_Large_Eyetracker_5` (mm).
pub const IS5_GUIDE_WIDTH_MM: f64 = 252.0;

/// Default mounting tilt of the IS5 tracker relative to the display plane (degrees).
pub const IS5_DEFAULT_TILT_DEG: f64 = 20.0;

/// Default vertical offset from tracker origin to bottom of active display area (mm).
pub const IS5_DEFAULT_BOTTOM_OFFSET_MM: f64 = 15.0;

/// Default 7-point normalized `[0.0..1.0]` calibration pattern.
pub const DEFAULT_CALIBRATION_POINTS_7: &[(f64, f64)] = &[
    (0.5, 0.5),
    (0.15, 0.15),
    (0.85, 0.15),
    (0.85, 0.85),
    (0.15, 0.85),
    (0.5, 0.15),
    (0.5, 0.85),
];

/// Return normalized `[0.0..1.0]` calibration points for `5`, `6`, `7`, or `9` points.
pub fn calibration_points(count: usize) -> Vec<(f64, f64)> {
    match count {
        5 => vec![
            (0.5, 0.5),
            (0.15, 0.15),
            (0.85, 0.15),
            (0.85, 0.85),
            (0.15, 0.85),
        ],
        6 => vec![
            (0.15, 0.2),
            (0.5, 0.2),
            (0.85, 0.2),
            (0.85, 0.8),
            (0.5, 0.8),
            (0.15, 0.8),
        ],
        9 => vec![
            (0.5, 0.5),
            (0.15, 0.15),
            (0.5, 0.15),
            (0.85, 0.15),
            (0.85, 0.5),
            (0.85, 0.85),
            (0.5, 0.85),
            (0.15, 0.85),
            (0.15, 0.5),
        ],
        _ => DEFAULT_CALIBRATION_POINTS_7.to_vec(),
    }
}

/// Bitmask selecting which eye(s) to calibrate (`FUN_1402b4490`, `FUN_1402b5290`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum EyeMask {
    Left = 1,
    Right = 2,
    Both = 3,
}

/// Physical mounting offset vectors returned by `get_geometry_mounting` (opcode `1480`).
#[derive(Debug, Clone, Serialize)]
pub struct GeometryMounting {
    pub lower: Vec3,
    pub upper: Vec3,
}

fn push_vec3_f64(enc: &mut TlvEncoder, v: &Vec3) {
    enc.push_tag(TAG_VEC3_F64);
    enc.push_fixed64(v.x);
    enc.push_fixed64(v.y);
    enc.push_fixed64(v.z);
}

/// Encode `OP_SET_DISPLAY_AREA` (`1440`) payload matching `FUN_1402c6f40`.
pub fn encode_set_display_area(area: &DisplayArea) -> Vec<u8> {
    let mut enc = TlvEncoder::new();
    push_vec3_f64(&mut enc, &area.top_left);
    push_vec3_f64(&mut enc, &area.top_right);
    push_vec3_f64(&mut enc, &area.bottom_left);
    enc.push_tag(TAG_SET_DISPLAY_AREA_META);
    enc.push_u32(SET_DISPLAY_AREA_META_VALUE);
    enc.into_bytes()
}

/// Encode a 2D normalized calibration point payload (`FUN_1402c4a20`, `FUN_1402c4c70`, `FUN_1402c4e00`).
pub fn encode_calibration_point_2d(x: f64, y: f64, eye_mask: EyeMask) -> Vec<u8> {
    let mut enc = TlvEncoder::new();
    enc.push_fixed64(x);
    enc.push_fixed64(y);
    enc.push_u32(eye_mask as u32);
    enc.into_bytes()
}

/// Encode a raw calibration profile blob for `OP_CALIBRATION_APPLY` (`1110`, `FUN_1402c5050`).
pub fn encode_calibration_blob(data: &[u8]) -> Vec<u8> {
    let mut enc = TlvEncoder::new();
    enc.push_blob(data);
    enc.into_bytes()
}

/// Parse 2 `Vec3` items returned by `OP_GET_GEOMETRY_MOUNTING` (`1480`).
pub fn parse_geometry_mounting(tlvs: &[TlvItem]) -> Result<GeometryMounting> {
    let mut idx = 0usize;
    let lower = parse_vec3(tlvs, &mut idx)
        .map_err(|_| DriverError::Protocol("get_geometry_mounting missing lower vec3".into()))?;
    let upper = parse_vec3(tlvs, &mut idx)
        .map_err(|_| DriverError::Protocol("get_geometry_mounting missing upper vec3".into()))?;
    Ok(GeometryMounting { lower, upper })
}

/// Extract the raw calibration blob from `OP_CALIBRATION_RETRIEVE` (`1100`).
pub fn parse_calibration_blob(tlvs: &[TlvItem]) -> Result<Vec<u8>> {
    tlvs.iter()
        .find_map(TlvItem::as_blob)
        .map(|b| b.to_vec())
        .ok_or_else(|| {
            DriverError::Protocol("calibration_retrieve response missing blob payload".into())
        })
}

/// Extract the calibrated eye bitmask from per-eye calibration responses (`1032`, `1071`).
pub fn parse_calibrated_eyes_mask(tlvs: &[TlvItem]) -> Result<u32> {
    tlvs.iter()
        .find_map(TlvItem::as_u32)
        .ok_or_else(|| DriverError::Protocol("per-eye calibration response missing eye mask".into()))
}

/// Compute 3D display area corners (mm) in Tobii tracker UCS coordinates.
///
/// Bottom edge lies at `y = bottom_offset_mm`, `z = 0.0`. The screen plane rises upward
/// tilted back by `tilt_deg` so `||TR - TL|| == width_mm` and `||TL - BL|| == height_mm`.
pub fn calculate_display_area(
    width_mm: f64,
    height_mm: f64,
    offset_x_mm: f64,
    bottom_offset_mm: f64,
    tilt_deg: f64,
) -> DisplayArea {
    let half_w = width_mm * 0.5;
    let rad = tilt_deg.to_radians();
    let dy = height_mm * rad.cos();
    let dz = -height_mm * rad.sin();
    DisplayArea {
        top_left: Vec3 {
            x: crate::verified::display_corner_x(half_w, offset_x_mm, false),
            y: bottom_offset_mm + dy,
            z: dz,
        },
        top_right: Vec3 {
            x: crate::verified::display_corner_x(half_w, offset_x_mm, true),
            y: bottom_offset_mm + dy,
            z: dz,
        },
        bottom_left: Vec3 {
            x: crate::verified::display_corner_x(half_w, offset_x_mm, false),
            y: bottom_offset_mm,
            z: 0.0,
        },
    }
}

/// Compute `(width_mm, height_mm, offset_x_mm, DisplayArea)` from normalized alignment
/// guide line positions (`MovingLinesScreenPlaneSetup`: `offset_x = ((l + r)*0.5 - 0.5) * w`).
pub fn calculate_display_from_guides(
    left_norm: f64,
    right_norm: f64,
    aspect_w: f64,
    aspect_h: f64,
    guide_width_mm: f64,
    bottom_offset_mm: f64,
    tilt_deg: f64,
) -> Result<(f64, f64, f64, DisplayArea)> {
    let span = right_norm - left_norm;
    if !left_norm.is_finite()
        || !right_norm.is_finite()
        || !crate::verified::guide_span_valid(left_norm, right_norm)
    {
        return Err(DriverError::Protocol(format!(
            "invalid alignment guide span {span:.4} (expected 0.01..=1.0)"
        )));
    }
    if aspect_w <= 0.0 || aspect_h <= 0.0 || guide_width_mm <= 0.0 {
        return Err(DriverError::Protocol(
            "aspect ratio and guide width must be positive".into(),
        ));
    }
    let width_mm = crate::verified::guide_display_width_mm(left_norm, right_norm, guide_width_mm);
    let height_mm = crate::verified::guide_display_height_mm(width_mm, aspect_w, aspect_h);
    let offset_x_mm = crate::verified::guide_offset_x_mm(left_norm, right_norm, width_mm);
    let area = calculate_display_area(width_mm, height_mm, offset_x_mm, bottom_offset_mm, tilt_deg);
    Ok((width_mm, height_mm, offset_x_mm, area))
}

/// Derive physical `(width_mm, height_mm)` from a 3D `DisplayArea`.
pub fn display_area_dimensions_mm(area: &DisplayArea) -> (f64, f64) {
    let dist = |a: &Vec3, b: &Vec3| -> f64 {
        ((a.x - b.x).powi(2) + (a.y - b.y).powi(2) + (a.z - b.z).powi(2)).sqrt()
    };
    (dist(&area.top_right, &area.top_left), dist(&area.top_left, &area.bottom_left))
}

impl TobiiClient {
    /// Opcode `1440` (`set_display_area`, `FUN_1402bf4f0` -> `FUN_1402c6f40`).
    pub fn set_display_area(&mut self, area: &DisplayArea) -> Result<()> {
        let body = encode_set_display_area(area);
        let _ = self.request(OP_SET_DISPLAY_AREA, &body, Duration::from_secs(3))?;
        Ok(())
    }

    /// Opcode `1480` (`get_geometry_mounting`).
    pub fn get_geometry_mounting(&mut self) -> Result<GeometryMounting> {
        let resp = self.request(OP_GET_GEOMETRY_MOUNTING, &[], Duration::from_secs(3))?;
        parse_geometry_mounting(&resp.decode_tlvs()?)
    }

    /// Opcode `1010` (`calibration_start`, `FUN_1402b51f0`).
    pub fn calibration_start(&mut self) -> Result<()> {
        let _ = self.request(OP_CALIBRATION_START, &[], Duration::from_secs(3))?;
        Ok(())
    }

    /// Opcode `1011` (`calibration_start_per_eye`, `FUN_1402b5290`).
    pub fn calibration_start_per_eye(&mut self, eyes: EyeMask) -> Result<()> {
        let mut enc = TlvEncoder::new();
        enc.push_u32(eyes as u32);
        let _ = self.request(
            OP_CALIBRATION_START_PER_EYE,
            &enc.into_bytes(),
            Duration::from_secs(3),
        )?;
        Ok(())
    }

    /// Opcode `1020` (`calibration_stop`, `FUN_1402b5350`).
    pub fn calibration_stop(&mut self) -> Result<()> {
        let _ = self.request(OP_CALIBRATION_STOP, &[], Duration::from_secs(3))?;
        Ok(())
    }

    /// Opcode `1060` (`calibration_clear`, `FUN_1402b4920`).
    pub fn calibration_clear(&mut self) -> Result<()> {
        let _ = self.request(OP_CALIBRATION_CLEAR, &[], Duration::from_secs(3))?;
        Ok(())
    }

    /// Opcode `1030` (`calibration_collect_data_2d`, `FUN_1402b42c0`).
    pub fn calibration_collect_data_2d(&mut self, x: f64, y: f64) -> Result<()> {
        let body = encode_calibration_point_2d(x, y, EyeMask::Both);
        let _ = self.request(OP_CALIBRATION_COLLECT_DATA_2D, &body, Duration::from_secs(15))?;
        Ok(())
    }

    /// Opcode `1032` (`calibration_add_point_per_eye`, `FUN_1402b4490`).
    pub fn calibration_add_point_per_eye(&mut self, x: f64, y: f64, eyes: EyeMask) -> Result<u32> {
        let body = encode_calibration_point_2d(x, y, eyes);
        let resp = self.request(OP_CALIBRATION_ADD_POINT_PER_EYE, &body, Duration::from_secs(10))?;
        parse_calibrated_eyes_mask(&resp.decode_tlvs()?)
    }

    /// Opcode `1080` (`calibration_discard_data_2d`, `FUN_1402b4ca0`).
    pub fn calibration_discard_data_2d(&mut self, x: f64, y: f64) -> Result<()> {
        let body = encode_calibration_point_2d(x, y, EyeMask::Both);
        let _ = self.request(OP_CALIBRATION_DISCARD_DATA_2D, &body, Duration::from_secs(3))?;
        Ok(())
    }

    /// Opcode `1070` (`calibration_compute_and_apply`, `FUN_1402b49c0`).
    pub fn calibration_compute_and_apply(&mut self) -> Result<()> {
        let _ = self.request(OP_CALIBRATION_COMPUTE_AND_APPLY, &[], Duration::from_secs(30))?;
        Ok(())
    }

    /// Opcode `1071` (`calibration_compute_and_apply_per_eye`, `FUN_1402b4a60`).
    pub fn calibration_compute_and_apply_per_eye(&mut self) -> Result<u32> {
        let resp = self.request(
            OP_CALIBRATION_COMPUTE_AND_APPLY_PER_EYE,
            &[],
            Duration::from_secs(30),
        )?;
        parse_calibrated_eyes_mask(&resp.decode_tlvs()?)
    }

    /// Opcode `1100` (`calibration_retrieve`, `FUN_1402b4f80`).
    pub fn calibration_retrieve(&mut self) -> Result<Vec<u8>> {
        let resp = self.request(OP_CALIBRATION_RETRIEVE, &[], Duration::from_secs(15))?;
        parse_calibration_blob(&resp.decode_tlvs()?)
    }

    /// Opcode `1110` (`calibration_apply`, `FUN_1402b4720`).
    pub fn calibration_apply(&mut self, blob: &[u8]) -> Result<()> {
        let body = encode_calibration_blob(blob);
        let _ = self.request(OP_CALIBRATION_APPLY, &body, Duration::from_secs(3))?;
        Ok(())
    }
}

/// Directory storing saved calibration profile blobs (`*.bin`).
pub fn profiles_dir() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        if !xdg.is_empty() {
            return PathBuf::from(xdg).join("tobii5").join("profiles");
        }
    }
    #[cfg(windows)]
    if let Ok(appdata) = std::env::var("APPDATA") {
        if !appdata.is_empty() {
            return PathBuf::from(appdata).join("tobii5").join("profiles");
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        if !home.is_empty() {
            return PathBuf::from(home).join(".config").join("tobii5").join("profiles");
        }
    }
    PathBuf::from(".tobii5").join("profiles")
}

/// Validate a profile name against `[A-Za-z0-9_-]+` to prevent path traversal.
pub fn sanitize_profile_name(name: &str) -> Result<String> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.len() > 64 {
        return Err(DriverError::Protocol(
            "profile name must be 1..=64 characters".into(),
        ));
    }
    if !trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(DriverError::Protocol(format!(
            "invalid profile name '{trimmed}': only ASCII letters, digits, '-' and '_' are allowed"
        )));
    }
    Ok(trimmed.to_string())
}

/// Save raw calibration bytes to `<profiles_dir>/<name>.bin`.
pub fn save_profile_blob(name: &str, data: &[u8]) -> Result<PathBuf> {
    let safe = sanitize_profile_name(name)?;
    let dir = profiles_dir();
    fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{safe}.bin"));
    fs::write(&path, data)?;
    Ok(path)
}

/// Load raw calibration bytes from `<profiles_dir>/<name>.bin`.
pub fn load_profile_blob(name: &str) -> Result<Vec<u8>> {
    let safe = sanitize_profile_name(name)?;
    let path = profiles_dir().join(format!("{safe}.bin"));
    Ok(fs::read(path)?)
}

/// List saved `(name, byte_len)` calibration profiles sorted by name.
pub fn list_profiles() -> Result<Vec<(String, u64)>> {
    let dir = profiles_dir();
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) == Some("bin") {
            if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                out.push((stem.to_string(), entry.metadata()?.len()));
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ttp::decode_tlvs;

    #[test]
    fn encodes_and_decodes_calibration_tlvs() {
        let area = calculate_display_area(597.0, 336.0, 12.0, 15.0, 20.0);
        let raw = encode_set_display_area(&area);
        let tlvs = decode_tlvs(&raw).unwrap();
        assert_eq!(tlvs.len(), 14);
        assert_eq!(tlvs[0], TlvItem::Tag(TAG_VEC3_F64));
        assert_eq!(tlvs[12], TlvItem::Tag(TAG_SET_DISPLAY_AREA_META));
        assert_eq!(tlvs[13], TlvItem::U32(SET_DISPLAY_AREA_META_VALUE));
        let mut idx = 0usize;
        let tl = parse_vec3(&tlvs, &mut idx).unwrap();
        assert!((tl.x - area.top_left.x).abs() < 1e-6);

        let pt_raw = encode_calibration_point_2d(0.25, 0.75, EyeMask::Left);
        let pt_tlvs = decode_tlvs(&pt_raw).unwrap();
        assert_eq!(pt_tlvs.len(), 3);
        assert!((pt_tlvs[0].as_f64().unwrap() - 0.25).abs() < 1e-6);
        assert!((pt_tlvs[1].as_f64().unwrap() - 0.75).abs() < 1e-6);
        assert_eq!(pt_tlvs[2].as_u32(), Some(EyeMask::Left as u32));

        let blob_raw = encode_calibration_blob(&[1, 2, 3, 4, 5]);
        let blob_tlvs = decode_tlvs(&blob_raw).unwrap();
        assert_eq!(parse_calibration_blob(&blob_tlvs).unwrap(), vec![1, 2, 3, 4, 5]);
        assert_eq!(parse_calibrated_eyes_mask(&[TlvItem::U32(3)]).unwrap(), 3);

        let mut m_enc = TlvEncoder::new();
        push_vec3_f64(&mut m_enc, &Vec3 { x: 0.0, y: 0.0, z: -14.73 });
        push_vec3_f64(&mut m_enc, &Vec3 { x: 0.0, y: -13.42, z: 2.0 });
        let m_tlvs = decode_tlvs(&m_enc.into_bytes()).unwrap();
        let mount = parse_geometry_mounting(&m_tlvs).unwrap();
        assert!((mount.lower.z - (-14.73)).abs() < 1e-5);
        assert!((mount.upper.y - (-13.42)).abs() < 1e-5);
    }

    #[test]
    fn display_area_geometry_and_guides() {
        let area = calculate_display_area(597.0, 336.0, 0.0, 15.0, 20.0);
        let (w, h) = display_area_dimensions_mm(&area);
        assert!((w - 597.0).abs() < 1e-6);
        assert!((h - 336.0).abs() < 1e-6);

        let (gw, gh, ox, garea) =
            calculate_display_from_guides(0.25, 0.75, 16.0, 9.0, IS5_GUIDE_WIDTH_MM, 15.0, 20.0)
                .unwrap();
        assert!((gw - 504.0).abs() < 1e-6);
        assert!((gh - 283.5).abs() < 1e-6);
        assert!(ox.abs() < 1e-6);
        let (dw, dh) = display_area_dimensions_mm(&garea);
        assert!((dw - gw).abs() < 1e-6);
        assert!((dh - gh).abs() < 1e-6);

        let (_, _, ox_shifted, _) =
            calculate_display_from_guides(0.30, 0.80, 16.0, 9.0, IS5_GUIDE_WIDTH_MM, 15.0, 20.0)
                .unwrap();
        assert!((ox_shifted - 25.2).abs() < 1e-5);
    }

    #[test]
    fn profile_name_validation_rejects_traversal() {
        assert_eq!(sanitize_profile_name("default").unwrap(), "default");
        assert_eq!(sanitize_profile_name("my_desk-01").unwrap(), "my_desk-01");
        assert!(sanitize_profile_name("").is_err());
        assert!(sanitize_profile_name("../evil").is_err());
        assert!(sanitize_profile_name("a/b").is_err());
        assert!(sanitize_profile_name("a\\b").is_err());
    }
}
