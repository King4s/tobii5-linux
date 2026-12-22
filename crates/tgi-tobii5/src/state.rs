//! Shared runtime state & localhost `TB5B` UDP receiver for `tobii_gameintegration_x64.dll`.

use crate::abi::{
    AimAtGazeFilterSettings, ExtendedViewAdvancedSettings, ExtendedViewSimpleSettings, GazePoint,
    HeadPose, Position, ResponsiveFilterSettings, Rotation, TrackerInfo, Transformation,
};
use std::net::UdpSocket;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const BRIDGE_MAGIC: &[u8; 4] = b"TB5B";
const BRIDGE_FRAME_LEN: usize = 96;
const DEFAULT_BRIDGE_ADDR: &str = "127.0.0.1:4243";
const CONNECTED_TIMEOUT: Duration = Duration::from_secs(2);

const FLAG_GAZE_VALID: u32 = 1 << 0;
const FLAG_HEAD_VALID: u32 = 1 << 1;
const FLAG_PRESENT: u32 = 1 << 2;

pub struct TgiState {
    pub initialized: bool,
    pub tracking: bool,
    socket: Option<UdpSocket>,
    last_packet: Option<Instant>,
    pub present: bool,
    pub gaze: GazePoint,
    pub gaze_valid: bool,
    pub head_pose: HeadPose,
    pub head_valid: bool,
    pub ext_raw: Transformation,
    pub ext_center: Transformation,
    pub ext_paused: bool,
    pub ext_pause_after_recenter: bool,
    pub simple_settings: ExtendedViewSimpleSettings,
    pub adv_settings: ExtendedViewAdvancedSettings,
    pub aim_filter: AimAtGazeFilterSettings,
    pub resp_filter: ResponsiveFilterSettings,
    pub tracker_info: TrackerInfo,
    pub auto_unsubscribe: bool,
    pub use_game_sliders: bool,
    pub use_adv_settings: bool,
    smooth_yaw: f64,
    smooth_pitch: f64,
    smooth_roll: f64,
    pub has_smooth: bool,
}

pub static STATE: Mutex<TgiState> = Mutex::new(TgiState {
    initialized: false,
    tracking: false,
    socket: None,
    last_packet: None,
    present: false,
    gaze: GazePoint {
        timestamp_us: 0,
        x: 0.0,
        y: 0.0,
    },
    gaze_valid: false,
    head_pose: HeadPose {
        rotation: Rotation {
            yaw_degrees: 0.0,
            pitch_degrees: 0.0,
            roll_degrees: 0.0,
        },
        position: Position {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        },
        timestamp_us: 0,
    },
    head_valid: false,
    ext_raw: Transformation {
        rotation: Rotation {
            yaw_degrees: 0.0,
            pitch_degrees: 0.0,
            roll_degrees: 0.0,
        },
        position: Position {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        },
    },
    ext_center: Transformation {
        rotation: Rotation {
            yaw_degrees: 0.0,
            pitch_degrees: 0.0,
            roll_degrees: 0.0,
        },
        position: Position {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        },
    },
    ext_paused: false,
    ext_pause_after_recenter: false,
    simple_settings: ExtendedViewSimpleSettings {
        gaze_head_ratio: 0.85,
        max_yaw_angle_degrees: 90.0,
        max_pitch_up_angle_degrees: 70.0,
        max_pitch_down_angle_degrees: 40.0,
        center_dead_zone_size: 0.5,
        gaze_sensitivity: 1.0,
        head_sensitivity: 1.0,
    },
    adv_settings: ExtendedViewAdvancedSettings {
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
        auto_center: crate::abi::HeadViewAutoCenterSettings {
            is_enabled: true,
            _pad: [0; 3],
            normalize_faster_gaze_dead_zone_size: 0.35,
            extended_view_max_angle_deg: 10.0,
            max_angle_deg: 5.0,
            max_distance_cm: 15.0,
            faster_normalization_factor: 1.0,
            position_factor: 0.1,
            rotation_factor: 0.01,
        },
        extra: [1.0; 3],
    },
    aim_filter: AimAtGazeFilterSettings {
        enabled: false,
        _pad: [0; 3],
        responsiveness: 0.1,
    },
    resp_filter: ResponsiveFilterSettings {
        enabled: false,
        _pad: [0; 3],
        responsiveness: 0.5,
        cutoff: 0.1,
    },
    tracker_info: TrackerInfo {
        friendly_name: std::ptr::null(),
        url: std::ptr::null(),
        serial_number: std::ptr::null(),
        model_name: std::ptr::null(),
        generation: std::ptr::null(),
        firmware_version: std::ptr::null(),
        display_width_mm: 590.0,
        display_height_mm: 330.0,
        is_attached: false,
        _pad: [0; 7],
        reserved: [0; 4],
    },
    auto_unsubscribe: false,
    use_game_sliders: false,
    use_adv_settings: false,
    smooth_yaw: 0.0,
    smooth_pitch: 0.0,
    smooth_roll: 0.0,
    has_smooth: false,
});

impl TgiState {
    pub fn init(&mut self) -> bool {
        self.tracker_info = TrackerInfo::default();
        if self.socket.is_none() {
            let addr =
                std::env::var("TOBII5_BRIDGE_ADDR").unwrap_or_else(|_| DEFAULT_BRIDGE_ADDR.into());
            if let Ok(sock) = UdpSocket::bind(&addr) {
                let _ = sock.set_nonblocking(true);
                self.socket = Some(sock);
            }
        }
        self.initialized = true;
        self.tracking = true;
        true
    }

    pub fn shutdown(&mut self) {
        self.socket = None;
        self.initialized = false;
        self.tracking = false;
        self.present = false;
        self.gaze_valid = false;
        self.head_valid = false;
        self.last_packet = None;
    }

    pub fn is_connected(&self) -> bool {
        self.last_packet
            .map(|t| t.elapsed() <= CONNECTED_TIMEOUT)
            .unwrap_or(false)
    }

    pub fn poll_bridge(&mut self) {
        let Some(sock) = self.socket.take() else {
            return;
        };
        let mut buf = [0u8; 256];
        while let Ok((len, _)) = sock.recv_from(&mut buf) {
            if len < BRIDGE_FRAME_LEN || &buf[0..4] != BRIDGE_MAGIC {
                continue;
            }
            let flags = u32::from_le_bytes([buf[4], buf[5], buf[6], buf[7]]);
            let ts = i64::from_le_bytes(buf[8..16].try_into().unwrap());
            let f = |i: usize| -> f32 {
                let off = tobii5_verified::tb5b_field_offset(i);
                f32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
            };

            self.last_packet = Some(Instant::now());
            self.present = (flags & FLAG_PRESENT) != 0;
            self.gaze_valid = (flags & FLAG_GAZE_VALID) != 0;
            self.head_valid = (flags & FLAG_HEAD_VALID) != 0;

            // Tobii Game Integration uses [-1..+1] normalized gaze with center (0, 0), +Y up.
            self.gaze = GazePoint {
                timestamp_us: ts,
                x: tobii5_verified::tgi_gaze_norm_x(f64::from(f(0))) as f32,
                y: tobii5_verified::tgi_gaze_norm_y(f64::from(f(1))) as f32,
            };
            self.head_pose = HeadPose {
                rotation: Rotation {
                    yaw_degrees: f(5),
                    pitch_degrees: f(6),
                    roll_degrees: f(7),
                },
                position: Position {
                    x: f(2),
                    y: f(3),
                    z: f(4),
                },
                timestamp_us: ts,
            };
            self.ext_raw = Transformation {
                rotation: Rotation {
                    yaw_degrees: f(8),
                    pitch_degrees: f(9),
                    roll_degrees: f(10),
                },
                position: Position {
                    x: f(11),
                    y: f(12),
                    z: f(13),
                },
            };
            self.update_smoothed_ext();
        }
        self.socket = Some(sock);
    }

    fn compute_target_ext_rotation(&self) -> (f64, f64, f64) {
        let s = &self.simple_settings;
        let a = &self.adv_settings;
        let max_yaw = f64::from(s.max_yaw_angle_degrees.abs().max(1.0));
        let min_pitch = -f64::from(s.max_pitch_down_angle_degrees.abs());
        let max_pitch = f64::from(s.max_pitch_up_angle_degrees.abs());
        let dz = tobii5_verified::clamp_f64(f64::from(s.center_dead_zone_size), 0.0, 0.99);
        let gx = tobii5_verified::deadzone_scale(f64::from(self.gaze.x), dz, 1.0);
        let gy = tobii5_verified::deadzone_scale(f64::from(self.gaze.y), dz, 1.0);

        let (h_yaw_s, h_pitch_s, h_roll_s, g_sens, ratio) = if self.use_adv_settings {
            (
                f64::from(a.head_sensitivity_yaw),
                f64::from(a.head_sensitivity_pitch),
                f64::from(a.head_sensitivity_roll),
                f64::from(a.gaze_view_sensitivity),
                f64::from(a.gaze_head_ratio),
            )
        } else {
            (
                f64::from(s.head_sensitivity),
                f64::from(s.head_sensitivity),
                f64::from(s.head_sensitivity),
                f64::from(s.gaze_sensitivity),
                f64::from(s.gaze_head_ratio),
            )
        };

        let hyaw = tobii5_verified::apply_center_offset(
            f64::from(self.head_pose.rotation.yaw_degrees),
            f64::from(self.ext_center.rotation.yaw_degrees),
        );
        let hpitch = tobii5_verified::apply_center_offset(
            f64::from(self.head_pose.rotation.pitch_degrees),
            f64::from(self.ext_center.rotation.pitch_degrees),
        );
        let hroll = tobii5_verified::apply_center_offset(
            f64::from(self.head_pose.rotation.roll_degrees),
            f64::from(self.ext_center.rotation.roll_degrees),
        );

        let yaw = tobii5_verified::tgi_extended_axis(
            hyaw, gx, h_yaw_s, g_sens, ratio, max_yaw * 0.5, -max_yaw, max_yaw,
        );
        let pitch = tobii5_verified::tgi_extended_axis(
            hpitch,
            gy,
            h_pitch_s,
            g_sens,
            ratio,
            max_pitch.max(-min_pitch) * 0.5,
            min_pitch,
            max_pitch,
        );
        let roll = hroll * h_roll_s;
        (yaw, pitch, roll)
    }

    fn update_smoothed_ext(&mut self) {
        let (ty, tp, tr) = self.compute_target_ext_rotation();
        if !self.has_smooth {
            self.smooth_yaw = ty;
            self.smooth_pitch = tp;
            self.smooth_roll = tr;
            self.has_smooth = true;
            return;
        }
        let factor = if self.use_adv_settings {
            tobii5_verified::clamp_f64(f64::from(self.adv_settings.head_smoothing_factor), 0.0, 1.0)
        } else {
            0.0
        };
        self.smooth_yaw = tobii5_verified::tgi_smooth_step(self.smooth_yaw, ty, factor);
        self.smooth_pitch = tobii5_verified::tgi_smooth_step(self.smooth_pitch, tp, factor);
        self.smooth_roll = tobii5_verified::tgi_smooth_step(self.smooth_roll, tr, factor);
    }

    pub fn extended_view_transformation(&self) -> Transformation {
        if self.ext_paused || self.ext_pause_after_recenter {
            return Transformation::default();
        }
        let s = &self.simple_settings;
        let max_yaw = f64::from(s.max_yaw_angle_degrees.abs().max(1.0));
        let min_pitch = -f64::from(s.max_pitch_down_angle_degrees.abs());
        let max_pitch = f64::from(s.max_pitch_up_angle_degrees.abs());
        let sens = f64::from(s.head_sensitivity);
        let off = |raw: f32, ctr: f32| -> f64 {
            tobii5_verified::apply_center_offset(f64::from(raw), f64::from(ctr))
        };
        let (yaw, pitch, roll) = if self.use_game_sliders {
            if self.has_smooth {
                (self.smooth_yaw, self.smooth_pitch, self.smooth_roll)
            } else {
                self.compute_target_ext_rotation()
            }
        } else {
            let y = tobii5_verified::clamp_f64(
                off(self.ext_raw.rotation.yaw_degrees, self.ext_center.rotation.yaw_degrees) * sens,
                -max_yaw,
                max_yaw,
            );
            let p = tobii5_verified::clamp_f64(
                off(self.ext_raw.rotation.pitch_degrees, self.ext_center.rotation.pitch_degrees) * sens,
                min_pitch,
                max_pitch,
            );
            let r = off(self.ext_raw.rotation.roll_degrees, self.ext_center.rotation.roll_degrees) * sens;
            (y, p, r)
        };
        Transformation {
            rotation: Rotation {
                yaw_degrees: yaw as f32,
                pitch_degrees: pitch as f32,
                roll_degrees: roll as f32,
            },
            position: Position {
                x: off(self.ext_raw.position.x, self.ext_center.position.x) as f32,
                y: off(self.ext_raw.position.y, self.ext_center.position.y) as f32,
                z: off(self.ext_raw.position.z, self.ext_center.position.z) as f32,
            },
        }
    }

    pub fn reset_default_head_pose(&mut self) {
        self.ext_center = if self.use_game_sliders {
            Transformation {
                rotation: self.head_pose.rotation,
                position: self.ext_raw.position,
            }
        } else {
            self.ext_raw
        };
        self.has_smooth = false;
        self.ext_pause_after_recenter = false;
    }
}
