//! Drop-in `tobii_gameintegration_x64.dll` backed by `tobii5d`'s 96-byte `TB5B` UDP bridge.
//!
//! Exports `GetApi`, `GetApiInternal`, and all flat C wrappers matching ETS2's shipped
//! `tobii_gameintegration_x64.dll`, returning MSVC x64 ABI-compatible C++ vtable objects.

#![allow(clippy::not_unsafe_ptr_arg_deref)]

pub mod abi;
pub mod state;
pub mod vtables;

use crate::abi::{
    AimAtGazeFilterSettings, ExtendedViewAdvancedSettings, ExtendedViewSimpleSettings, GazePoint,
    HeadPose, Rectangle, ResponsiveFilterSettings, TrackerInfo, Transformation,
};
use crate::state::STATE;
use crate::vtables::API_OBJ;
use std::ffi::{c_char, c_void};

#[no_mangle]
pub extern "C" fn GetApi(
    _app_name: *const c_char,
    major: i32,
    minor: i32,
    _patch: i32,
    _build: i32,
    _license: *const c_char,
) -> *mut c_void {
    if major != 7 || minor > 9 {
        return std::ptr::null_mut();
    }
    let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if !st.init() {
        return std::ptr::null_mut();
    }
    (&raw mut API_OBJ).cast()
}

#[no_mangle]
pub extern "C" fn GetApiInternal(
    app_name: *const c_char,
    major: i32,
    minor: i32,
    _internal_cb: *mut c_void,
    patch: i32,
    build: i32,
    license: *const c_char,
) -> *mut c_void {
    GetApi(app_name, major, minor, patch, build, license)
}

#[no_mangle]
pub extern "C" fn IsApiInitialized() -> bool {
    STATE.lock().unwrap_or_else(|e| e.into_inner()).initialized
}

#[no_mangle]
pub extern "C" fn Update() {
    STATE.lock().unwrap_or_else(|e| e.into_inner()).poll_bridge();
}

#[no_mangle]
pub extern "C" fn Shutdown() {
    STATE.lock().unwrap_or_else(|e| e.into_inner()).shutdown();
}

#[no_mangle]
pub extern "C" fn SetApplicationName(_name: *const c_char) {}

#[no_mangle]
pub extern "C" fn IsConnected() -> bool {
    STATE.lock().unwrap_or_else(|e| e.into_inner()).is_connected()
}

#[no_mangle]
pub extern "C" fn IsDeviceEnabled() -> bool {
    let st = STATE.lock().unwrap_or_else(|e| e.into_inner());
    st.initialized && st.is_connected()
}

#[no_mangle]
pub extern "C" fn IsPresent() -> bool {
    STATE.lock().unwrap_or_else(|e| e.into_inner()).present
}

#[no_mangle]
pub extern "C" fn TrackWindow(_hwnd: *mut c_void) -> bool {
    STATE.lock().unwrap_or_else(|e| e.into_inner()).tracking = true;
    true
}

#[no_mangle]
pub extern "C" fn TrackRectangle(_rect: *const Rectangle) -> bool {
    STATE.lock().unwrap_or_else(|e| e.into_inner()).tracking = true;
    true
}

#[no_mangle]
pub extern "C" fn TrackTracker(_url: *const c_char) -> bool {
    STATE.lock().unwrap_or_else(|e| e.into_inner()).tracking = true;
    true
}

#[no_mangle]
pub extern "C" fn TrackHMD() -> bool {
    STATE.lock().unwrap_or_else(|e| e.into_inner()).tracking = true;
    true
}

#[no_mangle]
pub extern "C" fn StopTracking() {
    STATE.lock().unwrap_or_else(|e| e.into_inner()).tracking = false;
}

#[no_mangle]
pub extern "C" fn UpdateTrackerInfos() {
    STATE.lock().unwrap_or_else(|e| e.into_inner()).poll_bridge();
}

#[no_mangle]
pub extern "C" fn GetTrackerInfos(count: *mut i32) -> *const TrackerInfo {
    let st = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if !count.is_null() {
        unsafe { *count = if st.is_connected() { 1 } else { 0 } };
    }
    &raw const st.tracker_info
}

#[no_mangle]
pub extern "C" fn GetTrackerInfo(out: *mut TrackerInfo) -> bool {
    if out.is_null() {
        return false;
    }
    let st = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let mut info = st.tracker_info;
    info.is_attached = st.is_connected();
    unsafe { *out = info };
    true
}

#[no_mangle]
pub extern "C" fn GetTrackerInfoByUrl(_url: *const c_char, out: *mut TrackerInfo) -> bool {
    GetTrackerInfo(out)
}

#[no_mangle]
pub extern "C" fn GetHeadPoses(out_ptr: *mut *const HeadPose) -> i32 {
    let st = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if !st.head_valid {
        return 0;
    }
    if !out_ptr.is_null() {
        unsafe { *out_ptr = &raw const st.head_pose };
    }
    1
}

#[no_mangle]
pub extern "C" fn GetLatestHeadPose(out: *mut HeadPose) -> bool {
    if out.is_null() {
        return false;
    }
    let st = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if !st.head_valid {
        return false;
    }
    unsafe { *out = st.head_pose };
    true
}

#[no_mangle]
pub extern "C" fn GetGazePoints(out_ptr: *mut *const GazePoint) -> i32 {
    let st = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if !st.gaze_valid {
        return 0;
    }
    if !out_ptr.is_null() {
        unsafe { *out_ptr = &raw const st.gaze };
    }
    1
}

#[no_mangle]
pub extern "C" fn GetLatestGazePoint(out: *mut GazePoint) -> bool {
    if out.is_null() {
        return false;
    }
    let st = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if !st.gaze_valid {
        return false;
    }
    unsafe { *out = st.gaze };
    true
}

#[no_mangle]
pub extern "C" fn GetHMDGaze(_out: *mut *const c_void) -> i32 {
    0
}

#[no_mangle]
pub extern "C" fn GetLatestHMDGaze(_out: *mut c_void) -> bool {
    false
}

#[no_mangle]
pub extern "C" fn ConvertGazePoint(
    input: *const GazePoint,
    _from: i32,
    _to: i32,
    out: *mut GazePoint,
) -> bool {
    if input.is_null() || out.is_null() {
        return false;
    }
    unsafe { *out = *input };
    true
}

#[no_mangle]
pub extern "C" fn SetAutoUnsubscribe(_stream: i32, _timeout: f32) {
    STATE.lock().unwrap_or_else(|e| e.into_inner()).auto_unsubscribe = true;
}

#[no_mangle]
pub extern "C" fn UnsetAutoUnsubscribe(_stream: i32) {
    STATE.lock().unwrap_or_else(|e| e.into_inner()).auto_unsubscribe = false;
}

#[no_mangle]
pub extern "C" fn GetExtendedViewTransformation(out: *mut Transformation) -> bool {
    if out.is_null() {
        return false;
    }
    let tf = STATE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .extended_view_transformation();
    unsafe { *out = tf };
    true
}

#[no_mangle]
pub extern "C" fn ResetExtendedViewDefaultHeadPose() {
    STATE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .reset_default_head_pose();
}

#[no_mangle]
pub extern "C" fn UpdateExtendedViewSimpleSettings(s: *const ExtendedViewSimpleSettings) -> bool {
    if s.is_null() {
        return false;
    }
    STATE.lock().unwrap_or_else(|e| e.into_inner()).simple_settings = unsafe { *s };
    true
}

#[no_mangle]
pub extern "C" fn GetExtendedViewSimpleSettings(out: *mut ExtendedViewSimpleSettings) -> bool {
    if out.is_null() {
        return false;
    }
    unsafe { *out = STATE.lock().unwrap_or_else(|e| e.into_inner()).simple_settings };
    true
}

#[no_mangle]
pub extern "C" fn GetDefaultExtendedViewSimpleSettings(
    out: *mut ExtendedViewSimpleSettings,
) -> bool {
    if out.is_null() {
        return false;
    }
    unsafe { *out = ExtendedViewSimpleSettings::default() };
    true
}

#[no_mangle]
pub extern "C" fn UpdateExtendedViewAdvancedSettings(
    s: *const ExtendedViewAdvancedSettings,
) -> bool {
    if s.is_null() {
        return false;
    }
    STATE.lock().unwrap_or_else(|e| e.into_inner()).adv_settings = unsafe { *s };
    true
}

#[no_mangle]
pub extern "C" fn GetExtendedViewAdvancedSettings(out: *mut ExtendedViewAdvancedSettings) -> bool {
    if out.is_null() {
        return false;
    }
    unsafe { *out = STATE.lock().unwrap_or_else(|e| e.into_inner()).adv_settings };
    true
}

#[no_mangle]
pub extern "C" fn GetDefaultExtendedViewAdvancedSettings(
    out: *mut ExtendedViewAdvancedSettings,
) -> bool {
    if out.is_null() {
        return false;
    }
    unsafe { *out = ExtendedViewAdvancedSettings::default() };
    true
}

#[no_mangle]
pub extern "C" fn SetExtendedViewPaused(paused: bool) {
    let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
    st.ext_paused = paused;
    st.ext_pause_after_recenter = false;
}

#[no_mangle]
pub extern "C" fn SetExtendedViewPausedAfterRecentering() {
    STATE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .ext_pause_after_recenter = true;
}

#[no_mangle]
pub extern "C" fn GetExtendedViewPaused() -> bool {
    let st = STATE.lock().unwrap_or_else(|e| e.into_inner());
    st.ext_paused || st.ext_pause_after_recenter
}

#[no_mangle]
pub extern "C" fn GetExtendedViewSensitivityGradientAsPolyLine(_: *mut c_void, _: i32) -> i32 {
    0
}

#[no_mangle]
pub extern "C" fn GetAimAtGazeFilterGazePoint(out: *mut GazePoint) -> bool {
    GetLatestGazePoint(out)
}

#[no_mangle]
pub extern "C" fn GetResponsiveFilterGazePoint(out: *mut GazePoint) -> bool {
    GetLatestGazePoint(out)
}

#[no_mangle]
pub extern "C" fn SetAimAtGazeFilterSettings(s: *const AimAtGazeFilterSettings) -> bool {
    if s.is_null() {
        return false;
    }
    STATE.lock().unwrap_or_else(|e| e.into_inner()).aim_filter = unsafe { *s };
    true
}

#[no_mangle]
pub extern "C" fn GetAimAtGazeFilterSettings(out: *mut AimAtGazeFilterSettings) -> bool {
    if out.is_null() {
        return false;
    }
    unsafe { *out = STATE.lock().unwrap_or_else(|e| e.into_inner()).aim_filter };
    true
}

#[no_mangle]
pub extern "C" fn SetResponsiveFilterSettings(s: *const ResponsiveFilterSettings) -> bool {
    if s.is_null() {
        return false;
    }
    STATE.lock().unwrap_or_else(|e| e.into_inner()).resp_filter = unsafe { *s };
    true
}

#[no_mangle]
pub extern "C" fn GetResponsiveFilterSettings(out: *mut ResponsiveFilterSettings) -> bool {
    if out.is_null() {
        return false;
    }
    unsafe { *out = STATE.lock().unwrap_or_else(|e| e.into_inner()).resp_filter };
    true
}

#[no_mangle]
pub extern "C" fn SendFeaturesState(_: *const c_void, _: i32) {}
#[no_mangle]
pub extern "C" fn SendFeatureDisabled(_: i32) {}
#[no_mangle]
pub extern "C" fn SendFeatureEnabled(_: i32) {}
#[no_mangle]
pub extern "C" fn SetFeatureList(_: *const c_void, _: i32) {}
#[no_mangle]
pub extern "C" fn SendStatistics(_: *const c_char, _: *const c_char) {}
#[no_mangle]
pub extern "C" fn GetStatisticsLiteral(_: i32) -> *const c_char {
    c"".as_ptr()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vtables::{CppObject, ITobiiGameIntegrationApiVtable};
    use std::net::UdpSocket;

    #[test]
    fn get_api_vtables_and_udp_bridge() {
        std::env::set_var("TOBII5_BRIDGE_ADDR", "127.0.0.1:24244");
        let api_ptr = GetApi(c"ETS2".as_ptr(), 7, 3, 0, 0, std::ptr::null());
        assert!(!api_ptr.is_null());
        assert!(IsApiInitialized());

        let sender = UdpSocket::bind("127.0.0.1:0").unwrap();
        let mut pkt = [0u8; 96];
        pkt[0..4].copy_from_slice(b"TB5B");
        pkt[4..8].copy_from_slice(&7u32.to_le_bytes()); // gaze | head | present
        pkt[8..16].copy_from_slice(&555_000i64.to_le_bytes());
        let vals: [f32; 14] = [
            0.75, 0.25, // gaze [0..1] -> (+0.5, +0.5)
            10.0, -5.0, 600.0, // head pos mm
            8.0, -2.0, 1.5, // head rot deg
            14.0, -4.0, 1.5, // ext rot deg
            10.0, -5.0, 600.0, // ext pos mm
        ];
        for (i, v) in vals.iter().enumerate() {
            let off = 16 + i * 4;
            pkt[off..off + 4].copy_from_slice(&v.to_le_bytes());
        }
        sender.send_to(&pkt, "127.0.0.1:24244").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));

        let api = api_ptr as *mut CppObject<ITobiiGameIntegrationApiVtable>;
        unsafe {
            let vt = &*(*api).vtable;
            (vt.update)(api_ptr);
        }
        assert!(IsConnected());
        assert!(IsPresent());

        let mut gp = GazePoint::default();
        assert!(GetLatestGazePoint(&mut gp));
        assert!((gp.x - 0.5).abs() < 1e-4 && (gp.y - 0.5).abs() < 1e-4);

        let mut hp = HeadPose::default();
        assert!(GetLatestHeadPose(&mut hp));
        assert!((hp.position.z - 600.0).abs() < 1e-4);

        let mut tf = Transformation::default();
        assert!(GetExtendedViewTransformation(&mut tf));
        assert!((tf.rotation.yaw_degrees - 14.0).abs() < 1e-4);

        // Verify in-game ETS2/ATS advanced sliders drive Extended View output.
        let mut adv = ExtendedViewAdvancedSettings::default();
        let mut simple = ExtendedViewSimpleSettings::default();
        let feats = unsafe { ((*(*api).vtable).get_features)(api_ptr) };
        let ev = unsafe {
            let fvt = &*(*(feats as *mut CppObject<crate::vtables::IFeaturesVtable>)).vtable;
            (fvt.get_extended_view)(feats)
        };
        let ev_vt = unsafe { &*(*(ev as *mut CppObject<crate::vtables::IExtendedViewVtable>)).vtable };
        simple.max_yaw_angle_degrees = 45.0;
        simple.max_pitch_up_angle_degrees = 30.0;
        simple.max_pitch_down_angle_degrees = 30.0;
        simple.center_dead_zone_size = 0.0;
        adv.head_sensitivity_yaw = 2.0;
        adv.head_sensitivity_pitch = 1.0;
        adv.head_sensitivity_roll = 1.0;
        adv.gaze_view_sensitivity = 1.0;
        adv.gaze_head_ratio = 0.5;
        adv.head_smoothing_factor = 0.0;
        assert!((ev_vt.update_simple_settings)(ev, &simple));
        assert!((ev_vt.update_advanced_settings)(ev, &adv));
        let mut tf_adv = Transformation::default();
        (ev_vt.get_transformation)(ev, &mut tf_adv);
        // head_yaw=8.0*2.0 (=16.0) + gaze_x=0.5*1.0*0.5*22.5 (=5.625) = 21.625 deg
        assert!((tf_adv.rotation.yaw_degrees - 21.625).abs() < 1e-3, "got {}", tf_adv.rotation.yaw_degrees);

        Shutdown();
    }
}
