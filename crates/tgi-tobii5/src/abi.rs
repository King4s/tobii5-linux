//! Exact `#[repr(C)]` ABI structs matching `tobii_gameintegration_x64.dll`
//! (`0x180001e90..0x1800023c0` verified from ETS2's shipped binary).

use std::ffi::c_char;

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct GazePoint {
    pub timestamp_us: i64,
    pub x: f32,
    pub y: f32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct Position {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct Rotation {
    pub yaw_degrees: f32,
    pub pitch_degrees: f32,
    pub roll_degrees: f32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct Transformation {
    pub rotation: Rotation,
    pub position: Position,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct HeadPose {
    pub rotation: Rotation,
    pub position: Position,
    pub timestamp_us: i64,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct Rectangle {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct SensitivityGradientSettings {
    pub exponent: f32,
    pub inflection_point: f32,
    pub start_point: f32,
    pub end_point: f32,
}

impl Default for SensitivityGradientSettings {
    fn default() -> Self {
        Self {
            exponent: 1.0,
            inflection_point: 0.5,
            start_point: 0.0,
            end_point: 1.0,
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct HeadViewAutoCenterSettings {
    pub is_enabled: bool,
    pub _pad: [u8; 3],
    pub normalize_faster_gaze_dead_zone_size: f32,
    pub extended_view_max_angle_deg: f32,
    pub max_angle_deg: f32,
    pub max_distance_cm: f32,
    pub faster_normalization_factor: f32,
    pub position_factor: f32,
    pub rotation_factor: f32,
}

impl Default for HeadViewAutoCenterSettings {
    fn default() -> Self {
        Self {
            is_enabled: true,
            _pad: [0; 3],
            normalize_faster_gaze_dead_zone_size: 0.35,
            extended_view_max_angle_deg: 10.0,
            max_angle_deg: 5.0,
            max_distance_cm: 15.0,
            faster_normalization_factor: 1.0,
            position_factor: 0.1,
            rotation_factor: 0.01,
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ExtendedViewSimpleSettings {
    pub gaze_head_ratio: f32,
    pub max_yaw_angle_degrees: f32,
    pub max_pitch_up_angle_degrees: f32,
    pub max_pitch_down_angle_degrees: f32,
    pub center_dead_zone_size: f32,
    pub gaze_sensitivity: f32,
    pub head_sensitivity: f32,
}

impl Default for ExtendedViewSimpleSettings {
    fn default() -> Self {
        Self {
            gaze_head_ratio: 0.85,
            max_yaw_angle_degrees: 90.0,
            max_pitch_up_angle_degrees: 70.0,
            max_pitch_down_angle_degrees: 40.0,
            center_dead_zone_size: 0.5,
            gaze_sensitivity: 1.0,
            head_sensitivity: 1.0,
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ExtendedViewAdvancedSettings {
    pub head_tracking_mode: u32,
    pub head_sensitivity_yaw: f32,
    pub head_sensitivity_pitch: f32,
    pub head_sensitivity_roll: f32,
    pub gaze_view_sensitivity: f32,
    pub head_view_sensitivity: f32,
    pub gaze_head_ratio: f32,
    pub head_smoothing_factor: f32,
    pub gaze_smoothing_factor: f32,
    pub raw_fields: [f32; 11],
    pub auto_center: HeadViewAutoCenterSettings,
    pub extra: [f32; 3],
}

impl Default for ExtendedViewAdvancedSettings {
    fn default() -> Self {
        Self {
            head_tracking_mode: 1,
            head_sensitivity_yaw: 1.0,
            head_sensitivity_pitch: 1.5,
            head_sensitivity_roll: 2.25,
            gaze_view_sensitivity: 0.8,
            head_view_sensitivity: 0.0,
            gaze_head_ratio: 1.0,
            head_smoothing_factor: 0.5,
            gaze_smoothing_factor: 0.235,
            raw_fields: [1.0; 11],
            auto_center: HeadViewAutoCenterSettings::default(),
            extra: [1.0; 3],
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct AimAtGazeFilterSettings {
    pub enabled: bool,
    pub _pad: [u8; 3],
    pub responsiveness: f32,
}

impl Default for AimAtGazeFilterSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            _pad: [0; 3],
            responsiveness: 0.1,
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ResponsiveFilterSettings {
    pub enabled: bool,
    pub _pad: [u8; 3],
    pub responsiveness: f32,
    pub cutoff: f32,
}

impl Default for ResponsiveFilterSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            _pad: [0; 3],
            responsiveness: 0.5,
            cutoff: 0.1,
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct BilateralFilterSettings {
    pub enabled: bool,
    pub _pad: [u8; 3],
    pub min_value: f32,
    pub max_value: f32,
    pub spatial: f32,
    pub range: f32,
}

impl Default for BilateralFilterSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            _pad: [0; 3],
            min_value: 0.0,
            max_value: 600_000.0,
            spatial: 7.0,
            range: 25.0,
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct TrackerInfo {
    pub friendly_name: *const c_char,
    pub url: *const c_char,
    pub serial_number: *const c_char,
    pub model_name: *const c_char,
    pub generation: *const c_char,
    pub firmware_version: *const c_char,
    pub display_width_mm: f32,
    pub display_height_mm: f32,
    pub is_attached: bool,
    pub _pad: [u8; 7],
    pub reserved: [u64; 4],
}

impl Default for TrackerInfo {
    fn default() -> Self {
        Self {
            friendly_name: c"Tobii Eye Tracker 5 (tobii5d)".as_ptr(),
            url: c"tobii5d://127.0.0.1:4243".as_ptr(),
            serial_number: c"IS5-TOBII5D".as_ptr(),
            model_name: c"IS5_Large_Eyetracker_5".as_ptr(),
            generation: c"IS5".as_ptr(),
            firmware_version: c"tobii5d-bridge".as_ptr(),
            display_width_mm: 590.0,
            display_height_mm: 330.0,
            is_attached: true,
            _pad: [0; 7],
            reserved: [0; 4],
        }
    }
}

// SAFETY: All C string pointers stored in TrackerInfo point to 'static string literals.
unsafe impl Send for TrackerInfo {}
unsafe impl Sync for TrackerInfo {}

// Compile-time ABI size assertions matching ETS2's shipped tobii_gameintegration_x64.dll.
const _: () = {
    assert!(std::mem::size_of::<GazePoint>() == 16);
    assert!(std::mem::size_of::<Position>() == 12);
    assert!(std::mem::size_of::<Rotation>() == 12);
    assert!(std::mem::size_of::<Transformation>() == 24);
    assert!(std::mem::size_of::<HeadPose>() == 32);
    assert!(std::mem::size_of::<Rectangle>() == 16);
    assert!(std::mem::size_of::<HeadViewAutoCenterSettings>() == 32);
    assert!(std::mem::size_of::<ExtendedViewSimpleSettings>() == 28);
    assert!(std::mem::size_of::<ExtendedViewAdvancedSettings>() == 124);
    assert!(std::mem::size_of::<AimAtGazeFilterSettings>() == 8);
    assert!(std::mem::size_of::<ResponsiveFilterSettings>() == 12);
    assert!(std::mem::size_of::<BilateralFilterSettings>() == 20);
    assert!(std::mem::size_of::<TrackerInfo>() == 96);
};
