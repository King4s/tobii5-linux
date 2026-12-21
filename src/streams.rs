//! Stream packet decoders for Tobii IS5 / EyeChip telemetry streams (`MessageType::Stream` / `'S'`).
//!
//! Verified against `FUN_1402ce2a0`, `FUN_1402c1c30`, `FUN_1402c3400`,
//! `FUN_1402c4500`, `FUN_1403af980`, and live USB captures from `IS5_Large_Eyetracker_5`.

use crate::ttp::{parse_vec2, parse_vec3, TlvItem, TtpPacket, Vec3, TAG_STREAM_COLUMN, TAG_TIMESTAMP};
use serde::Serialize;
use std::collections::BTreeMap;

pub const STREAM_GAZE: u32 = 0x0500;          // 1280
pub const STREAM_IR_IMAGE_1: u32 = 0x0501;    // 1281 (280x280 8-bit IR sensor blob)
pub const STREAM_NOTIFY: u32 = 0x0504;        // 1284
pub const STREAM_WEARABLE: u32 = 0x0505;      // 1285
pub const STREAM_HEAD_POSE: u32 = 0x0509;     // 1289
pub const STREAM_IR_IMAGE_2: u32 = 0x050E;    // 1294 (280x280 8-bit IR sensor blob)
pub const STREAM_USER_PRESENCE: u32 = 0x1770; // 6000
pub const STREAM_IS5_SYNC: u32 = 0x1771;      // 6001

/// Decoded stream event emitted by the tracker.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TrackerEvent {
    Gaze(GazeSample),
    HeadPose(HeadPoseSample),
    Presence {
        stream_id: u32,
        timestamp_us: Option<u64>,
        present: bool,
    },
    Raw {
        stream_id: u32,
        columns: BTreeMap<u32, Vec<TlvItem>>,
        unscoped: Vec<TlvItem>,
    },
}

#[derive(Debug, Clone, Serialize)]
pub struct GazeSample {
    pub timestamp_us: u64,
    pub frame_counter: Option<u32>,
    pub gaze_valid: bool,
    pub gaze_point: Option<[f64; 2]>,
    pub left_eye_valid: bool,
    pub right_eye_valid: bool,
    pub left_eye_origin: Option<Vec3>,
    pub right_eye_origin: Option<Vec3>,
    pub left_gaze_point: Option<Vec3>,
    pub right_gaze_point: Option<Vec3>,
    pub left_pupil_mm: Option<f32>,
    pub right_pupil_mm: Option<f32>,
    pub left_eye_trackbox: Option<Vec3>,
    pub right_eye_trackbox: Option<Vec3>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub extra_columns: BTreeMap<u32, Vec<TlvItem>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct HeadPoseSample {
    pub stream_id: u32,
    pub timestamp_us: u64,
    pub valid: bool,
    pub position_mm: Option<Vec3>,
    pub rotation_deg: Option<Vec3>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub extra_columns: BTreeMap<u32, Vec<TlvItem>>,
}

/// Split a TTP stream payload into `(column_map, unscoped_tlvs)` using
/// `TAG_STREAM_COLUMN` (`0x00020BB9`) + `u32 col_id` boundaries (`FUN_1403af980`).
pub fn split_stream_columns(items: &[TlvItem]) -> (BTreeMap<u32, Vec<TlvItem>>, Vec<TlvItem>) {
    let mut columns: BTreeMap<u32, Vec<TlvItem>> = BTreeMap::new();
    let mut unscoped = Vec::new();
    let mut current_col: Option<u32> = None;

    let mut i = 0usize;
    while i < items.len() {
        match &items[i] {
            TlvItem::Tag(tag) if *tag == TAG_STREAM_COLUMN => {
                if let Some(col_id) = items.get(i + 1).and_then(TlvItem::as_u32) {
                    current_col = Some(col_id);
                    columns.entry(col_id).or_default();
                    i += 2;
                    continue;
                }
            }
            // Stream row header tag: `(col_count + 1) << 16 | 0x0100`
            TlvItem::Tag(tag) if (*tag & 0xFFFF) == 0x0100 => {
                i += 1;
                continue;
            }
            _ => {}
        }

        if let Some(col_id) = current_col {
            columns.entry(col_id).or_default().push(items[i].clone());
        } else {
            unscoped.push(items[i].clone());
        }
        i += 1;
    }

    (columns, unscoped)
}

/// Decode a complete TTP `Stream` packet into a `TrackerEvent`.
pub fn decode_stream_packet(pkt: &TtpPacket, include_raw: bool) -> TrackerEvent {
    let stream_id = pkt.header.opcode;
    let tlvs = match pkt.decode_tlvs() {
        Ok(t) => t,
        Err(e) => {
            tracing::warn!("failed to decode TLVs on stream 0x{:04x}: {}", stream_id, e);
            return TrackerEvent::Raw {
                stream_id,
                columns: BTreeMap::new(),
                unscoped: Vec::new(),
            };
        }
    };

    let (columns, unscoped) = split_stream_columns(&tlvs);

    match stream_id {
        STREAM_GAZE => TrackerEvent::Gaze(decode_gaze_columns(columns, &unscoped, include_raw)),
        STREAM_HEAD_POSE | STREAM_WEARABLE => {
            TrackerEvent::HeadPose(decode_head_pose(stream_id, columns, &unscoped, include_raw))
        }
        STREAM_NOTIFY | STREAM_USER_PRESENCE => decode_presence(stream_id, &columns, &tlvs),
        _ => TrackerEvent::Raw {
            stream_id,
            columns,
            unscoped,
        },
    }
}

fn first_timestamp(columns: &BTreeMap<u32, Vec<TlvItem>>, fallback: &[TlvItem]) -> u64 {
    if let Some(vals) = columns.get(&1) {
        if let Some(ts) = vals.iter().find_map(TlvItem::as_u64) {
            return ts;
        }
    }
    for (idx, item) in fallback.iter().enumerate() {
        if let TlvItem::Tag(t) = item {
            if *t == TAG_TIMESTAMP {
                if let Some(ts) = fallback.get(idx + 1).and_then(TlvItem::as_u64) {
                    return ts;
                }
            }
        }
        if let Some(ts) = match item {
            TlvItem::U64(v) => Some(*v),
            TlvItem::I64(v) if *v >= 0 => Some(*v as u64),
            _ => None,
        } {
            return ts;
        }
    }
    0
}

fn col_u32(columns: &BTreeMap<u32, Vec<TlvItem>>, col: u32) -> Option<u32> {
    columns.get(&col)?.iter().find_map(TlvItem::as_u32)
}

fn extract_first_vec2(items: &[TlvItem]) -> Option<[f64; 2]> {
    for i in 0..items.len() {
        let mut cursor = i;
        if let Ok(v) = parse_vec2(items, &mut cursor) {
            return Some(v);
        }
    }
    let floats: Vec<f64> = items.iter().filter_map(TlvItem::as_f64).collect();
    (floats.len() >= 2).then(|| [floats[0], floats[1]])
}

fn extract_first_vec3(items: &[TlvItem]) -> Option<Vec3> {
    for i in 0..items.len() {
        let mut cursor = i;
        if let Ok(v) = parse_vec3(items, &mut cursor) {
            return Some(v);
        }
    }
    let floats: Vec<f64> = items.iter().filter_map(TlvItem::as_f64).collect();
    (floats.len() >= 3).then(|| Vec3 {
        x: floats[0],
        y: floats[1],
        z: floats[2],
    })
}

fn col_pupil_mm(columns: &BTreeMap<u32, Vec<TlvItem>>, col: u32) -> Option<f32> {
    let val = columns.get(&col)?.iter().find_map(TlvItem::as_f32)?;
    (val > 0.0).then_some(val)
}

fn decode_gaze_columns(
    mut columns: BTreeMap<u32, Vec<TlvItem>>,
    unscoped: &[TlvItem],
    include_raw: bool,
) -> GazeSample {
    let timestamp_us = first_timestamp(&columns, unscoped);
    let frame_counter = col_u32(&columns, 20);

    // Live IS5 0x0500 semantics verified on IS5_Large_Eyetracker_5 (FW 02a1a6a977):
    // - Eye validity cols 7 (left) & 13 (right): 0 = valid, non-zero (e.g. 4) = invalid.
    // - 3D eye origins (mm): cols 2/8 (UCS) with tracker-local fallback cols 34/36.
    // - 3D gaze point (mm): cols 4/10; pupil diameter (mm): cols 6/12 (> 0 when valid).
    // - TrackBox-normalized [0..1] eye positions: cols 3/9, and cols 37/39 (validity 38/40).
    // - Combined gaze validity: cols 31 (filtered) & 27 (unfiltered); 2D Vec2 at 32/28.
    let left_eye_valid = col_u32(&columns, 7).map(|v| v == 0).unwrap_or(false);
    let right_eye_valid = col_u32(&columns, 13).map(|v| v == 0).unwrap_or(false);

    let col31_valid = col_u32(&columns, 31).map(|v| v != 0).unwrap_or(false);
    let col27_valid = col_u32(&columns, 27).map(|v| v != 0).unwrap_or(false);
    let gaze_valid = col31_valid || col27_valid;

    let gaze_point = if col31_valid {
        columns.get(&32).and_then(|v| extract_first_vec2(v))
    } else if col27_valid {
        columns.get(&28).and_then(|v| extract_first_vec2(v))
    } else {
        None
    };

    let left_eye_origin = if left_eye_valid {
        columns
            .get(&2)
            .and_then(|v| extract_first_vec3(v))
            .or_else(|| columns.get(&34).and_then(|v| extract_first_vec3(v)))
    } else {
        None
    };
    let right_eye_origin = if right_eye_valid {
        columns
            .get(&8)
            .and_then(|v| extract_first_vec3(v))
            .or_else(|| columns.get(&36).and_then(|v| extract_first_vec3(v)))
    } else {
        None
    };
    let left_gaze_point = if left_eye_valid {
        columns.get(&4).and_then(|v| extract_first_vec3(v))
    } else {
        None
    };
    let right_gaze_point = if right_eye_valid {
        columns.get(&10).and_then(|v| extract_first_vec3(v))
    } else {
        None
    };

    let left_pupil_mm = if left_eye_valid {
        col_pupil_mm(&columns, 6)
    } else {
        None
    };
    let right_pupil_mm = if right_eye_valid {
        col_pupil_mm(&columns, 12)
    } else {
        None
    };

    let col38_valid = col_u32(&columns, 38).map(|v| v != 0).unwrap_or(false);
    let left_eye_trackbox = if col38_valid {
        columns.get(&37).and_then(|v| extract_first_vec3(v))
    } else if left_eye_valid {
        columns.get(&3).and_then(|v| extract_first_vec3(v))
    } else {
        None
    };

    let col40_valid = col_u32(&columns, 40).map(|v| v != 0).unwrap_or(false);
    let right_eye_trackbox = if col40_valid {
        columns.get(&39).and_then(|v| extract_first_vec3(v))
    } else if right_eye_valid {
        columns.get(&9).and_then(|v| extract_first_vec3(v))
    } else {
        None
    };

    if !include_raw {
        columns.clear();
    }

    GazeSample {
        timestamp_us,
        frame_counter,
        gaze_valid,
        gaze_point,
        left_eye_valid,
        right_eye_valid,
        left_eye_origin,
        right_eye_origin,
        left_gaze_point,
        right_gaze_point,
        left_pupil_mm,
        right_pupil_mm,
        left_eye_trackbox,
        right_eye_trackbox,
        extra_columns: columns,
    }
}

fn decode_head_pose(
    stream_id: u32,
    mut columns: BTreeMap<u32, Vec<TlvItem>>,
    unscoped: &[TlvItem],
    include_raw: bool,
) -> HeadPoseSample {
    let timestamp_us = first_timestamp(&columns, unscoped);
    let mut valid = columns
        .get(&2)
        .and_then(|c| c.iter().find_map(TlvItem::as_u32))
        .map(|v| v != 0)
        .unwrap_or(false);

    let mut position_mm = columns.get(&3).and_then(|c| extract_first_vec3(c));
    let mut rotation_deg = columns.get(&4).and_then(|c| extract_first_vec3(c));

    // If unscoped (non-columnar packet), scan unscoped vec3 sequence directly.
    if position_mm.is_none() || rotation_deg.is_none() {
        let mut idx = 0usize;
        let mut vecs = Vec::new();
        while idx < unscoped.len() {
            if let Ok(v) = parse_vec3(unscoped, &mut idx) {
                vecs.push(v);
            } else {
                idx += 1;
            }
        }
        if position_mm.is_none() && !vecs.is_empty() {
            position_mm = Some(vecs[0]);
            valid = true;
        }
        if rotation_deg.is_none() && vecs.len() >= 2 {
            rotation_deg = Some(vecs[1]);
        }
    } else {
        valid = valid || (position_mm.is_some() && rotation_deg.is_some());
    }

    if !include_raw {
        columns.clear();
    }

    HeadPoseSample {
        stream_id,
        timestamp_us,
        valid,
        position_mm,
        rotation_deg,
        extra_columns: columns,
    }
}

fn decode_presence(
    stream_id: u32,
    columns: &BTreeMap<u32, Vec<TlvItem>>,
    all_tlvs: &[TlvItem],
) -> TrackerEvent {
    let timestamp_us = {
        let ts = first_timestamp(columns, all_tlvs);
        (ts != 0).then_some(ts)
    };
    let present = columns
        .get(&2)
        .and_then(|v| v.iter().find_map(TlvItem::as_u32))
        .or_else(|| all_tlvs.iter().find_map(TlvItem::as_u32))
        .map(|v| v != 0)
        .unwrap_or(false);

    TrackerEvent::Presence {
        stream_id,
        timestamp_us,
        present,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ttp::{TlvEncoder, TtpHeader, TAG_VEC2_F64, TAG_VEC3_F32, TAG_VEC3_F64};

    fn push_col(enc: &mut TlvEncoder, col: u32) {
        enc.push_tag(TAG_STREAM_COLUMN);
        enc.push_u32(col);
    }

    #[test]
    fn decodes_columnar_gaze_sample() {
        let mut enc = TlvEncoder::new();
        enc.push_tag((10 << 16) | 0x0100);
        push_col(&mut enc, 1);
        enc.push_u64(12_345_678);

        push_col(&mut enc, 2);
        enc.push_tag(TAG_VEC3_F64);
        enc.push_fixed64(-32.0);
        enc.push_fixed64(45.0);
        enc.push_fixed64(620.0);

        push_col(&mut enc, 6);
        enc.push_fixed32(4.5);

        push_col(&mut enc, 7);
        enc.push_u32(0); // left eye valid

        push_col(&mut enc, 20);
        enc.push_u32(42);

        push_col(&mut enc, 27);
        enc.push_u32(1); // gaze valid

        push_col(&mut enc, 28);
        enc.push_tag(TAG_VEC2_F64);
        enc.push_fixed64(0.5);
        enc.push_fixed64(0.25);

        push_col(&mut enc, 37);
        enc.push_tag(TAG_VEC3_F64);
        enc.push_fixed64(0.63);
        enc.push_fixed64(0.24);
        enc.push_fixed64(0.43);

        push_col(&mut enc, 38);
        enc.push_u32(1); // left trackbox valid

        let pkt = TtpPacket {
            header: TtpHeader {
                msg_type_raw: 0x53,
                seq_id: 99,
                flags: 0,
                opcode: STREAM_GAZE,
                status: 0,
                payload_len: 0,
            },
            body: enc.into_bytes(),
        };

        match decode_stream_packet(&pkt, false) {
            TrackerEvent::Gaze(g) => {
                assert_eq!(g.timestamp_us, 12_345_678);
                assert_eq!(g.frame_counter, Some(42));
                assert!(g.gaze_valid);
                assert!(g.left_eye_valid);
                assert!(!g.right_eye_valid);
                let gp = g.gaze_point.unwrap();
                assert!((gp[0] - 0.5).abs() < 1e-6);
                assert!((gp[1] - 0.25).abs() < 1e-6);
                assert!((g.left_eye_origin.unwrap().z - 620.0).abs() < 1e-6);
                assert!((g.left_pupil_mm.unwrap() - 4.5).abs() < 1e-3);
                assert!((g.left_eye_trackbox.unwrap().x - 0.63).abs() < 1e-3);
            }
            _ => panic!("expected Gaze event"),
        }

        // Verify invalid/untracked hardware sample stays marked invalid
        let mut inv = TlvEncoder::new();
        inv.push_tag((4 << 16) | 0x0100);
        push_col(&mut inv, 1);
        inv.push_u64(100);
        push_col(&mut inv, 7);
        inv.push_u32(4);
        push_col(&mut inv, 27);
        inv.push_u32(0);
        push_col(&mut inv, 38);
        inv.push_u32(0);
        let pkt_inv = TtpPacket {
            header: TtpHeader {
                msg_type_raw: 0x53,
                seq_id: 100,
                flags: 0,
                opcode: STREAM_GAZE,
                status: 0,
                payload_len: 0,
            },
            body: inv.into_bytes(),
        };
        match decode_stream_packet(&pkt_inv, false) {
            TrackerEvent::Gaze(g) => {
                assert!(!g.gaze_valid);
                assert!(!g.left_eye_valid);
                assert!(g.left_eye_trackbox.is_none());
                assert!(g.left_pupil_mm.is_none());
                assert!(g.gaze_point.is_none());
                assert!(g.left_eye_origin.is_none());
            }
            _ => panic!("expected Gaze event"),
        }
    }

    #[test]
    fn decodes_head_pose_sample() {
        let mut enc = TlvEncoder::new();
        enc.push_tag(TAG_TIMESTAMP);
        enc.push_u64(999_000);
        enc.push_tag(TAG_VEC3_F32);
        enc.push_fixed32(10.0);
        enc.push_fixed32(-20.0);
        enc.push_fixed32(650.0);
        enc.push_tag(TAG_VEC3_F32);
        enc.push_fixed32(12.5);
        enc.push_fixed32(-5.5);
        enc.push_fixed32(1.0);

        let pkt = TtpPacket {
            header: TtpHeader {
                msg_type_raw: 0x53,
                seq_id: 100,
                flags: 0,
                opcode: STREAM_HEAD_POSE,
                status: 0,
                payload_len: 0,
            },
            body: enc.into_bytes(),
        };

        match decode_stream_packet(&pkt, false) {
            TrackerEvent::HeadPose(hp) => {
                assert_eq!(hp.timestamp_us, 999_000);
                assert!(hp.valid);
                assert!((hp.position_mm.unwrap().z - 650.0).abs() < 1e-3);
                assert!((hp.rotation_deg.unwrap().x - 12.5).abs() < 1e-3);
            }
            _ => panic!("expected HeadPose"),
        }
    }
}
