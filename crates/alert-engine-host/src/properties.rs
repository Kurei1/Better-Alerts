use std::ffi::{c_char, c_void, CStr, CString};
use std::ptr;

use crate::obs_ffi::{
    obs_data_get_bool, obs_data_get_int, obs_data_get_string, obs_data_set_default_bool,
    obs_data_set_default_int, obs_data_set_default_string, obs_data_set_string,
    obs_properties_add_bool, obs_properties_add_button2, obs_properties_add_int,
    obs_properties_add_text, obs_properties_create, obs_property_set_enabled, ObsData,
    ObsProperties, ObsProperty, OBS_TEXT_DEFAULT, OBS_TEXT_INFO,
};
use crate::SafeSourceRef;

pub const PROP_ALERT_URL: &CStr = c"alert_endpoint_url";
pub const PROP_WIDTH: &CStr = c"canvas_width";
pub const PROP_HEIGHT: &CStr = c"canvas_height";
pub const PROP_MUTE_AUDIO: &CStr = c"mute_audio";
pub const PROP_BTN_RELOAD: &CStr = c"btn_reload";
pub const PROP_BTN_PLUGIN_SETTINGS: &CStr = c"btn_plugin_settings";
pub const PROP_CONN_STATUS: &CStr = c"connection_status";

pub unsafe extern "C" fn get_defaults(settings: *mut ObsData) {
    if settings.is_null() {
        return;
    }
    obs_data_set_default_string(settings, PROP_ALERT_URL.as_ptr(), c"".as_ptr());
    obs_data_set_default_int(settings, PROP_WIDTH.as_ptr(), 1920);
    obs_data_set_default_int(settings, PROP_HEIGHT.as_ptr(), 1080);
    obs_data_set_default_bool(settings, PROP_MUTE_AUDIO.as_ptr(), false);
    obs_data_set_default_string(
        settings,
        PROP_CONN_STATUS.as_ptr(),
        c"Enter an Alert URL and click Done or Reload Page.".as_ptr(),
    );
}

pub unsafe extern "C" fn get_properties(data: *mut c_void) -> *mut ObsProperties {
    let props = obs_properties_create();
    if props.is_null() {
        return props;
    }

    obs_properties_add_text(
        props,
        PROP_ALERT_URL.as_ptr(),
        c"Alert URL".as_ptr(),
        OBS_TEXT_DEFAULT,
    );
    obs_properties_add_int(
        props,
        PROP_WIDTH.as_ptr(),
        c"Width".as_ptr(),
        128,
        3840,
        2,
    );
    obs_properties_add_int(
        props,
        PROP_HEIGHT.as_ptr(),
        c"Height".as_ptr(),
        128,
        2160,
        2,
    );
    obs_properties_add_bool(
        props,
        PROP_MUTE_AUDIO.as_ptr(),
        c"Mute Audio".as_ptr(),
    );
    obs_properties_add_button2(
        props,
        PROP_BTN_RELOAD.as_ptr(),
        c"Reload Page".as_ptr(),
        on_btn_reload,
        data,
    );
    obs_properties_add_button2(
        props,
        PROP_BTN_PLUGIN_SETTINGS.as_ptr(),
        c"Open Plugin Settings".as_ptr(),
        on_btn_plugin_settings,
        data,
    );

    let status_prop = obs_properties_add_text(
        props,
        PROP_CONN_STATUS.as_ptr(),
        c"Status".as_ptr(),
        OBS_TEXT_INFO,
    );
    if !status_prop.is_null() {
        obs_property_set_enabled(status_prop, false);
    }

    let _ = data;
    props
}

unsafe extern "C" fn on_btn_reload(
    _props: *mut ObsProperties,
    _property: *mut ObsProperty,
    data: *mut c_void,
) -> bool {
    if data.is_null() {
        return false;
    }
    let state = &*(data as *mut crate::AlertSourceState);
    state.reload_page();
    false
}

unsafe extern "C" fn on_btn_plugin_settings(
    _props: *mut ObsProperties,
    _property: *mut ObsProperty,
    _data: *mut c_void,
) -> bool {
    crate::settings_dialog::open_settings_dialog(crate::detected_host_app());
    false
}

pub fn get_str(settings: *mut ObsData, key: &CStr) -> String {
    if settings.is_null() {
        return String::new();
    }
    unsafe {
        let p = obs_data_get_string(settings, key.as_ptr());
        if p.is_null() {
            String::new()
        } else {
            CStr::from_ptr(p).to_string_lossy().into_owned()
        }
    }
}

pub fn set_str(settings: *mut ObsData, key: &CStr, value: &str) {
    if settings.is_null() {
        return;
    }
    let sanitized = value.replace('\0', "");
    if let Ok(cval) = CString::new(sanitized) {
        unsafe { obs_data_set_string(settings, key.as_ptr(), cval.as_ptr()) };
    }
}

pub fn get_i64(settings: *mut ObsData, key: &CStr, fallback: i64) -> i64 {
    if settings.is_null() {
        return fallback;
    }
    unsafe { obs_data_get_int(settings, key.as_ptr()) }
}

pub fn get_bool(settings: *mut ObsData, key: &CStr, fallback: bool) -> bool {
    if settings.is_null() {
        return fallback;
    }
    unsafe { obs_data_get_bool(settings, key.as_ptr()) }
}

pub fn update_status_on_source(source_ref: &SafeSourceRef, status_text: &str) {
    if let Some(settings) = source_ref.get_settings() {
        set_str(settings, PROP_CONN_STATUS, status_text);
        source_ref.release_settings(settings);
        source_ref.update_properties();
    }
}

pub fn _unused_ptr_guard() -> *const c_char {
    ptr::null()
}
