//! Drop-in `liblinuxtrack.so.0` implementation backed by `tobii5d`'s 96-byte `TB5B` UDP bridge.
//!
//! Native Linux Euro Truck Simulator 2 (`bin/linux_x64/eurotrucks2`) loads
//! `liblinuxtrack.so.0` via `dlopen` when `uset g_trackir "1"` is enabled in `config.cfg`.

use std::ffi::{c_char, c_float, c_int, c_uint, c_void};
use std::net::UdpSocket;
use std::sync::Mutex;
use std::time::Instant;

#[cfg(test)]
const BRIDGE_MAGIC: &[u8; 4] = b"TB5B";
#[cfg(test)]
const BRIDGE_FRAME_LEN: usize = 96;
const DEFAULT_BRIDGE_ADDR: &str = "127.0.0.1:4243";

// Standard linuxtrack state codes (`linuxtrack.h`).
const LTR_STOPPED: c_int = 0;
const LTR_RUNNING: c_int = 2;
const LTR_PAUSED: c_int = 3;
const LTR_OK: c_int = 0;
const LTR_ERR_NO_INIT: c_int = -1;

/// C-ABI `linuxtrack_pose_t` layout matching upstream `linuxtrack.h`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct LinuxtrackPose {
    pub pitch: c_float,
    pub yaw: c_float,
    pub roll: c_float,
    pub tx: c_float,
    pub ty: c_float,
    pub tz: c_float,
    pub counter: c_uint,
    pub resolution_x: c_uint,
    pub resolution_y: c_uint,
    pub raw_pitch: c_float,
    pub raw_yaw: c_float,
    pub raw_roll: c_float,
    pub raw_tx: c_float,
    pub raw_ty: c_float,
    pub raw_tz: c_float,
    pub status: c_int,
}

#[derive(Debug, Clone, Copy, Default)]
struct PoseValues {
    yaw: f32,
    pitch: f32,
    roll: f32,
    tx: f32,
    ty: f32,
    tz: f32,
}

struct BridgeState {
    socket: Option<UdpSocket>,
    tracking_state: c_int,
    raw: PoseValues,
    center: PoseValues,
    counter: u32,
    last_packet: Option<Instant>,
}

impl Default for BridgeState {
    fn default() -> Self {
        Self {
            socket: None,
            tracking_state: LTR_STOPPED,
            raw: PoseValues::default(),
            center: PoseValues::default(),
            counter: 0,
            last_packet: None,
        }
    }
}

static STATE: Mutex<BridgeState> = Mutex::new(BridgeState {
    socket: None,
    tracking_state: LTR_STOPPED,
    raw: PoseValues {
        yaw: 0.0,
        pitch: 0.0,
        roll: 0.0,
        tx: 0.0,
        ty: 0.0,
        tz: 0.0,
    },
    center: PoseValues {
        yaw: 0.0,
        pitch: 0.0,
        roll: 0.0,
        tx: 0.0,
        ty: 0.0,
        tz: 0.0,
    },
    counter: 0,
    last_packet: None,
});

fn parse_tb5b_ext_pose(buf: &[u8]) -> Option<PoseValues> {
    if !tobii5_verified::tb5b_header_valid(buf) {
        return None;
    }
    let f = |i: usize| -> f32 {
        let off = tobii5_verified::tb5b_field_offset(i);
        f32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
    };
    Some(PoseValues {
        yaw: f(8),
        pitch: f(9),
        roll: f(10),
        tx: f(11),
        ty: f(12),
        tz: f(13),
    })
}

impl BridgeState {
    fn drain_socket(&mut self) -> bool {
        let Some(sock) = &self.socket else {
            return false;
        };
        let mut buf = [0u8; 256];
        let mut updated = false;
        while let Ok((len, _)) = sock.recv_from(&mut buf) {
            if let Some(pose) = parse_tb5b_ext_pose(&buf[..len]) {
                self.raw = pose;
                self.counter = self.counter.wrapping_add(1);
                self.last_packet = Some(Instant::now());
                updated = true;
            }
        }
        updated
    }

    fn centered(&self) -> PoseValues {
        let off = |raw: f32, ctr: f32| -> f32 {
            tobii5_verified::apply_center_offset(f64::from(raw), f64::from(ctr)) as f32
        };
        PoseValues {
            yaw: off(self.raw.yaw, self.center.yaw),
            pitch: off(self.raw.pitch, self.center.pitch),
            roll: off(self.raw.roll, self.center.roll),
            tx: off(self.raw.tx, self.center.tx),
            ty: off(self.raw.ty, self.center.ty),
            tz: off(self.raw.tz, self.center.tz),
        }
    }
}

#[no_mangle]
pub extern "C" fn linuxtrack_init(_cust_section: *const c_char) -> c_int {
    let addr = std::env::var("TOBII5_BRIDGE_ADDR").unwrap_or_else(|_| DEFAULT_BRIDGE_ADDR.into());
    let sock = match UdpSocket::bind(&addr) {
        Ok(s) => s,
        Err(_) => return LTR_ERR_NO_INIT,
    };
    if sock.set_nonblocking(true).is_err() {
        return LTR_ERR_NO_INIT;
    }
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    guard.socket = Some(sock);
    guard.tracking_state = LTR_RUNNING;
    guard.counter = 0;
    guard.center = PoseValues::default();
    guard.raw = PoseValues::default();
    guard.last_packet = None;
    LTR_OK
}

#[no_mangle]
pub extern "C" fn linuxtrack_shutdown() -> c_int {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    guard.socket = None;
    guard.tracking_state = LTR_STOPPED;
    LTR_OK
}

#[no_mangle]
pub extern "C" fn linuxtrack_suspend() -> c_int {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if guard.socket.is_none() {
        return LTR_ERR_NO_INIT;
    }
    guard.tracking_state = LTR_PAUSED;
    LTR_OK
}

#[no_mangle]
pub extern "C" fn linuxtrack_wakeup() -> c_int {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if guard.socket.is_none() {
        return LTR_ERR_NO_INIT;
    }
    guard.tracking_state = LTR_RUNNING;
    LTR_OK
}

#[no_mangle]
pub extern "C" fn linuxtrack_recenter() -> c_int {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if guard.socket.is_none() {
        return LTR_ERR_NO_INIT;
    }
    guard.drain_socket();
    guard.center = guard.raw;
    LTR_OK
}

#[no_mangle]
pub extern "C" fn linuxtrack_get_tracking_state() -> c_int {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    guard.drain_socket();
    guard.tracking_state
}

#[no_mangle]
/// # Safety
/// Caller must pass valid writable pointers (or null for ignored outputs).
pub unsafe extern "C" fn linuxtrack_get_pose(
    heading: *mut c_float,
    pitch: *mut c_float,
    roll: *mut c_float,
    tx: *mut c_float,
    ty: *mut c_float,
    tz: *mut c_float,
    counter: *mut c_uint,
) -> c_int {
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if guard.socket.is_none() || guard.tracking_state != LTR_RUNNING {
        return 0;
    }
    let updated = guard.drain_socket();
    let p = guard.centered();
    if !heading.is_null() {
        *heading = p.yaw;
    }
    if !pitch.is_null() {
        *pitch = p.pitch;
    }
    if !roll.is_null() {
        *roll = p.roll;
    }
    if !tx.is_null() {
        *tx = p.tx;
    }
    if !ty.is_null() {
        *ty = p.ty;
    }
    if !tz.is_null() {
        *tz = p.tz;
    }
    if !counter.is_null() {
        *counter = guard.counter;
    }
    if updated { 1 } else { 0 }
}

#[no_mangle]
/// # Safety
/// Caller must pass valid writable pointers (or null for ignored outputs).
pub unsafe extern "C" fn linuxtrack_get_abs_pose(
    heading: *mut c_float,
    pitch: *mut c_float,
    roll: *mut c_float,
    tx: *mut c_float,
    ty: *mut c_float,
    tz: *mut c_float,
    counter: *mut c_uint,
) -> c_int {
    linuxtrack_get_pose(heading, pitch, roll, tx, ty, tz, counter)
}

#[no_mangle]
/// # Safety
/// `pose` must be valid for writes when non-null.
pub unsafe extern "C" fn linuxtrack_get_pose_full(
    pose: *mut LinuxtrackPose,
    _blobs: *mut c_float,
    _num_blobs: c_int,
    blobs_read: *mut c_int,
) -> c_int {
    if !blobs_read.is_null() {
        *blobs_read = 0;
    }
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if guard.socket.is_none() || guard.tracking_state != LTR_RUNNING {
        return 0;
    }
    let updated = guard.drain_socket();
    if !pose.is_null() {
        let p = guard.centered();
        *pose = LinuxtrackPose {
            pitch: p.pitch,
            yaw: p.yaw,
            roll: p.roll,
            tx: p.tx,
            ty: p.ty,
            tz: p.tz,
            counter: guard.counter,
            resolution_x: 1920,
            resolution_y: 1080,
            raw_pitch: guard.raw.pitch,
            raw_yaw: guard.raw.yaw,
            raw_roll: guard.raw.roll,
            raw_tx: guard.raw.tx,
            raw_ty: guard.raw.ty,
            raw_tz: guard.raw.tz,
            status: guard.tracking_state,
        };
    }
    if updated { 1 } else { 0 }
}

#[no_mangle]
pub extern "C" fn linuxtrack_request_frames() -> c_int {
    LTR_OK
}

#[no_mangle]
pub extern "C" fn linuxtrack_get_frame(
    _req_width: *mut c_int,
    _req_height: *mut c_int,
    _buf_size: c_int,
    _buf: *mut c_void,
) -> c_int {
    0
}

#[no_mangle]
pub extern "C" fn linuxtrack_notification_on() -> c_int {
    LTR_OK
}

#[no_mangle]
pub extern "C" fn linuxtrack_get_notify_pipe() -> c_int {
    -1
}

#[no_mangle]
pub extern "C" fn linuxtrack_wait(_timeout_ms: c_int) -> c_int {
    0
}

#[no_mangle]
pub extern "C" fn linuxtrack_explain(status: c_int) -> *const c_char {
    match status {
        LTR_OK => c"OK (tobii5d bridge)".as_ptr(),
        LTR_ERR_NO_INIT => c"Not initialized or UDP bridge bind failed".as_ptr(),
        LTR_RUNNING => c"Running".as_ptr(),
        LTR_PAUSED => c"Paused".as_ptr(),
        _ => c"Unknown status".as_ptr(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ptr;

    #[test]
    fn linuxtrack_udp_pose_and_recenter() {
        std::env::set_var("TOBII5_BRIDGE_ADDR", "127.0.0.1:24243");
        assert_eq!(linuxtrack_init(ptr::null()), LTR_OK);
        assert_eq!(linuxtrack_get_tracking_state(), LTR_RUNNING);

        let sender = UdpSocket::bind("127.0.0.1:0").unwrap();
        let mut pkt = [0u8; BRIDGE_FRAME_LEN];
        pkt[0..4].copy_from_slice(BRIDGE_MAGIC);
        // ext_yaw(8)=12.5, ext_pitch(9)=-4.0, ext_roll(10)=2.25, ext_x(11)=10, ext_y(12)=20, ext_z(13)=600
        for (idx, val) in [12.5f32, -4.0, 2.25, 10.0, 20.0, 600.0].iter().enumerate() {
            let off = 16 + (8 + idx) * 4;
            pkt[off..off + 4].copy_from_slice(&val.to_le_bytes());
        }
        sender.send_to(&pkt, "127.0.0.1:24243").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));

        let (mut h, mut p, mut r, mut x, mut y, mut z, mut cnt) = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0);
        let ret = unsafe { linuxtrack_get_pose(&mut h, &mut p, &mut r, &mut x, &mut y, &mut z, &mut cnt) };
        assert_eq!(ret, 1);
        assert!((h - 12.5).abs() < 1e-4);
        assert!((z - 600.0).abs() < 1e-4);
        assert_eq!(cnt, 1);

        assert_eq!(linuxtrack_recenter(), LTR_OK);
        let _ = unsafe { linuxtrack_get_pose(&mut h, &mut p, &mut r, &mut x, &mut y, &mut z, &mut cnt) };
        assert!(h.abs() < 1e-4 && z.abs() < 1e-4);
        assert_eq!(linuxtrack_shutdown(), LTR_OK);
    }
}
