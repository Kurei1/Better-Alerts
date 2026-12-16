pub mod d3d11_surface;
pub mod media_cache;
pub mod webview_worker;

use alert_backend_abi::{
    c_str_to_string, write_c_buf, AlertBackendCapabilities, AlertBackendVTable,
    ALERT_BACKEND_ABI_VERSION, ALERT_CAP_D3D11_SHARED_TEXTURE, ALERT_CAP_HW_DECODE_D3D11VA,
    ALERT_CAP_INTERNAL_AUDIO_OUT, ALERT_CAP_PREMULTIPLIED_ALPHA, ALERT_CAP_WEB_URL_NATIVE,
    ALERT_ERR_INIT_FAILED, ALERT_ERR_INVALID_ARG, ALERT_ERR_NOT_READY, ALERT_OK,
};
use d3d11_surface::D3d11SharedSurface;
use std::ffi::{c_char, c_void};
use std::mem::size_of;
use std::sync::Arc;
use webview_worker::{WebViewWorker, WorkerCommand};

struct WebView2Backend {
    surface: Option<Arc<D3d11SharedSurface>>,
    worker: Option<WebViewWorker>,
    init_error: Option<String>,
}

impl WebView2Backend {
    fn new() -> Self {
        Self {
            surface: None,
            worker: None,
            init_error: None,
        }
    }
}

extern "C" fn abi_init(
    inst: *mut c_void,
    d3d11_device_ptr: *mut c_void,
    width: u32,
    height: u32,
    _target_fps: u32,
) -> i32 {
    if inst.is_null() || width == 0 || height == 0 {
        return ALERT_ERR_INVALID_ARG;
    }
    let state = unsafe { &mut *(inst as *mut WebView2Backend) };
    state.worker = None;
    state.surface = None;

    let surf = match unsafe { D3d11SharedSurface::new(d3d11_device_ptr, width, height) } {
        Ok(s) => Arc::new(s),
        Err(e) => {
            state.init_error = Some(format!("D3D11 init failed: {e}"));
            return ALERT_ERR_INIT_FAILED;
        }
    };
    surf.clear_transparent();

    match WebViewWorker::start(Arc::clone(&surf), width, height) {
        Ok(worker) => {
            state.surface = Some(surf);
            state.worker = Some(worker);
            state.init_error = None;
            ALERT_OK
        }
        Err(e) => {
            state.init_error = Some(e);
            ALERT_ERR_INIT_FAILED
        }
    }
}

extern "C" fn abi_play(
    inst: *mut c_void,
    media_path_utf8: *const c_char,
    _overlay_json_utf8: *const c_char,
    _loop_playback: bool,
) -> i32 {
    if inst.is_null() {
        return ALERT_ERR_INVALID_ARG;
    }
    let state = unsafe { &mut *(inst as *mut WebView2Backend) };
    let Some(ref worker) = state.worker else {
        return ALERT_ERR_NOT_READY;
    };
    let url = unsafe { c_str_to_string(media_path_utf8) }.unwrap_or_default();
    worker.send(WorkerCommand::Navigate(url));
    ALERT_OK
}

extern "C" fn abi_stop(inst: *mut c_void) -> i32 {
    if inst.is_null() {
        return ALERT_ERR_INVALID_ARG;
    }
    let state = unsafe { &mut *(inst as *mut WebView2Backend) };
    if let Some(ref worker) = state.worker {
        worker.send(WorkerCommand::Stop);
    }
    ALERT_OK
}

extern "C" fn abi_clear(inst: *mut c_void) -> i32 {
    abi_stop(inst)
}

extern "C" fn abi_set_volume(inst: *mut c_void, volume: f32) -> i32 {
    if inst.is_null() {
        return ALERT_ERR_INVALID_ARG;
    }
    let state = unsafe { &mut *(inst as *mut WebView2Backend) };
    if let Some(ref worker) = state.worker {
        worker.send(WorkerCommand::SetMuted(volume <= 0.01));
    }
    ALERT_OK
}

extern "C" fn abi_tick(_inst: *mut c_void, _delta_ns: u64) -> i32 {
    ALERT_OK
}

extern "C" fn abi_get_shared_texture_handle(inst: *mut c_void) -> u64 {
    if inst.is_null() {
        return 0;
    }
    let state = unsafe { &*(inst as *const WebView2Backend) };
    state
        .surface
        .as_ref()
        .map(|s| s.shared_handle())
        .unwrap_or(0)
}

extern "C" fn abi_get_frame_rgba_fallback(
    _inst: *mut c_void,
    _out_ptr: *mut *const u8,
    _out_width: *mut u32,
    _out_height: *mut u32,
    _out_stride: *mut u32,
) -> i32 {
    ALERT_ERR_NOT_READY
}

extern "C" fn abi_pull_audio_pcm(
    _inst: *mut c_void,
    _out_interleaved_f32: *mut f32,
    _max_frames: u32,
    _out_sample_rate: *mut u32,
    _out_channels: *mut u32,
) -> u32 {
    0
}

extern "C" fn abi_get_capabilities(
    inst: *mut c_void,
    out_caps: *mut AlertBackendCapabilities,
) -> i32 {
    if out_caps.is_null() {
        return ALERT_ERR_INVALID_ARG;
    }
    let mut caps = AlertBackendCapabilities::default();
    write_c_buf(&mut caps.id, "webview2-gpu");
    write_c_buf(&mut caps.display_name, "Edge WebView2 GPU (100% Web Fidelity)");
    write_c_buf(&mut caps.version, env!("CARGO_PKG_VERSION"));
    write_c_buf(&mut caps.supported_codecs, "html5,css3,webgl,vp9-alpha,h264,hevc,tts");

    let (ready, status) = if !inst.is_null() {
        let state = unsafe { &*(inst as *const WebView2Backend) };
        if let Some(ref err) = state.init_error {
            (false, err.clone())
        } else if let Some(ref w) = state.worker {
            if let Some(werr) = w.last_error() {
                (false, werr)
            } else {
                (true, "Ready (Edge WebView2 + DirectComposition + WGC Zero-Copy)".to_string())
            }
        } else {
            (true, "Not initialized".to_string())
        }
    } else {
        (true, "Edge WebView2 GPU ready".to_string())
    };

    caps.flags = ALERT_CAP_D3D11_SHARED_TEXTURE
        | ALERT_CAP_PREMULTIPLIED_ALPHA
        | ALERT_CAP_HW_DECODE_D3D11VA
        | ALERT_CAP_INTERNAL_AUDIO_OUT
        | ALERT_CAP_WEB_URL_NATIVE;
    caps.hw_accel_active = ready;
    caps.runtime_available = ready;
    write_c_buf(&mut caps.status_message, &status);

    unsafe {
        *out_caps = caps;
    }
    ALERT_OK
}

extern "C" fn abi_is_playing(inst: *mut c_void) -> bool {
    if inst.is_null() {
        return false;
    }
    let state = unsafe { &*(inst as *const WebView2Backend) };
    state.worker.as_ref().is_some_and(|w| w.is_playing())
}

extern "C" fn abi_set_filter_json(inst: *mut c_void, filter_json_utf8: *const c_char) -> i32 {
    if inst.is_null() {
        return ALERT_ERR_INVALID_ARG;
    }
    let state = unsafe { &*(inst as *const WebView2Backend) };
    let Some(ref worker) = state.worker else {
        return ALERT_ERR_NOT_READY;
    };
    let json = unsafe { c_str_to_string(filter_json_utf8) }.unwrap_or_default();
    worker.send(WorkerCommand::SetFilterJson(json));
    ALERT_OK
}

extern "C" fn abi_poll_captured_alert(
    inst: *mut c_void,
    out_json_utf8: *mut u8,
    max_len: u32,
) -> i32 {
    if inst.is_null() || out_json_utf8.is_null() || max_len == 0 {
        return 0;
    }
    let state = unsafe { &*(inst as *const WebView2Backend) };
    let Some(ref worker) = state.worker else {
        return 0;
    };
    let Some(msg) = worker.poll_captured_alert() else {
        return 0;
    };
    let bytes = msg.as_bytes();
    let max_copy = (max_len as usize).saturating_sub(1);
    let mut copy_len = bytes.len().min(max_copy);
    while copy_len > 0 && !msg.is_char_boundary(copy_len) {
        copy_len -= 1;
    }
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), out_json_utf8, copy_len);
        *out_json_utf8.add(copy_len) = 0;
    }
    copy_len as i32
}

extern "C" fn abi_destroy(inst: *mut c_void) {
    if !inst.is_null() {
        unsafe {
            drop(Box::from_raw(inst as *mut WebView2Backend));
        }
    }
}

#[no_mangle]
pub extern "C" fn create_alert_backend() -> *mut AlertBackendVTable {
    let instance = Box::into_raw(Box::new(WebView2Backend::new())) as *mut c_void;
    let vtable = AlertBackendVTable {
        abi_version: ALERT_BACKEND_ABI_VERSION,
        struct_size: size_of::<AlertBackendVTable>() as u32,
        instance,
        init: abi_init,
        play: abi_play,
        stop: abi_stop,
        clear: abi_clear,
        set_volume: abi_set_volume,
        tick: abi_tick,
        get_shared_texture_handle: abi_get_shared_texture_handle,
        get_frame_rgba_fallback: abi_get_frame_rgba_fallback,
        pull_audio_pcm: abi_pull_audio_pcm,
        get_capabilities: abi_get_capabilities,
        is_playing: abi_is_playing,
        set_filter_json: abi_set_filter_json,
        poll_captured_alert: abi_poll_captured_alert,
        destroy: abi_destroy,
    };
    Box::into_raw(Box::new(vtable))
}

#[no_mangle]
pub extern "C" fn destroy_alert_backend_vtable(vtable: *mut AlertBackendVTable) {
    if !vtable.is_null() {
        unsafe {
            drop(Box::from_raw(vtable));
        }
    }
}
