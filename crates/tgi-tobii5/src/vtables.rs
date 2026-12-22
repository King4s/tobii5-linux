//! Exact MSVC x64 C++ vtable layouts verified from ETS2's shipped
//! `tobii_gameintegration_x64.dll` (`0x18026d2e0`, `0x18026d338`, `0x18026d850`,
//! `0x18026d920`, `0x18026db08`).

use crate::abi::{
    AimAtGazeFilterSettings, ExtendedViewAdvancedSettings, ExtendedViewSimpleSettings, GazePoint,
    HeadPose, Rectangle, ResponsiveFilterSettings, TrackerInfo, Transformation,
};
use crate::state::STATE;
use std::ffi::{c_char, c_void};

#[repr(C)]
pub struct CppObject<V> {
    pub vtable: *const V,
}

#[repr(C)]
pub struct ITobiiGameIntegrationApiVtable {
    pub get_tracker_controller: extern "C" fn(*mut c_void) -> *mut c_void,        // 0x00
    pub get_streams_provider: extern "C" fn(*mut c_void) -> *mut c_void,          // 0x08
    pub get_features: extern "C" fn(*mut c_void) -> *mut c_void,                  // 0x10
    pub get_statistics: extern "C" fn(*mut c_void) -> *mut c_void,                // 0x18
    pub get_filters: extern "C" fn(*mut c_void) -> *mut c_void,                   // 0x20
    pub set_application_name: extern "C" fn(*mut c_void, *const c_char),          // 0x28
    pub update: extern "C" fn(*mut c_void),                                       // 0x30
    pub shutdown: extern "C" fn(*mut c_void),                                     // 0x38
}

#[repr(C)]
pub struct ITrackerControllerVtable {
    pub get_tracker_info_by_url:
        extern "C" fn(*mut c_void, *const c_char, *mut TrackerInfo) -> bool,      // 0x00
    pub get_tracker_info: extern "C" fn(*mut c_void, *mut TrackerInfo) -> bool,   // 0x08
    pub update_tracker_infos: extern "C" fn(*mut c_void),                         // 0x10
    pub get_tracker_infos: extern "C" fn(*mut c_void, *mut i32) -> *const TrackerInfo, // 0x18
    pub track_hmd: extern "C" fn(*mut c_void) -> bool,                            // 0x20
    pub track_rectangle: extern "C" fn(*mut c_void, *const Rectangle) -> bool,    // 0x28
    pub track_window: extern "C" fn(*mut c_void, *mut c_void) -> bool,            // 0x30
    pub stop_tracking: extern "C" fn(*mut c_void),                                // 0x38
    pub is_connected: extern "C" fn(*mut c_void) -> bool,                         // 0x40
    pub is_device_enabled: extern "C" fn(*mut c_void) -> bool,                    // 0x48
    pub track_tracker: extern "C" fn(*mut c_void, *const c_char) -> bool,         // 0x50
}

#[repr(C)]
pub struct IStreamsProviderVtable {
    pub get_head_poses: extern "C" fn(*mut c_void, *mut *const HeadPose) -> i32,    // 0x00
    pub get_latest_head_pose: extern "C" fn(*mut c_void, *mut HeadPose) -> bool,    // 0x08
    pub get_gaze_points: extern "C" fn(*mut c_void, *mut *const GazePoint) -> i32,  // 0x10
    pub get_latest_gaze_point: extern "C" fn(*mut c_void, *mut GazePoint) -> bool,  // 0x18
    pub get_head_poses_alt: extern "C" fn(*mut c_void, *mut *const HeadPose) -> i32,// 0x20
    pub get_latest_head_pose_alt: extern "C" fn(*mut c_void, *mut HeadPose) -> bool,// 0x28
    pub get_hmd_gaze: extern "C" fn(*mut c_void, *mut *const c_void) -> i32,        // 0x30
    pub get_latest_hmd_gaze: extern "C" fn(*mut c_void, *mut c_void) -> bool,       // 0x38
    pub is_present: extern "C" fn(*mut c_void) -> bool,                             // 0x40
    pub set_auto_unsubscribe: extern "C" fn(*mut c_void, i32, f32),                 // 0x48
    pub unset_auto_unsubscribe: extern "C" fn(*mut c_void, i32),                    // 0x50
    pub convert_gaze_point:
        extern "C" fn(*mut c_void, *const GazePoint, i32, i32, *mut GazePoint) -> bool, // 0x58
}

#[repr(C)]
pub struct IFeaturesVtable {
    pub get_extended_view: extern "C" fn(*mut c_void) -> *mut c_void, // 0x00
}

#[repr(C)]
pub struct IExtendedViewVtable {
    pub get_transformation:
        extern "C" fn(*mut c_void, *mut Transformation) -> *mut Transformation,               // 0x00 (sret)
    pub update_advanced_settings:
        extern "C" fn(*mut c_void, *const ExtendedViewAdvancedSettings) -> bool,              // 0x08
    pub reset_default_head_pose: extern "C" fn(*mut c_void),                                  // 0x10
    pub set_paused: extern "C" fn(*mut c_void, bool),                                         // 0x18
    pub set_paused_after_recentering: extern "C" fn(*mut c_void),                             // 0x20
    pub get_paused: extern "C" fn(*mut c_void) -> bool,                                       // 0x28
    pub update_simple_settings:
        extern "C" fn(*mut c_void, *const ExtendedViewSimpleSettings) -> bool,                // 0x30
    pub get_advanced_settings:
        extern "C" fn(*mut c_void, *mut ExtendedViewAdvancedSettings) -> *mut ExtendedViewAdvancedSettings, // 0x38 (sret)
    pub get_simple_settings:
        extern "C" fn(*mut c_void, *mut ExtendedViewSimpleSettings) -> *mut ExtendedViewSimpleSettings, // 0x40 (sret)
    pub get_sensitivity_gradient: extern "C" fn(*mut c_void, *mut c_void, i32) -> i32,        // 0x48
    pub reserved_10: extern "C" fn(*mut c_void),                                              // 0x50
    pub reserved_11: extern "C" fn(*mut c_void),                                              // 0x58
}

#[repr(C)]
pub struct IStatisticsVtable {
    pub slots: [extern "C" fn(*mut c_void); 8],
}

#[repr(C)]
pub struct IFiltersVtable {
    pub get_responsive_settings:
        extern "C" fn(*mut c_void, *mut ResponsiveFilterSettings) -> *mut ResponsiveFilterSettings, // 0x00
    pub set_responsive_settings:
        extern "C" fn(*mut c_void, *const ResponsiveFilterSettings) -> bool,                        // 0x08
    pub get_aim_settings:
        extern "C" fn(*mut c_void, *mut AimAtGazeFilterSettings) -> *mut AimAtGazeFilterSettings,   // 0x10
    pub set_aim_settings:
        extern "C" fn(*mut c_void, *const AimAtGazeFilterSettings) -> bool,                         // 0x18
    pub get_aim_gaze: extern "C" fn(*mut c_void, *mut GazePoint) -> bool,                           // 0x20
    pub get_responsive_gaze: extern "C" fn(*mut c_void, *mut GazePoint) -> bool,                    // 0x28
    pub reserved: [extern "C" fn(*mut c_void); 4],
}

extern "C" fn api_get_tracker_controller(_: *mut c_void) -> *mut c_void {
    (&raw mut TRACKER_OBJ).cast()
}
extern "C" fn api_get_streams_provider(_: *mut c_void) -> *mut c_void {
    (&raw mut STREAMS_OBJ).cast()
}
extern "C" fn api_get_features(_: *mut c_void) -> *mut c_void {
    (&raw mut FEATURES_OBJ).cast()
}
extern "C" fn api_get_statistics(_: *mut c_void) -> *mut c_void {
    (&raw mut STATS_OBJ).cast()
}
extern "C" fn api_get_filters(_: *mut c_void) -> *mut c_void {
    (&raw mut FILTERS_OBJ).cast()
}
extern "C" fn api_set_app_name(_: *mut c_void, _: *const c_char) {}
extern "C" fn api_update(_: *mut c_void) {
    STATE.lock().unwrap_or_else(|e| e.into_inner()).poll_bridge();
}
extern "C" fn api_shutdown(_: *mut c_void) {
    STATE.lock().unwrap_or_else(|e| e.into_inner()).shutdown();
}

extern "C" fn tc_get_info_by_url(_: *mut c_void, _: *const c_char, out: *mut TrackerInfo) -> bool {
    tc_get_info(std::ptr::null_mut(), out)
}
extern "C" fn tc_get_info(_: *mut c_void, out: *mut TrackerInfo) -> bool {
    if out.is_null() {
        return false;
    }
    let st = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let mut info = st.tracker_info;
    info.is_attached = st.is_connected();
    unsafe { *out = info };
    true
}
extern "C" fn tc_update_infos(_: *mut c_void) {
    STATE.lock().unwrap_or_else(|e| e.into_inner()).poll_bridge();
}
extern "C" fn tc_get_infos(_: *mut c_void, count: *mut i32) -> *const TrackerInfo {
    let st = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if !count.is_null() {
        unsafe { *count = if st.is_connected() { 1 } else { 0 } };
    }
    &raw const st.tracker_info
}
extern "C" fn tc_track_hmd(_: *mut c_void) -> bool {
    STATE.lock().unwrap_or_else(|e| e.into_inner()).tracking = true;
    true
}
extern "C" fn tc_track_rect(_: *mut c_void, _: *const Rectangle) -> bool {
    STATE.lock().unwrap_or_else(|e| e.into_inner()).tracking = true;
    true
}
extern "C" fn tc_track_window(_: *mut c_void, _: *mut c_void) -> bool {
    STATE.lock().unwrap_or_else(|e| e.into_inner()).tracking = true;
    true
}
extern "C" fn tc_stop_tracking(_: *mut c_void) {
    STATE.lock().unwrap_or_else(|e| e.into_inner()).tracking = false;
}
extern "C" fn tc_is_connected(_: *mut c_void) -> bool {
    STATE.lock().unwrap_or_else(|e| e.into_inner()).is_connected()
}
extern "C" fn tc_is_device_enabled(_: *mut c_void) -> bool {
    let st = STATE.lock().unwrap_or_else(|e| e.into_inner());
    st.initialized && st.is_connected()
}
extern "C" fn tc_track_tracker(_: *mut c_void, _: *const c_char) -> bool {
    STATE.lock().unwrap_or_else(|e| e.into_inner()).tracking = true;
    true
}

extern "C" fn sp_get_head_poses(_: *mut c_void, out_ptr: *mut *const HeadPose) -> i32 {
    let st = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if !st.head_valid {
        return 0;
    }
    if !out_ptr.is_null() {
        unsafe { *out_ptr = &raw const st.head_pose };
    }
    1
}
extern "C" fn sp_get_latest_head_pose(_: *mut c_void, out: *mut HeadPose) -> bool {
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
extern "C" fn sp_get_gaze_points(_: *mut c_void, out_ptr: *mut *const GazePoint) -> i32 {
    let st = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if !st.gaze_valid {
        return 0;
    }
    if !out_ptr.is_null() {
        unsafe { *out_ptr = &raw const st.gaze };
    }
    1
}
extern "C" fn sp_get_latest_gaze_point(_: *mut c_void, out: *mut GazePoint) -> bool {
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
extern "C" fn sp_get_hmd_gaze(_: *mut c_void, _: *mut *const c_void) -> i32 {
    0
}
extern "C" fn sp_get_latest_hmd_gaze(_: *mut c_void, _: *mut c_void) -> bool {
    false
}
extern "C" fn sp_is_present(_: *mut c_void) -> bool {
    STATE.lock().unwrap_or_else(|e| e.into_inner()).present
}
extern "C" fn sp_set_auto_unsub(_: *mut c_void, _: i32, _: f32) {
    STATE.lock().unwrap_or_else(|e| e.into_inner()).auto_unsubscribe = true;
}
extern "C" fn sp_unset_auto_unsub(_: *mut c_void, _: i32) {
    STATE.lock().unwrap_or_else(|e| e.into_inner()).auto_unsubscribe = false;
}
extern "C" fn sp_convert_gaze(
    _: *mut c_void,
    input: *const GazePoint,
    _: i32,
    _: i32,
    out: *mut GazePoint,
) -> bool {
    if input.is_null() || out.is_null() {
        return false;
    }
    unsafe { *out = *input };
    true
}

extern "C" fn feat_get_extended_view(_: *mut c_void) -> *mut c_void {
    (&raw mut EXT_VIEW_OBJ).cast()
}

extern "C" fn ev_get_transformation(_: *mut c_void, out: *mut Transformation) -> *mut Transformation {
    let tf = STATE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .extended_view_transformation();
    if !out.is_null() {
        unsafe { *out = tf };
    }
    out
}
extern "C" fn ev_update_adv(_: *mut c_void, s: *const ExtendedViewAdvancedSettings) -> bool {
    if s.is_null() {
        return false;
    }
    let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
    st.adv_settings = unsafe { *s };
    st.use_game_sliders = true;
    st.use_adv_settings = true;
    st.has_smooth = false;
    true
}
extern "C" fn ev_reset_default_pose(_: *mut c_void) {
    STATE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .reset_default_head_pose();
}
extern "C" fn ev_set_paused(_: *mut c_void, paused: bool) {
    let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
    st.ext_paused = paused;
    st.ext_pause_after_recenter = false;
}
extern "C" fn ev_set_paused_after_recenter(_: *mut c_void) {
    STATE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .ext_pause_after_recenter = true;
}
extern "C" fn ev_get_paused(_: *mut c_void) -> bool {
    let st = STATE.lock().unwrap_or_else(|e| e.into_inner());
    st.ext_paused || st.ext_pause_after_recenter
}
extern "C" fn ev_update_simple(_: *mut c_void, s: *const ExtendedViewSimpleSettings) -> bool {
    if s.is_null() {
        return false;
    }
    let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
    st.simple_settings = unsafe { *s };
    st.use_game_sliders = true;
    st.has_smooth = false;
    true
}
extern "C" fn ev_get_adv(
    _: *mut c_void,
    out: *mut ExtendedViewAdvancedSettings,
) -> *mut ExtendedViewAdvancedSettings {
    let s = STATE.lock().unwrap_or_else(|e| e.into_inner()).adv_settings;
    if !out.is_null() {
        unsafe { *out = s };
    }
    out
}
extern "C" fn ev_get_simple(
    _: *mut c_void,
    out: *mut ExtendedViewSimpleSettings,
) -> *mut ExtendedViewSimpleSettings {
    let s = STATE.lock().unwrap_or_else(|e| e.into_inner()).simple_settings;
    if !out.is_null() {
        unsafe { *out = s };
    }
    out
}
extern "C" fn ev_get_gradient(_: *mut c_void, _: *mut c_void, _: i32) -> i32 {
    0
}
extern "C" fn noop(_: *mut c_void) {}

extern "C" fn flt_get_resp(
    _: *mut c_void,
    out: *mut ResponsiveFilterSettings,
) -> *mut ResponsiveFilterSettings {
    let s = STATE.lock().unwrap_or_else(|e| e.into_inner()).resp_filter;
    if !out.is_null() {
        unsafe { *out = s };
    }
    out
}
extern "C" fn flt_set_resp(_: *mut c_void, s: *const ResponsiveFilterSettings) -> bool {
    if s.is_null() {
        return false;
    }
    STATE.lock().unwrap_or_else(|e| e.into_inner()).resp_filter = unsafe { *s };
    true
}
extern "C" fn flt_get_aim(
    _: *mut c_void,
    out: *mut AimAtGazeFilterSettings,
) -> *mut AimAtGazeFilterSettings {
    let s = STATE.lock().unwrap_or_else(|e| e.into_inner()).aim_filter;
    if !out.is_null() {
        unsafe { *out = s };
    }
    out
}
extern "C" fn flt_set_aim(_: *mut c_void, s: *const AimAtGazeFilterSettings) -> bool {
    if s.is_null() {
        return false;
    }
    STATE.lock().unwrap_or_else(|e| e.into_inner()).aim_filter = unsafe { *s };
    true
}
extern "C" fn flt_get_gaze(_: *mut c_void, out: *mut GazePoint) -> bool {
    sp_get_latest_gaze_point(std::ptr::null_mut(), out)
}

static API_VTABLE: ITobiiGameIntegrationApiVtable = ITobiiGameIntegrationApiVtable {
    get_tracker_controller: api_get_tracker_controller,
    get_streams_provider: api_get_streams_provider,
    get_features: api_get_features,
    get_statistics: api_get_statistics,
    get_filters: api_get_filters,
    set_application_name: api_set_app_name,
    update: api_update,
    shutdown: api_shutdown,
};
static TRACKER_VTABLE: ITrackerControllerVtable = ITrackerControllerVtable {
    get_tracker_info_by_url: tc_get_info_by_url,
    get_tracker_info: tc_get_info,
    update_tracker_infos: tc_update_infos,
    get_tracker_infos: tc_get_infos,
    track_hmd: tc_track_hmd,
    track_rectangle: tc_track_rect,
    track_window: tc_track_window,
    stop_tracking: tc_stop_tracking,
    is_connected: tc_is_connected,
    is_device_enabled: tc_is_device_enabled,
    track_tracker: tc_track_tracker,
};
static STREAMS_VTABLE: IStreamsProviderVtable = IStreamsProviderVtable {
    get_head_poses: sp_get_head_poses,
    get_latest_head_pose: sp_get_latest_head_pose,
    get_gaze_points: sp_get_gaze_points,
    get_latest_gaze_point: sp_get_latest_gaze_point,
    get_head_poses_alt: sp_get_head_poses,
    get_latest_head_pose_alt: sp_get_latest_head_pose,
    get_hmd_gaze: sp_get_hmd_gaze,
    get_latest_hmd_gaze: sp_get_latest_hmd_gaze,
    is_present: sp_is_present,
    set_auto_unsubscribe: sp_set_auto_unsub,
    unset_auto_unsubscribe: sp_unset_auto_unsub,
    convert_gaze_point: sp_convert_gaze,
};
static FEATURES_VTABLE: IFeaturesVtable = IFeaturesVtable {
    get_extended_view: feat_get_extended_view,
};
static EXT_VIEW_VTABLE: IExtendedViewVtable = IExtendedViewVtable {
    get_transformation: ev_get_transformation,
    update_advanced_settings: ev_update_adv,
    reset_default_head_pose: ev_reset_default_pose,
    set_paused: ev_set_paused,
    set_paused_after_recentering: ev_set_paused_after_recenter,
    get_paused: ev_get_paused,
    update_simple_settings: ev_update_simple,
    get_advanced_settings: ev_get_adv,
    get_simple_settings: ev_get_simple,
    get_sensitivity_gradient: ev_get_gradient,
    reserved_10: noop,
    reserved_11: noop,
};
static STATS_VTABLE: IStatisticsVtable = IStatisticsVtable { slots: [noop; 8] };
static FILTERS_VTABLE: IFiltersVtable = IFiltersVtable {
    get_responsive_settings: flt_get_resp,
    set_responsive_settings: flt_set_resp,
    get_aim_settings: flt_get_aim,
    set_aim_settings: flt_set_aim,
    get_aim_gaze: flt_get_gaze,
    get_responsive_gaze: flt_get_gaze,
    reserved: [noop; 4],
};

pub static mut API_OBJ: CppObject<ITobiiGameIntegrationApiVtable> = CppObject {
    vtable: &API_VTABLE,
};
static mut TRACKER_OBJ: CppObject<ITrackerControllerVtable> = CppObject {
    vtable: &TRACKER_VTABLE,
};
static mut STREAMS_OBJ: CppObject<IStreamsProviderVtable> = CppObject {
    vtable: &STREAMS_VTABLE,
};
static mut FEATURES_OBJ: CppObject<IFeaturesVtable> = CppObject {
    vtable: &FEATURES_VTABLE,
};
static mut EXT_VIEW_OBJ: CppObject<IExtendedViewVtable> = CppObject {
    vtable: &EXT_VIEW_VTABLE,
};
static mut STATS_OBJ: CppObject<IStatisticsVtable> = CppObject {
    vtable: &STATS_VTABLE,
};
static mut FILTERS_OBJ: CppObject<IFiltersVtable> = CppObject {
    vtable: &FILTERS_VTABLE,
};
