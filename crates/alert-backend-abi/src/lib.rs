use serde::{Deserialize, Serialize};
use std::ffi::{c_char, c_void, CStr};

pub const ALERT_BACKEND_ABI_VERSION: u32 = 2;

pub const ALERT_OK: i32 = 0;
pub const ALERT_ERR_INVALID_ARG: i32 = -1;
pub const ALERT_ERR_INIT_FAILED: i32 = -2;
pub const ALERT_ERR_NOT_READY: i32 = -3;
pub const ALERT_ERR_MEDIA_LOAD: i32 = -4;
pub const ALERT_ERR_UNSUPPORTED: i32 = -5;
pub const ALERT_ERR_RUNTIME_MISSING: i32 = -6;

pub const ALERT_CAP_D3D11_SHARED_TEXTURE: u32 = 1 << 0;
pub const ALERT_CAP_PREMULTIPLIED_ALPHA: u32 = 1 << 1;
pub const ALERT_CAP_HW_DECODE_D3D11VA: u32 = 1 << 2;
pub const ALERT_CAP_PCM_AUDIO_PULL: u32 = 1 << 3;
pub const ALERT_CAP_INTERNAL_AUDIO_OUT: u32 = 1 << 4;
pub const ALERT_CAP_NATIVE_TEXT_OVERLAY: u32 = 1 << 5;
pub const ALERT_CAP_CPU_FALLBACK: u32 = 1 << 6;
pub const ALERT_CAP_WEB_URL_NATIVE: u32 = 1 << 7;

/// Standardized capability metadata reported by every modular player backend.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct AlertBackendCapabilities {
    pub id: [u8; 64],
    pub display_name: [u8; 128],
    pub version: [u8; 32],
    pub supported_codecs: [u8; 256],
    pub flags: u32,
    pub hw_accel_active: bool,
    pub runtime_available: bool,
    pub _reserved: [u8; 2],
    pub status_message: [u8; 256],
}

impl Default for AlertBackendCapabilities {
    fn default() -> Self {
        Self {
            id: [0; 64],
            display_name: [0; 128],
            version: [0; 32],
            supported_codecs: [0; 256],
            flags: 0,
            hw_accel_active: false,
            runtime_available: false,
            _reserved: [0; 2],
            status_message: [0; 256],
        }
    }
}

/// C-ABI vtable returned by `create_alert_backend()`.
#[repr(C)]
pub struct AlertBackendVTable {
    pub abi_version: u32,
    pub struct_size: u32,
    pub instance: *mut c_void,

    pub init: extern "C" fn(
        inst: *mut c_void,
        d3d11_device_ptr: *mut c_void,
        width: u32,
        height: u32,
        target_fps: u32,
    ) -> i32,
    pub play: extern "C" fn(
        inst: *mut c_void,
        media_path_utf8: *const c_char,
        overlay_json_utf8: *const c_char,
        loop_playback: bool,
    ) -> i32,
    pub stop: extern "C" fn(inst: *mut c_void) -> i32,
    pub clear: extern "C" fn(inst: *mut c_void) -> i32,
    pub set_volume: extern "C" fn(inst: *mut c_void, volume: f32) -> i32,
    pub tick: extern "C" fn(inst: *mut c_void, delta_ns: u64) -> i32,
    pub get_shared_texture_handle: extern "C" fn(inst: *mut c_void) -> u64,
    pub get_frame_rgba_fallback: extern "C" fn(
        inst: *mut c_void,
        out_ptr: *mut *const u8,
        out_width: *mut u32,
        out_height: *mut u32,
        out_stride: *mut u32,
    ) -> i32,
    pub pull_audio_pcm: extern "C" fn(
        inst: *mut c_void,
        out_interleaved_f32: *mut f32,
        max_frames: u32,
        out_sample_rate: *mut u32,
        out_channels: *mut u32,
    ) -> u32,
    pub get_capabilities:
        extern "C" fn(inst: *mut c_void, out_caps: *mut AlertBackendCapabilities) -> i32,
    pub is_playing: extern "C" fn(inst: *mut c_void) -> bool,
    pub set_filter_json:
        extern "C" fn(inst: *mut c_void, filter_json_utf8: *const c_char) -> i32,
    pub poll_captured_alert:
        extern "C" fn(inst: *mut c_void, out_json_utf8: *mut u8, max_len: u32) -> i32,
    pub destroy: extern "C" fn(inst: *mut c_void),
}

pub type CreateAlertBackendFn = unsafe extern "C" fn() -> *mut AlertBackendVTable;
pub type DestroyAlertBackendVTableFn = unsafe extern "C" fn(*mut AlertBackendVTable);

/// Dynamic overlay payload passed to backends as JSON.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct OverlaySpec {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub font: Option<String>,
    #[serde(default)]
    pub accent_color: Option<String>,
}

impl OverlaySpec {
    pub fn effective_message(&self) -> Option<&str> {
        self.message.as_deref().or(self.text.as_deref())
    }
}

/// Copies UTF-8 text into a fixed-size NUL-terminated C byte buffer, truncating safely at UTF-8 boundaries.
pub fn write_c_buf(dst: &mut [u8], value: &str) {
    dst.fill(0);
    if dst.is_empty() {
        return;
    }
    let max_len = dst.len() - 1;
    let bytes = value.as_bytes();
    let mut end = bytes.len().min(max_len);
    while end > 0 && !value.is_char_boundary(end) {
        end -= 1;
    }
    dst[..end].copy_from_slice(&bytes[..end]);
    dst[end] = 0;
}

/// Reads a NUL-terminated UTF-8 string from a fixed-size C byte buffer.
pub fn read_c_buf(src: &[u8]) -> String {
    let nul = src.iter().position(|&b| b == 0).unwrap_or(src.len());
    String::from_utf8_lossy(&src[..nul]).into_owned()
}

/// Converts a nullable `*const c_char` into an optional `String`.
///
/// # Safety
/// `ptr` must be either null or point to a valid NUL-terminated C string.
pub unsafe fn c_str_to_string(ptr: *const c_char) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    let cstr = CStr::from_ptr(ptr);
    Some(cstr.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{align_of, size_of};

    #[test]
    fn abi_layout_invariants() {
        assert_eq!(ALERT_BACKEND_ABI_VERSION, 2);
        assert_eq!(
            size_of::<AlertBackendCapabilities>(),
            64 + 128 + 32 + 256 + 4 + 1 + 1 + 2 + 256
        );
        assert_eq!(align_of::<AlertBackendCapabilities>(), 4);
        assert!(size_of::<AlertBackendVTable>() > 0);
    }

    #[test]
    fn c_buf_roundtrip_and_utf8_truncation() {
        let mut buf = [0u8; 8];
        write_c_buf(&mut buf, "hello world");
        assert_eq!(read_c_buf(&buf), "hello w");

        let mut utf8_buf = [0u8; 6];
        write_c_buf(&mut utf8_buf, "ab😀cd");
        // 'ab' = 2 bytes, '😀' = 4 bytes -> max_len 5 cannot fit '😀', must truncate to "ab"
        assert_eq!(read_c_buf(&utf8_buf), "ab");
    }

    #[test]
    fn overlay_spec_deserialize_defaults() {
        let json = r##"{"username":"Viewer99","text":"just followed!","accent_color":"#00FFAA"}"##;
        let parsed: OverlaySpec = serde_json::from_str(json).unwrap();
        assert_eq!(parsed.username.as_deref(), Some("Viewer99"));
        assert_eq!(parsed.effective_message(), Some("just followed!"));
        assert_eq!(parsed.accent_color.as_deref(), Some("#00FFAA"));
        assert!(parsed.title.is_none());
    }
}
