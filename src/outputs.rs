//! Telemetry output sinks: OpenTrack UDP (6× f64 LE) with One-Euro filtering,
//! eye-vector 6DoF kinematics, deadzone/blend, recenter, JSON stdout, and Unix socket.

use crate::bridge_proto::{
    BridgeFrame, FLAG_GAZE_VALID, FLAG_HEAD_VALID, FLAG_LEFT_EYE_VALID, FLAG_PRESENT,
    FLAG_RIGHT_EYE_VALID,
};
use crate::streams::{GazeSample, HeadPoseSample, TrackerEvent};
use crate::verified;
use crate::Result;
use std::io::{self, Write};
use std::net::{SocketAddr, UdpSocket};
use std::time::Instant;

/// 6DoF state transmitted to OpenTrack's UDP receiver:
/// `[x, y, z, yaw, pitch, roll]` encoded as 48 little-endian bytes (`6 * f64`).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct OpenTrackPose {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub yaw: f64,
    pub pitch: f64,
    pub roll: f64,
}

impl OpenTrackPose {
    pub fn to_le_bytes(&self) -> [u8; 48] {
        let mut buf = [0u8; 48];
        let vals = [self.x, self.y, self.z, self.yaw, self.pitch, self.roll];
        for (i, v) in vals.iter().enumerate() {
            buf[i * 8..(i + 1) * 8].copy_from_slice(&v.to_le_bytes());
        }
        buf
    }

    fn subtract(self, offset: Self) -> Self {
        Self {
            x: verified::apply_center_offset(self.x, offset.x),
            y: verified::apply_center_offset(self.y, offset.y),
            z: verified::apply_center_offset(self.z, offset.z),
            yaw: verified::apply_center_offset(self.yaw, offset.yaw),
            pitch: verified::apply_center_offset(self.pitch, offset.pitch),
            roll: verified::apply_center_offset(self.roll, offset.roll),
        }
    }
}

/// Adaptive 1-Euro low-pass filter backed by Fang-verified `one_euro_alpha`/`one_euro_step`.
#[derive(Debug, Clone)]
pub struct OneEuroFilter1D {
    min_cutoff: f64,
    beta: f64,
    d_cutoff: f64,
    prev_raw: Option<f64>,
    prev_out: Option<f64>,
    prev_deriv: f64,
}

impl OneEuroFilter1D {
    pub fn new(min_cutoff: f64, beta: f64) -> Self {
        Self {
            min_cutoff: min_cutoff.max(0.01),
            beta: beta.max(0.0),
            d_cutoff: 1.0,
            prev_raw: None,
            prev_out: None,
            prev_deriv: 0.0,
        }
    }

    pub fn filter(&mut self, raw: f64, dt_sec: f64) -> f64 {
        let dt = verified::clamp_f64(dt_sec, 1e-4, 0.5);
        let (Some(prev_r), Some(prev_y)) = (self.prev_raw, self.prev_out) else {
            self.prev_raw = Some(raw);
            self.prev_out = Some(raw);
            self.prev_deriv = 0.0;
            return raw;
        };
        let deriv = (raw - prev_r) / dt;
        let a_d = verified::clamp_f64(verified::one_euro_alpha(self.d_cutoff, dt), 0.0, 1.0);
        let d_hat = verified::one_euro_step(self.prev_deriv, deriv, a_d);
        let cutoff = (self.min_cutoff + self.beta * d_hat.abs()).max(0.01);
        let a = verified::clamp_f64(verified::one_euro_alpha(cutoff, dt), 0.0, 1.0);
        let out = verified::one_euro_step(prev_y, raw, a);
        self.prev_raw = Some(raw);
        self.prev_out = Some(out);
        self.prev_deriv = d_hat;
        out
    }

    pub fn reset(&mut self) {
        self.prev_raw = None;
        self.prev_out = None;
        self.prev_deriv = 0.0;
    }
}

/// Configuration for `OpenTrackUdpSink` (and optional `TB5B` bridge UDP output).
#[derive(Debug, Clone)]
pub struct OpenTrackConfig {
    pub target: SocketAddr,
    pub send_opentrack: bool,
    pub bridge_target: Option<SocketAddr>,
    pub head_weight: f64,
    pub gaze_weight: f64,
    pub gaze_yaw_deg: f64,
    pub gaze_pitch_deg: f64,
    pub deadzone: f64,
    pub min_cutoff: f64,
    pub beta: f64,
    pub auto_center: bool,
    pub invert_yaw: bool,
    pub invert_pitch: bool,
    pub invert_roll: bool,
}

impl OpenTrackConfig {
    pub fn simple(target: SocketAddr, gaze_yaw_deg: f64, gaze_pitch_deg: f64) -> Self {
        Self {
            target,
            send_opentrack: true,
            bridge_target: None,
            head_weight: 0.75,
            gaze_weight: 0.25,
            gaze_yaw_deg,
            gaze_pitch_deg,
            deadzone: 0.06,
            min_cutoff: 1.2,
            beta: 0.02,
            auto_center: false,
            invert_yaw: false,
            invert_pitch: false,
            invert_roll: false,
        }
    }
}

/// Converts tracker events into smoothed 48-byte LE OpenTrack UDP frames
/// and/or 96-byte LE `TB5B` bridge packets consumed by `liblinuxtrack.so.0` and
/// `tobii_gameintegration_x64.dll`.
pub struct OpenTrackUdpSink {
    socket: UdpSocket,
    cfg: OpenTrackConfig,
    filters: [OneEuroFilter1D; 6],
    head_filters: [OneEuroFilter1D; 6],
    last_time: Option<Instant>,
    last_raw: Option<OpenTrackPose>,
    last_present: bool,
    center: OpenTrackPose,
    centered_once: bool,
}

impl OpenTrackUdpSink {
    pub fn new(cfg: OpenTrackConfig) -> Result<Self> {
        let bind_addr = if cfg.target.is_ipv6() { "[::]:0" } else { "0.0.0.0:0" };
        let socket = UdpSocket::bind(bind_addr)?;
        let filters = std::array::from_fn(|_| OneEuroFilter1D::new(cfg.min_cutoff, cfg.beta));
        let head_filters = std::array::from_fn(|_| OneEuroFilter1D::new(cfg.min_cutoff, cfg.beta));
        Ok(Self {
            socket,
            cfg,
            filters,
            head_filters,
            last_time: None,
            last_raw: None,
            last_present: false,
            center: OpenTrackPose::default(),
            centered_once: false,
        })
    }

    /// Capture the most recent valid raw pose as the neutral `(0, 0, 0, 0, 0, 0)` center.
    pub fn recenter(&mut self) {
        if let Some(raw) = self.last_raw {
            self.center = raw;
            self.centered_once = true;
            for f in &mut self.filters {
                f.reset();
            }
            for f in &mut self.head_filters {
                f.reset();
            }
        }
    }

    pub fn handle_event(&mut self, ev: &TrackerEvent) -> Result<()> {
        if let TrackerEvent::Presence { present, .. } = ev {
            self.last_present = *present;
            return Ok(());
        }
        let raw_opt = match ev {
            TrackerEvent::HeadPose(hp) if hp.valid => Some(self.pose_from_head(hp)),
            TrackerEvent::Gaze(g)
                if g.gaze_valid || g.left_eye_valid || g.right_eye_valid =>
            {
                self.pose_from_gaze(g)
            }
            _ => None,
        };
        if let Some(raw) = raw_opt {
            let now = Instant::now();
            let dt = self
                .last_time
                .map(|t| now.saturating_duration_since(t).as_secs_f64())
                .unwrap_or(1.0 / 60.0);
            self.last_time = Some(now);
            let out = self.process_raw_pose(raw, dt);
            if self.cfg.send_opentrack {
                self.socket.send_to(&out.to_le_bytes(), self.cfg.target)?;
            }
            if let Some(bridge_addr) = self.cfg.bridge_target {
                let frame = self.build_bridge_frame(ev, out, dt);
                self.socket.send_to(&frame.to_bytes(), bridge_addr)?;
            }
        }
        Ok(())
    }

    fn build_bridge_frame(&mut self, ev: &TrackerEvent, ext: OpenTrackPose, dt: f64) -> BridgeFrame {
        let mut flags = 0u32;
        if self.last_present {
            flags |= FLAG_PRESENT;
        }
        let (ts, gx, gy, lp, rp, head_raw, head_valid) = match ev {
            TrackerEvent::Gaze(g) => {
                if g.gaze_valid {
                    flags |= FLAG_GAZE_VALID;
                }
                if g.left_eye_valid {
                    flags |= FLAG_LEFT_EYE_VALID;
                }
                if g.right_eye_valid {
                    flags |= FLAG_RIGHT_EYE_VALID;
                }
                let (hx, hy, hz, hyaw, hpitch, hroll) = self.raw_head_only(g);
                let hv = g.left_eye_valid || g.right_eye_valid;
                if hv {
                    flags |= FLAG_HEAD_VALID;
                }
                let (gx, gy) = match g.gaze_point {
                    Some([x, y]) => (x as f32, y as f32),
                    None => (0.5, 0.5),
                };
                (
                    g.timestamp_us as i64,
                    gx,
                    gy,
                    g.left_pupil_mm.unwrap_or(0.0),
                    g.right_pupil_mm.unwrap_or(0.0),
                    OpenTrackPose {
                        x: hx,
                        y: hy,
                        z: hz,
                        yaw: hyaw,
                        pitch: hpitch,
                        roll: hroll,
                    },
                    hv,
                )
            }
            TrackerEvent::HeadPose(hp) => {
                flags |= FLAG_HEAD_VALID;
                (
                    hp.timestamp_us as i64,
                    0.5,
                    0.5,
                    0.0,
                    0.0,
                    self.pose_from_head(hp),
                    true,
                )
            }
            _ => (0, 0.5, 0.5, 0.0, 0.0, OpenTrackPose::default(), false),
        };
        let hc = head_raw.subtract(self.center);
        let hf = if head_valid {
            OpenTrackPose {
                x: self.head_filters[0].filter(hc.x, dt),
                y: self.head_filters[1].filter(hc.y, dt),
                z: self.head_filters[2].filter(hc.z, dt),
                yaw: self.head_filters[3].filter(hc.yaw, dt),
                pitch: self.head_filters[4].filter(hc.pitch, dt),
                roll: self.head_filters[5].filter(hc.roll, dt),
            }
        } else {
            OpenTrackPose::default()
        };
        BridgeFrame {
            flags,
            timestamp_us: ts,
            gaze_x: gx,
            gaze_y: gy,
            head_x_mm: (hf.x * 10.0) as f32,
            head_y_mm: (hf.y * 10.0) as f32,
            head_z_mm: (hf.z * 10.0) as f32,
            head_yaw_deg: verified::apply_axis_sign(hf.yaw, self.cfg.invert_yaw) as f32,
            head_pitch_deg: verified::apply_axis_sign(hf.pitch, self.cfg.invert_pitch) as f32,
            head_roll_deg: verified::apply_axis_sign(hf.roll, self.cfg.invert_roll) as f32,
            ext_yaw_deg: ext.yaw as f32,
            ext_pitch_deg: ext.pitch as f32,
            ext_roll_deg: ext.roll as f32,
            ext_x_mm: (ext.x * 10.0) as f32,
            ext_y_mm: (ext.y * 10.0) as f32,
            ext_z_mm: (ext.z * 10.0) as f32,
            left_pupil_mm: lp,
            right_pupil_mm: rp,
        }
    }

    fn raw_head_only(&self, g: &GazeSample) -> (f64, f64, f64, f64, f64, f64) {
        let (x, y, z) = match (g.left_eye_origin, g.right_eye_origin) {
            (Some(l), Some(r)) => (
                verified::eye_midpoint_cm(l.x, r.x),
                verified::eye_midpoint_cm(l.y, r.y),
                verified::eye_midpoint_cm(l.z, r.z),
            ),
            (Some(e), None) | (None, Some(e)) => (e.x * 0.1, e.y * 0.1, e.z * 0.1),
            (None, None) => (0.0, 0.0, 0.0),
        };
        let (yaw, roll) = if let (Some(l), Some(r)) = (g.left_eye_origin, g.right_eye_origin) {
            let dx = r.x - l.x;
            if dx.abs() > 1e-3 {
                (-(r.z - l.z).atan2(dx).to_degrees(), (r.y - l.y).atan2(dx).to_degrees())
            } else {
                (0.0, 0.0)
            }
        } else {
            (0.0, 0.0)
        };
        (x, y, z, yaw, 0.0, roll)
    }

    fn process_raw_pose(&mut self, raw: OpenTrackPose, dt_sec: f64) -> OpenTrackPose {
        self.last_raw = Some(raw);
        if self.cfg.auto_center && !self.centered_once {
            self.center = raw;
            self.centered_once = true;
        }
        let centered = raw.subtract(self.center);
        let yaw = self.filters[3].filter(centered.yaw, dt_sec);
        let pitch = self.filters[4].filter(centered.pitch, dt_sec);
        let roll = self.filters[5].filter(centered.roll, dt_sec);
        OpenTrackPose {
            x: self.filters[0].filter(centered.x, dt_sec),
            y: self.filters[1].filter(centered.y, dt_sec),
            z: self.filters[2].filter(centered.z, dt_sec),
            yaw: verified::apply_axis_sign(yaw, self.cfg.invert_yaw),
            pitch: verified::apply_axis_sign(pitch, self.cfg.invert_pitch),
            roll: verified::apply_axis_sign(roll, self.cfg.invert_roll),
        }
    }

    fn pose_from_head(&self, hp: &HeadPoseSample) -> OpenTrackPose {
        let pos = hp.position_mm.unwrap_or(crate::ttp::Vec3 {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        });
        let rot = hp.rotation_deg.unwrap_or(crate::ttp::Vec3 {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        });
        OpenTrackPose {
            x: pos.x * 0.1,
            y: pos.y * 0.1,
            z: pos.z * 0.1,
            yaw: rot.y,
            pitch: rot.x,
            roll: rot.z,
        }
    }

    fn pose_from_gaze(&self, g: &GazeSample) -> Option<OpenTrackPose> {
        let dz = verified::clamp_f64(self.cfg.deadzone, 0.0, 0.99);
        let (x, y, z) = match (g.left_eye_origin, g.right_eye_origin) {
            (Some(l), Some(r)) => (
                verified::eye_midpoint_cm(l.x, r.x),
                verified::eye_midpoint_cm(l.y, r.y),
                verified::eye_midpoint_cm(l.z, r.z),
            ),
            (Some(e), None) | (None, Some(e)) => (e.x * 0.1, e.y * 0.1, e.z * 0.1),
            (None, None) => (0.0, 0.0, 0.0),
        };

        let (head_yaw, head_pitch, roll) =
            if let (Some(l), Some(r)) = (g.left_eye_origin, g.right_eye_origin) {
                let dx = r.x - l.x;
                if dx.abs() > 1e-3 {
                    let roll_deg = (r.y - l.y).atan2(dx).to_degrees();
                    let yaw_deg = -(r.z - l.z).atan2(dx).to_degrees();
                    (yaw_deg, 0.0, roll_deg)
                } else {
                    (0.0, 0.0, 0.0)
                }
            } else {
                (0.0, 0.0, 0.0)
            };

        let (gaze_yaw, gaze_pitch) = if let Some([gx, gy]) = g.gaze_point {
            let nx = verified::clamp_f64((gx - 0.5) * 2.0, -1.0, 1.0);
            let ny = verified::clamp_f64((0.5 - gy) * 2.0, -1.0, 1.0);
            (
                verified::deadzone_scale(nx, dz, self.cfg.gaze_yaw_deg * 0.5),
                verified::deadzone_scale(ny, dz, self.cfg.gaze_pitch_deg * 0.5),
            )
        } else {
            (0.0, 0.0)
        };

        let hw = self.cfg.head_weight.max(0.0);
        let gw = if g.gaze_point.is_some() {
            self.cfg.gaze_weight.max(0.0)
        } else {
            0.0
        };
        let (yaw, pitch) = if (hw + gw) > 0.0 {
            (
                verified::blend_axes(head_yaw, gaze_yaw, hw, gw),
                verified::blend_axes(head_pitch, gaze_pitch, hw, gw),
            )
        } else {
            (head_yaw, head_pitch)
        };

        Some(OpenTrackPose {
            x,
            y,
            z,
            yaw,
            pitch,
            roll,
        })
    }
}

/// NDJSON line output to stdout.
pub struct JsonStdoutSink {
    out: io::BufWriter<io::Stdout>,
}

impl JsonStdoutSink {
    pub fn new() -> Self {
        Self {
            out: io::BufWriter::new(io::stdout()),
        }
    }

    pub fn handle_event(&mut self, ev: &TrackerEvent) -> Result<()> {
        serde_json::to_writer(&mut self.out, ev)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        self.out.write_all(b"\n")?;
        self.out.flush()?;
        Ok(())
    }
}

impl Default for JsonStdoutSink {
    fn default() -> Self {
        Self::new()
    }
}

/// Non-blocking UNIX domain socket server broadcasting NDJSON `TrackerEvent` lines.
#[cfg(unix)]
pub struct UnixSocketSink {
    listener: std::os::unix::net::UnixListener,
    clients: Vec<std::os::unix::net::UnixStream>,
    path: std::path::PathBuf,
}

#[cfg(unix)]
impl UnixSocketSink {
    pub fn bind(path: &std::path::Path) -> Result<Self> {
        if path.exists() {
            let _ = std::fs::remove_file(path);
        }
        let listener = std::os::unix::net::UnixListener::bind(path)?;
        listener.set_nonblocking(true)?;
        Ok(Self {
            listener,
            clients: Vec::new(),
            path: path.to_path_buf(),
        })
    }

    pub fn handle_event(&mut self, ev: &TrackerEvent) -> Result<()> {
        while let Ok((stream, _)) = self.listener.accept() {
            let _ = stream.set_nonblocking(true);
            self.clients.push(stream);
        }
        if self.clients.is_empty() {
            return Ok(());
        }
        let mut line = serde_json::to_vec(ev)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        line.push(b'\n');

        self.clients.retain_mut(|client| match client.write_all(&line) {
            Ok(()) => true,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => true,
            Err(_) => false,
        });
        Ok(())
    }
}

#[cfg(unix)]
impl Drop for UnixSocketSink {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ttp::Vec3;

    #[test]
    fn opentrack_packet_is_48_le_bytes() {
        let pose = OpenTrackPose {
            x: 1.5,
            y: -2.0,
            z: 60.0,
            yaw: 15.25,
            pitch: -4.5,
            roll: 0.75,
        };
        let bytes = pose.to_le_bytes();
        assert_eq!(bytes.len(), 48);
        assert_eq!(f64::from_le_bytes(bytes[0..8].try_into().unwrap()), 1.5);
        assert_eq!(f64::from_le_bytes(bytes[24..32].try_into().unwrap()), 15.25);
        assert_eq!(f64::from_le_bytes(bytes[40..48].try_into().unwrap()), 0.75);
    }

    #[test]
    fn one_euro_filter_converges_smoothly() {
        let mut f = OneEuroFilter1D::new(1.5, 0.05);
        let y0 = f.filter(0.0, 0.016);
        assert_eq!(y0, 0.0);
        let mut y = 0.0;
        for _ in 0..40 {
            y = f.filter(10.0, 0.016);
        }
        assert!((y - 10.0).abs() < 0.5, "expected convergence near 10.0, got {y}");
    }

    #[test]
    fn eye_vector_kinematics_blend_and_recenter() {
        let cfg = OpenTrackConfig::simple("127.0.0.1:4242".parse().unwrap(), 40.0, 20.0);
        let mut sink = OpenTrackUdpSink::new(cfg).unwrap();
        let sample = GazeSample {
            timestamp_us: 1,
            frame_counter: Some(1),
            gaze_valid: true,
            gaze_point: Some([0.52, 0.5]), // within deadzone (0.06 normalized)
            left_eye_valid: true,
            right_eye_valid: true,
            left_eye_origin: Some(Vec3 { x: -30.0, y: 0.0, z: 600.0 }),
            right_eye_origin: Some(Vec3 { x: 30.0, y: 6.0, z: 594.0 }),
            left_gaze_point: None,
            right_gaze_point: None,
            left_pupil_mm: Some(4.5),
            right_pupil_mm: Some(4.6),
            left_eye_trackbox: None,
            right_eye_trackbox: None,
            extra_columns: Default::default(),
        };
        let pose = sink.pose_from_gaze(&sample).unwrap();
        assert!((pose.z - 59.7).abs() < 1e-6);
        assert!(pose.roll > 5.0 && pose.roll < 6.5);
        assert!(pose.yaw > 0.0); // deadzone keeps gaze yaw at 0, blended with head yaw

        let first = sink.process_raw_pose(pose, 0.016);
        sink.recenter();
        let after = sink.process_raw_pose(first, 0.016);
        assert!(after.x.abs() < 1e-9 && after.roll.abs() < 1e-9);
    }
}
