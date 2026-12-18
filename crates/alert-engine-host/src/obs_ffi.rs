#![allow(non_camel_case_types, dead_code)]

use std::ffi::{c_char, c_int, c_longlong, c_void};
#[cfg(not(test))]
use std::ffi::CString;

/// Matches Streamlabs Desktop `obs.dll` v31.1.2 (`LIBOBS_API_VER`).
pub const LIBOBS_API_VER: u32 = (31 << 24) | (1 << 16) | 2;

pub const OBS_SOURCE_TYPE_INPUT: c_int = 0;

pub const OBS_SOURCE_VIDEO: u32 = 1 << 0;
pub const OBS_SOURCE_AUDIO: u32 = 1 << 1;
pub const OBS_SOURCE_CUSTOM_DRAW: u32 = 1 << 3;
pub const OBS_SOURCE_SRGB: u32 = 1 << 15;

pub const OBS_ICON_TYPE_MEDIA: c_int = 6;
pub const OBS_ICON_TYPE_BROWSER: c_int = 12;

pub const OBS_EFFECT_PREMULTIPLIED_ALPHA: c_int = 7;

pub const OBS_COMBO_TYPE_LIST: c_int = 2;
pub const OBS_COMBO_FORMAT_STRING: c_int = 3;

pub const OBS_TEXT_DEFAULT: c_int = 0;
pub const OBS_TEXT_INFO: c_int = 3;

pub const OBS_GROUP_NORMAL: c_int = 1;

pub const GS_RGBA: c_int = 3;
pub const GS_DYNAMIC: u32 = 1 << 1;

pub const SPEAKERS_MONO: c_int = 1;
pub const SPEAKERS_STEREO: c_int = 2;
pub const AUDIO_FORMAT_FLOAT: c_int = 4;

pub const LOG_ERROR: c_int = 100;
pub const LOG_WARNING: c_int = 200;
pub const LOG_INFO: c_int = 300;

#[repr(C)]
pub struct ObsModule {
    _private: [u8; 0],
}
#[repr(C)]
pub struct ObsSource {
    _private: [u8; 0],
}
#[repr(C)]
pub struct ObsData {
    _private: [u8; 0],
}
#[repr(C)]
pub struct ObsProperties {
    _private: [u8; 0],
}
#[repr(C)]
pub struct ObsProperty {
    _private: [u8; 0],
}
#[repr(C)]
pub struct GsEffect {
    _private: [u8; 0],
}
#[repr(C)]
pub struct GsEparam {
    _private: [u8; 0],
}
#[repr(C)]
pub struct GsTexture {
    _private: [u8; 0],
}

#[repr(C)]
pub struct ObsSourceAudio {
    pub data: [*const u8; 8],
    pub frames: u32,
    pub speakers: c_int,
    pub format: c_int,
    pub samples_per_sec: u32,
    pub timestamp: u64,
}

pub type ObsPropertyClickedT =
    unsafe extern "C" fn(props: *mut ObsProperties, property: *mut ObsProperty, data: *mut c_void) -> bool;

pub type ObsPropertyModifiedT =
    unsafe extern "C" fn(props: *mut ObsProperties, property: *mut ObsProperty, settings: *mut ObsData) -> bool;

pub type ObsPropertyModified2T = unsafe extern "C" fn(
    priv_data: *mut c_void,
    props: *mut ObsProperties,
    property: *mut ObsProperty,
    settings: *mut ObsData,
) -> bool;

/// Exact `struct obs_source_info` layout for libobs 31.1.2 (52 fields).
#[repr(C)]
pub struct ObsSourceInfo {
    pub id: *const c_char,
    pub source_type: c_int,
    pub output_flags: u32,
    pub get_name: Option<unsafe extern "C" fn(type_data: *mut c_void) -> *const c_char>,
    pub create: Option<unsafe extern "C" fn(settings: *mut ObsData, source: *mut ObsSource) -> *mut c_void>,
    pub destroy: Option<unsafe extern "C" fn(data: *mut c_void)>,
    pub get_width: Option<unsafe extern "C" fn(data: *mut c_void) -> u32>,
    pub get_height: Option<unsafe extern "C" fn(data: *mut c_void) -> u32>,
    pub get_defaults: Option<unsafe extern "C" fn(settings: *mut ObsData)>,
    pub get_properties: Option<unsafe extern "C" fn(data: *mut c_void) -> *mut ObsProperties>,
    pub update: Option<unsafe extern "C" fn(data: *mut c_void, settings: *mut ObsData)>,
    pub activate: Option<unsafe extern "C" fn(data: *mut c_void)>,
    pub deactivate: Option<unsafe extern "C" fn(data: *mut c_void)>,
    pub show: Option<unsafe extern "C" fn(data: *mut c_void)>,
    pub hide: Option<unsafe extern "C" fn(data: *mut c_void)>,
    pub video_tick: Option<unsafe extern "C" fn(data: *mut c_void, seconds: f32)>,
    pub video_render: Option<unsafe extern "C" fn(data: *mut c_void, effect: *mut GsEffect)>,
    pub filter_video: Option<unsafe extern "C" fn(data: *mut c_void, frame: *mut c_void) -> *mut c_void>,
    pub filter_audio: Option<unsafe extern "C" fn(data: *mut c_void, audio: *mut c_void) -> *mut c_void>,
    pub enum_active_sources: Option<unsafe extern "C" fn(data: *mut c_void, cb: *mut c_void, param: *mut c_void)>,
    pub save: Option<unsafe extern "C" fn(data: *mut c_void, settings: *mut ObsData)>,
    pub load: Option<unsafe extern "C" fn(data: *mut c_void, settings: *mut ObsData)>,
    pub mouse_click: Option<unsafe extern "C" fn(data: *mut c_void, event: *const c_void, click_type: i32, mouse_up: bool, click_count: u32)>,
    pub mouse_move: Option<unsafe extern "C" fn(data: *mut c_void, event: *const c_void, mouse_leave: bool)>,
    pub mouse_wheel: Option<unsafe extern "C" fn(data: *mut c_void, event: *const c_void, x_delta: i32, y_delta: i32)>,
    pub focus: Option<unsafe extern "C" fn(data: *mut c_void, focus: bool)>,
    pub key_click: Option<unsafe extern "C" fn(data: *mut c_void, event: *const c_void, key_up: bool)>,
    pub filter_remove: Option<unsafe extern "C" fn(data: *mut c_void, source: *mut ObsSource)>,
    pub type_data: *mut c_void,
    pub free_type_data: Option<unsafe extern "C" fn(type_data: *mut c_void)>,
    pub audio_render: Option<unsafe extern "C" fn(data: *mut c_void, ts_out: *mut u64, audio_output: *mut c_void, mixers: u32, channels: usize, sample_rate: usize) -> bool>,
    pub enum_all_sources: Option<unsafe extern "C" fn(data: *mut c_void, cb: *mut c_void, param: *mut c_void)>,
    pub transition_start: Option<unsafe extern "C" fn(data: *mut c_void)>,
    pub transition_stop: Option<unsafe extern "C" fn(data: *mut c_void)>,
    pub get_defaults2: Option<unsafe extern "C" fn(type_data: *mut c_void, settings: *mut ObsData)>,
    pub get_properties2: Option<unsafe extern "C" fn(data: *mut c_void, type_data: *mut c_void) -> *mut ObsProperties>,
    pub audio_mix: Option<unsafe extern "C" fn(data: *mut c_void, ts_out: *mut u64, audio_output: *mut c_void, channels: usize, sample_rate: usize) -> bool>,
    pub icon_type: c_int,
    pub media_play_pause: Option<unsafe extern "C" fn(data: *mut c_void, pause: bool)>,
    pub media_restart: Option<unsafe extern "C" fn(data: *mut c_void)>,
    pub media_stop: Option<unsafe extern "C" fn(data: *mut c_void)>,
    pub media_next: Option<unsafe extern "C" fn(data: *mut c_void)>,
    pub media_previous: Option<unsafe extern "C" fn(data: *mut c_void)>,
    pub media_get_duration: Option<unsafe extern "C" fn(data: *mut c_void) -> i64>,
    pub media_get_time: Option<unsafe extern "C" fn(data: *mut c_void) -> i64>,
    pub media_set_time: Option<unsafe extern "C" fn(data: *mut c_void, ms: i64)>,
    pub media_get_state: Option<unsafe extern "C" fn(data: *mut c_void) -> c_int>,
    pub version: u32,
    pub unversioned_id: *const c_char,
    pub missing_files: Option<unsafe extern "C" fn(data: *mut c_void) -> *mut c_void>,
    pub video_get_color_space: Option<unsafe extern "C" fn(data: *mut c_void, count: usize, preferred: *const c_int) -> c_int>,
    pub filter_add: Option<unsafe extern "C" fn(data: *mut c_void, source: *mut ObsSource)>,
}

impl Default for ObsSourceInfo {
    fn default() -> Self {
        unsafe { std::mem::zeroed() }
    }
}

#[cfg(not(test))]
#[link(name = "obs", kind = "raw-dylib")]
extern "C" {
    pub fn obs_register_source_s(info: *const ObsSourceInfo, size: usize);
    pub fn obs_source_draw(
        image: *mut GsTexture,
        x: c_int,
        y: c_int,
        cx: u32,
        cy: u32,
        flip: bool,
    );
    pub fn obs_source_output_audio(source: *mut ObsSource, audio: *const ObsSourceAudio);
    pub fn obs_source_update_properties(source: *mut ObsSource);
    pub fn obs_source_get_settings(source: *mut ObsSource) -> *mut ObsData;
    pub fn obs_source_showing(source: *mut ObsSource) -> bool;
    pub fn obs_source_active(source: *mut ObsSource) -> bool;
    pub fn obs_data_release(data: *mut ObsData);
    pub fn obs_get_base_effect(effect: c_int) -> *mut GsEffect;
    pub fn obs_enter_graphics();
    pub fn obs_leave_graphics();

    pub fn gs_get_device_obj() -> *mut c_void;
    pub fn gs_texture_open_shared(handle: u32) -> *mut GsTexture;
    pub fn gs_texture_create(
        width: u32,
        height: u32,
        color_format: c_int,
        levels: u32,
        data: *mut *const u8,
        flags: u32,
    ) -> *mut GsTexture;
    pub fn gs_texture_destroy(tex: *mut GsTexture);
    pub fn gs_texture_set_image(
        tex: *mut GsTexture,
        data: *const u8,
        linesize: u32,
        invert: bool,
    );
    pub fn gs_effect_get_param_by_name(effect: *const GsEffect, name: *const c_char) -> *mut GsEparam;
    pub fn gs_effect_set_texture(param: *mut GsEparam, val: *mut GsTexture);
    pub fn gs_effect_loop(effect: *mut GsEffect, name: *const c_char) -> bool;
    pub fn gs_draw_sprite(tex: *mut GsTexture, flip: u32, width: u32, height: u32);

    pub fn obs_properties_create() -> *mut ObsProperties;
    pub fn obs_properties_get(props: *mut ObsProperties, property: *const c_char) -> *mut ObsProperty;
    pub fn obs_properties_add_text(
        props: *mut ObsProperties,
        name: *const c_char,
        description: *const c_char,
        text_type: c_int,
    ) -> *mut ObsProperty;
    pub fn obs_properties_add_list(
        props: *mut ObsProperties,
        name: *const c_char,
        description: *const c_char,
        combo_type: c_int,
        format: c_int,
    ) -> *mut ObsProperty;
    pub fn obs_properties_add_bool(
        props: *mut ObsProperties,
        name: *const c_char,
        description: *const c_char,
    ) -> *mut ObsProperty;
    pub fn obs_properties_add_int(
        props: *mut ObsProperties,
        name: *const c_char,
        description: *const c_char,
        min: c_int,
        max: c_int,
        step: c_int,
    ) -> *mut ObsProperty;
    pub fn obs_properties_add_button2(
        props: *mut ObsProperties,
        name: *const c_char,
        text: *const c_char,
        callback: ObsPropertyClickedT,
        priv_data: *mut c_void,
    ) -> *mut ObsProperty;
    pub fn obs_properties_add_group(
        props: *mut ObsProperties,
        name: *const c_char,
        description: *const c_char,
        group_type: c_int,
        group: *mut ObsProperties,
    ) -> *mut ObsProperty;

    pub fn obs_property_set_modified_callback(p: *mut ObsProperty, modified: ObsPropertyModifiedT);
    pub fn obs_property_set_modified_callback2(
        p: *mut ObsProperty,
        modified: ObsPropertyModified2T,
        priv_data: *mut c_void,
    );
    pub fn obs_property_set_visible(p: *mut ObsProperty, visible: bool);
    pub fn obs_property_set_enabled(p: *mut ObsProperty, enabled: bool);
    pub fn obs_property_set_long_description(p: *mut ObsProperty, long_description: *const c_char);
    pub fn obs_property_list_clear(p: *mut ObsProperty);
    pub fn obs_property_list_add_string(
        p: *mut ObsProperty,
        name: *const c_char,
        val: *const c_char,
    ) -> usize;

    pub fn obs_data_get_string(data: *mut ObsData, name: *const c_char) -> *const c_char;
    pub fn obs_data_set_string(data: *mut ObsData, name: *const c_char, val: *const c_char);
    pub fn obs_data_set_default_string(data: *mut ObsData, name: *const c_char, val: *const c_char);
    pub fn obs_data_get_int(data: *mut ObsData, name: *const c_char) -> c_longlong;
    pub fn obs_data_set_default_int(data: *mut ObsData, name: *const c_char, val: c_longlong);
    pub fn obs_data_get_bool(data: *mut ObsData, name: *const c_char) -> bool;
    pub fn obs_data_set_default_bool(data: *mut ObsData, name: *const c_char, val: bool);

    pub fn os_gettime_ns() -> u64;
    pub fn blog(log_level: c_int, format: *const c_char, ...);
}

#[cfg(test)]
pub unsafe extern "C" fn obs_register_source_s(_info: *const ObsSourceInfo, _size: usize) {}
#[cfg(test)]
pub unsafe extern "C" fn obs_source_draw(
    _image: *mut GsTexture,
    _x: c_int,
    _y: c_int,
    _cx: u32,
    _cy: u32,
    _flip: bool,
) {
}
#[cfg(test)]
pub unsafe extern "C" fn obs_source_output_audio(
    _source: *mut ObsSource,
    _audio: *const ObsSourceAudio,
) {
}
#[cfg(test)]
pub unsafe extern "C" fn obs_source_update_properties(_source: *mut ObsSource) {}
#[cfg(test)]
pub unsafe extern "C" fn obs_source_get_settings(_source: *mut ObsSource) -> *mut ObsData {
    std::ptr::null_mut()
}
#[cfg(test)]
pub unsafe extern "C" fn obs_source_showing(_source: *mut ObsSource) -> bool {
    true
}
#[cfg(test)]
pub unsafe extern "C" fn obs_source_active(_source: *mut ObsSource) -> bool {
    true
}
#[cfg(test)]
pub unsafe extern "C" fn obs_data_release(_data: *mut ObsData) {}
#[cfg(test)]
pub unsafe extern "C" fn obs_get_base_effect(_effect: c_int) -> *mut GsEffect {
    std::ptr::null_mut()
}
#[cfg(test)]
pub unsafe extern "C" fn obs_enter_graphics() {}
#[cfg(test)]
pub unsafe extern "C" fn obs_leave_graphics() {}
#[cfg(test)]
pub unsafe extern "C" fn gs_get_device_obj() -> *mut c_void {
    std::ptr::null_mut()
}
#[cfg(test)]
pub unsafe extern "C" fn gs_texture_open_shared(_handle: u32) -> *mut GsTexture {
    std::ptr::null_mut()
}
#[cfg(test)]
pub unsafe extern "C" fn gs_texture_create(
    _width: u32,
    _height: u32,
    _color_format: c_int,
    _levels: u32,
    _data: *mut *const u8,
    _flags: u32,
) -> *mut GsTexture {
    std::ptr::null_mut()
}
#[cfg(test)]
pub unsafe extern "C" fn gs_texture_destroy(_tex: *mut GsTexture) {}
#[cfg(test)]
pub unsafe extern "C" fn gs_texture_set_image(
    _tex: *mut GsTexture,
    _data: *const u8,
    _linesize: u32,
    _invert: bool,
) {
}
#[cfg(test)]
pub unsafe extern "C" fn gs_effect_get_param_by_name(
    _effect: *const GsEffect,
    _name: *const c_char,
) -> *mut GsEparam {
    std::ptr::null_mut()
}
#[cfg(test)]
pub unsafe extern "C" fn gs_effect_set_texture(_param: *mut GsEparam, _val: *mut GsTexture) {}
#[cfg(test)]
pub unsafe extern "C" fn gs_effect_loop(_effect: *mut GsEffect, _name: *const c_char) -> bool {
    false
}
#[cfg(test)]
pub unsafe extern "C" fn gs_draw_sprite(
    _tex: *mut GsTexture,
    _flip: u32,
    _width: u32,
    _height: u32,
) {
}
#[cfg(test)]
pub unsafe extern "C" fn obs_properties_create() -> *mut ObsProperties {
    std::ptr::null_mut()
}
#[cfg(test)]
pub unsafe extern "C" fn obs_properties_get(
    _props: *mut ObsProperties,
    _property: *const c_char,
) -> *mut ObsProperty {
    std::ptr::null_mut()
}
#[cfg(test)]
pub unsafe extern "C" fn obs_properties_add_text(
    _props: *mut ObsProperties,
    _name: *const c_char,
    _description: *const c_char,
    _text_type: c_int,
) -> *mut ObsProperty {
    std::ptr::null_mut()
}
#[cfg(test)]
pub unsafe extern "C" fn obs_properties_add_list(
    _props: *mut ObsProperties,
    _name: *const c_char,
    _description: *const c_char,
    _combo_type: c_int,
    _format: c_int,
) -> *mut ObsProperty {
    std::ptr::null_mut()
}
#[cfg(test)]
pub unsafe extern "C" fn obs_properties_add_bool(
    _props: *mut ObsProperties,
    _name: *const c_char,
    _description: *const c_char,
) -> *mut ObsProperty {
    std::ptr::null_mut()
}
#[cfg(test)]
pub unsafe extern "C" fn obs_properties_add_int(
    _props: *mut ObsProperties,
    _name: *const c_char,
    _description: *const c_char,
    _min: c_int,
    _max: c_int,
    _step: c_int,
) -> *mut ObsProperty {
    std::ptr::null_mut()
}
#[cfg(test)]
pub unsafe extern "C" fn obs_properties_add_button2(
    _props: *mut ObsProperties,
    _name: *const c_char,
    _text: *const c_char,
    _callback: ObsPropertyClickedT,
    _priv_data: *mut c_void,
) -> *mut ObsProperty {
    std::ptr::null_mut()
}
#[cfg(test)]
pub unsafe extern "C" fn obs_properties_add_group(
    _props: *mut ObsProperties,
    _name: *const c_char,
    _description: *const c_char,
    _group_type: c_int,
    _group: *mut ObsProperties,
) -> *mut ObsProperty {
    std::ptr::null_mut()
}
#[cfg(test)]
pub unsafe extern "C" fn obs_property_set_modified_callback(
    _p: *mut ObsProperty,
    _modified: ObsPropertyModifiedT,
) {
}
#[cfg(test)]
pub unsafe extern "C" fn obs_property_set_modified_callback2(
    _p: *mut ObsProperty,
    _modified: ObsPropertyModified2T,
    _priv_data: *mut c_void,
) {
}
#[cfg(test)]
pub unsafe extern "C" fn obs_property_set_visible(_p: *mut ObsProperty, _visible: bool) {}
#[cfg(test)]
pub unsafe extern "C" fn obs_property_set_enabled(_p: *mut ObsProperty, _enabled: bool) {}
#[cfg(test)]
pub unsafe extern "C" fn obs_property_set_long_description(
    _p: *mut ObsProperty,
    _long_description: *const c_char,
) {
}
#[cfg(test)]
pub unsafe extern "C" fn obs_property_list_clear(_p: *mut ObsProperty) {}
#[cfg(test)]
pub unsafe extern "C" fn obs_property_list_add_string(
    _p: *mut ObsProperty,
    _name: *const c_char,
    _val: *const c_char,
) -> usize {
    0
}
#[cfg(test)]
pub unsafe extern "C" fn obs_data_get_string(
    _data: *mut ObsData,
    _name: *const c_char,
) -> *const c_char {
    std::ptr::null()
}
#[cfg(test)]
pub unsafe extern "C" fn obs_data_set_string(
    _data: *mut ObsData,
    _name: *const c_char,
    _val: *const c_char,
) {
}
#[cfg(test)]
pub unsafe extern "C" fn obs_data_set_default_string(
    _data: *mut ObsData,
    _name: *const c_char,
    _val: *const c_char,
) {
}
#[cfg(test)]
pub unsafe extern "C" fn obs_data_get_int(_data: *mut ObsData, _name: *const c_char) -> c_longlong {
    0
}
#[cfg(test)]
pub unsafe extern "C" fn obs_data_set_default_int(
    _data: *mut ObsData,
    _name: *const c_char,
    _val: c_longlong,
) {
}
#[cfg(test)]
pub unsafe extern "C" fn obs_data_get_bool(_data: *mut ObsData, _name: *const c_char) -> bool {
    false
}
#[cfg(test)]
pub unsafe extern "C" fn obs_data_set_default_bool(
    _data: *mut ObsData,
    _name: *const c_char,
    _val: bool,
) {
}
#[cfg(test)]
pub unsafe extern "C" fn os_gettime_ns() -> u64 {
    0
}
#[cfg(test)]
pub fn obs_log(_level: c_int, _msg: &str) {}

#[cfg(not(test))]
pub fn obs_log(level: c_int, msg: &str) {
    let sanitized = msg.replace('%', "%%");
    if let Ok(cmsg) = CString::new(format!("[alert-engine-host] {sanitized}")) {
        unsafe {
            blog(level, c"%s".as_ptr(), cmsg.as_ptr());
        }
    }
}
