pub mod ass_overlay;
pub mod d3d11_surface;
pub mod mpv_ffi;

use alert_backend_abi::{
    c_str_to_string, write_c_buf, AlertBackendCapabilities, AlertBackendVTable, OverlaySpec,
    ALERT_BACKEND_ABI_VERSION, ALERT_CAP_CPU_FALLBACK, ALERT_CAP_D3D11_SHARED_TEXTURE,
    ALERT_CAP_HW_DECODE_D3D11VA, ALERT_CAP_INTERNAL_AUDIO_OUT, ALERT_CAP_NATIVE_TEXT_OVERLAY,
    ALERT_CAP_PREMULTIPLIED_ALPHA, ALERT_ERR_INIT_FAILED, ALERT_ERR_INVALID_ARG,
    ALERT_ERR_MEDIA_LOAD, ALERT_ERR_NOT_READY, ALERT_ERR_RUNTIME_MISSING, ALERT_OK,
};
use ass_overlay::write_temp_ass_file;
use d3d11_surface::D3d11SharedSurface;
use mpv_ffi::{
    LibMpvApi, MpvHandle, MpvRenderContext, MpvRenderParam, MPV_EVENT_END_FILE,
    MPV_EVENT_FILE_LOADED, MPV_EVENT_IDLE, MPV_EVENT_NONE, MPV_EVENT_START_FILE,
    MPV_RENDER_PARAM_API_TYPE, MPV_RENDER_PARAM_INVALID, MPV_RENDER_PARAM_SW_FORMAT,
    MPV_RENDER_PARAM_SW_POINTER, MPV_RENDER_PARAM_SW_SIZE, MPV_RENDER_PARAM_SW_STRIDE,
    MPV_RENDER_UPDATE_FRAME,
};
use std::ffi::{c_char, c_int, c_void};
use std::fs;
use std::mem::size_of;
use std::path::PathBuf;

struct MpvProBackend {
    api: Option<LibMpvApi>,
    mpv: *mut MpvHandle,
    render_ctx: *mut MpvRenderContext,
    surface: Option<D3d11SharedSurface>,
    rgba_straight: Vec<u8>,
    rgba_premul: Vec<u8>,
    width: u32,
    height: u32,
    playing: bool,
    runtime_error: Option<String>,
    temp_ass_path: Option<PathBuf>,
    pending_ass_attach: bool,
}

impl MpvProBackend {
    fn new() -> Self {
        Self {
            api: None,
            mpv: std::ptr::null_mut(),
            render_ctx: std::ptr::null_mut(),
            surface: None,
            rgba_straight: Vec::new(),
            rgba_premul: Vec::new(),
            width: 0,
            height: 0,
            playing: false,
            runtime_error: None,
            temp_ass_path: None,
            pending_ass_attach: false,
        }
    }

    fn cleanup_temp_ass(&mut self) {
        if let Some(p) = self.temp_ass_path.take() {
            let _ = fs::remove_file(p);
        }
    }

    fn clear_buffers_and_upload(&mut self) {
        self.rgba_straight.fill(0);
        self.rgba_premul.fill(0);
        if let Some(ref surf) = self.surface {
            surf.upload_rgba(&self.rgba_premul, self.width * 4);
        }
    }

    fn shutdown_mpv(&mut self) {
        if let Some(ref api) = self.api {
            unsafe {
                if !self.render_ctx.is_null() {
                    (api.mpv_render_context_free)(self.render_ctx);
                    self.render_ctx = std::ptr::null_mut();
                }
                if !self.mpv.is_null() {
                    (api.mpv_terminate_destroy)(self.mpv);
                    self.mpv = std::ptr::null_mut();
                }
            }
        }
        self.cleanup_temp_ass();
    }
}

impl Drop for MpvProBackend {
    fn drop(&mut self) {
        self.shutdown_mpv();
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
    let state = unsafe { &mut *(inst as *mut MpvProBackend) };
    state.shutdown_mpv();

    state.width = width;
    state.height = height;
    let buf_len = (width as usize) * (height as usize) * 4;
    state.rgba_straight = vec![0; buf_len];
    state.rgba_premul = vec![0; buf_len];

    state.surface = unsafe { D3d11SharedSurface::new(d3d11_device_ptr, width, height).ok() };
    state.clear_buffers_and_upload();

    let api = match LibMpvApi::try_load() {
        Ok(api) => api,
        Err(err) => {
            state.api = None;
            state.runtime_error = Some(format!(
                "libmpv-2.dll not found ({err}). Place libmpv-2.dll in backend folder or install via Backend Manager."
            ));
            // Allow graceful capability inspection even when libmpv-2.dll is missing.
            return ALERT_OK;
        }
    };

    unsafe {
        let mpv = (api.mpv_create)();
        if mpv.is_null() {
            state.runtime_error = Some("mpv_create() returned null".to_string());
            return ALERT_ERR_INIT_FAILED;
        }

        let _ = api.set_option(mpv, "vo", "libmpv");
        let _ = api.set_option(mpv, "hwdec", "auto-copy");
        let _ = api.set_option(mpv, "alpha", "yes");
        let _ = api.set_option(mpv, "idle", "yes");
        let _ = api.set_option(mpv, "keep-open", "no");
        let _ = api.set_option(mpv, "osd-level", "0");
        let _ = api.set_option(mpv, "ao", "wasapi");
        let _ = api.set_option(mpv, "sub-auto", "no");
        let _ = api.set_option(mpv, "sub-visibility", "yes");
        let _ = api.set_option(mpv, "sub-use-margins", "no");

        if (api.mpv_initialize)(mpv) < 0 {
            (api.mpv_terminate_destroy)(mpv);
            state.runtime_error = Some("mpv_initialize() failed".to_string());
            return ALERT_ERR_INIT_FAILED;
        }

        let api_type = c"sw";
        let mut params = [
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_API_TYPE,
                data: api_type.as_ptr() as *mut c_void,
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_INVALID,
                data: std::ptr::null_mut(),
            },
        ];

        let mut render_ctx: *mut MpvRenderContext = std::ptr::null_mut();
        if (api.mpv_render_context_create)(&mut render_ctx, mpv, params.as_mut_ptr()) < 0
            || render_ctx.is_null()
        {
            (api.mpv_terminate_destroy)(mpv);
            state.runtime_error = Some("mpv_render_context_create(sw) failed".to_string());
            return ALERT_ERR_INIT_FAILED;
        }

        state.mpv = mpv;
        state.render_ctx = render_ctx;
        state.api = Some(api);
        state.runtime_error = None;
    }

    ALERT_OK
}

extern "C" fn abi_play(
    inst: *mut c_void,
    media_path_utf8: *const c_char,
    overlay_json_utf8: *const c_char,
    loop_playback: bool,
) -> i32 {
    if inst.is_null() {
        return ALERT_ERR_INVALID_ARG;
    }
    let state = unsafe { &mut *(inst as *mut MpvProBackend) };
    if state.api.is_none() || state.mpv.is_null() {
        return ALERT_ERR_RUNTIME_MISSING;
    }

    let media_path = unsafe { c_str_to_string(media_path_utf8) }.unwrap_or_default();
    if media_path.trim().is_empty() {
        return ALERT_ERR_MEDIA_LOAD;
    }

    state.cleanup_temp_ass();
    let overlay = unsafe { c_str_to_string(overlay_json_utf8) }
        .and_then(|s| serde_json::from_str::<OverlaySpec>(&s).ok())
        .unwrap_or_default();
    state.temp_ass_path = write_temp_ass_file(&overlay, state.width, state.height);
    state.pending_ass_attach = state.temp_ass_path.is_some();

    let Some(ref api) = state.api else {
        return ALERT_ERR_RUNTIME_MISSING;
    };

    unsafe {
        let _ = api.set_property(
            state.mpv,
            "loop-file",
            if loop_playback { "inf" } else { "no" },
        );
        let rc = api.command(state.mpv, &["loadfile", &media_path, "replace"]);
        if rc < 0 {
            state.pending_ass_attach = false;
            return ALERT_ERR_MEDIA_LOAD;
        }
    }

    state.playing = true;
    ALERT_OK
}

extern "C" fn abi_stop(inst: *mut c_void) -> i32 {
    if inst.is_null() {
        return ALERT_ERR_INVALID_ARG;
    }
    let state = unsafe { &mut *(inst as *mut MpvProBackend) };
    if let Some(ref api) = state.api {
        if !state.mpv.is_null() {
            unsafe {
                let _ = api.command(state.mpv, &["stop"]);
            }
        }
    }
    state.playing = false;
    state.pending_ass_attach = false;
    state.cleanup_temp_ass();
    state.clear_buffers_and_upload();
    ALERT_OK
}

extern "C" fn abi_clear(inst: *mut c_void) -> i32 {
    abi_stop(inst)
}

extern "C" fn abi_set_volume(inst: *mut c_void, volume: f32) -> i32 {
    if inst.is_null() {
        return ALERT_ERR_INVALID_ARG;
    }
    let state = unsafe { &mut *(inst as *mut MpvProBackend) };
    if let Some(ref api) = state.api {
        if !state.mpv.is_null() {
            let pct = format!("{:.1}", (volume.clamp(0.0, 1.0) * 100.0));
            unsafe {
                let _ = api.set_property(state.mpv, "volume", &pct);
            }
        }
    }
    ALERT_OK
}

extern "C" fn abi_tick(inst: *mut c_void, _delta_ns: u64) -> i32 {
    if inst.is_null() {
        return ALERT_ERR_INVALID_ARG;
    }
    let state = unsafe { &mut *(inst as *mut MpvProBackend) };
    let Some(ref api) = state.api else {
        return ALERT_OK;
    };
    if state.mpv.is_null() || state.render_ctx.is_null() {
        return ALERT_OK;
    }

    let mut ended = false;
    let mut loaded = false;
    unsafe {
        loop {
            let ev = (api.mpv_wait_event)(state.mpv, 0.0);
            if ev.is_null() {
                break;
            }
            let event_id = (*ev).event_id;
            if event_id == MPV_EVENT_NONE {
                break;
            } else if event_id == MPV_EVENT_START_FILE {
                state.playing = true;
            } else if event_id == MPV_EVENT_FILE_LOADED {
                loaded = true;
            } else if event_id == MPV_EVENT_END_FILE || event_id == MPV_EVENT_IDLE {
                ended = true;
            }
        }
    }

    if loaded && state.pending_ass_attach {
        state.pending_ass_attach = false;
        if let Some(ref ass_path) = state.temp_ass_path {
            let ass_str = ass_path.to_string_lossy();
            unsafe {
                let _ = api.command(state.mpv, &["sub-add", ass_str.as_ref(), "select"]);
            }
        }
    }

    if ended && state.playing {
        state.playing = false;
        state.cleanup_temp_ass();
        state.clear_buffers_and_upload();
        return ALERT_OK;
    }

    if !state.playing {
        return ALERT_OK;
    }

    let flags = unsafe { (api.mpv_render_context_update)(state.render_ctx) };
    if (flags & MPV_RENDER_UPDATE_FRAME) != 0 {
        let mut size = [state.width as c_int, state.height as c_int];
        let fmt = c"rgba";
        let mut stride: usize = (state.width as usize) * 4;
        let ptr = state.rgba_straight.as_mut_ptr() as *mut c_void;

        let mut params = [
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_SW_SIZE,
                data: size.as_mut_ptr() as *mut c_void,
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_SW_FORMAT,
                data: fmt.as_ptr() as *mut c_void,
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_SW_STRIDE,
                data: (&mut stride as *mut usize) as *mut c_void,
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_SW_POINTER,
                data: ptr,
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_INVALID,
                data: std::ptr::null_mut(),
            },
        ];

        let rc = unsafe { (api.mpv_render_context_render)(state.render_ctx, params.as_mut_ptr()) };
        if rc >= 0 {
            premultiply_rgba(&state.rgba_straight, &mut state.rgba_premul);
            if let Some(ref surf) = state.surface {
                surf.upload_rgba(&state.rgba_premul, state.width * 4);
            }
        }
    }

    ALERT_OK
}

fn premultiply_rgba(src: &[u8], dst: &mut [u8]) {
    for (s, d) in src.chunks_exact(4).zip(dst.chunks_exact_mut(4)) {
        let a = s[3] as u16;
        if a == 255 {
            d.copy_from_slice(s);
        } else if a == 0 {
            d.fill(0);
        } else {
            d[0] = ((s[0] as u16 * a + 127) / 255) as u8;
            d[1] = ((s[1] as u16 * a + 127) / 255) as u8;
            d[2] = ((s[2] as u16 * a + 127) / 255) as u8;
            d[3] = a as u8;
        }
    }
}

extern "C" fn abi_get_shared_texture_handle(inst: *mut c_void) -> u64 {
    if inst.is_null() {
        return 0;
    }
    let state = unsafe { &*(inst as *const MpvProBackend) };
    state
        .surface
        .as_ref()
        .map(|s| s.shared_handle())
        .unwrap_or(0)
}

extern "C" fn abi_get_frame_rgba_fallback(
    inst: *mut c_void,
    out_ptr: *mut *const u8,
    out_width: *mut u32,
    out_height: *mut u32,
    out_stride: *mut u32,
) -> i32 {
    if inst.is_null() || out_ptr.is_null() {
        return ALERT_ERR_INVALID_ARG;
    }
    let state = unsafe { &*(inst as *const MpvProBackend) };
    if state.rgba_premul.is_empty() {
        return ALERT_ERR_NOT_READY;
    }
    unsafe {
        *out_ptr = state.rgba_premul.as_ptr();
        if !out_width.is_null() {
            *out_width = state.width;
        }
        if !out_height.is_null() {
            *out_height = state.height;
        }
        if !out_stride.is_null() {
            *out_stride = state.width * 4;
        }
    }
    ALERT_OK
}

extern "C" fn abi_pull_audio_pcm(
    _inst: *mut c_void,
    _out_interleaved_f32: *mut f32,
    _max_frames: u32,
    _out_sample_rate: *mut u32,
    _out_channels: *mut u32,
) -> u32 {
    // libmpv plays audio via its internal WASAPI output (`ao=wasapi`).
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
    write_c_buf(&mut caps.id, "mpv-pro");
    write_c_buf(&mut caps.display_name, "libmpv Pro Engine (D3D11 + ASS)");
    write_c_buf(&mut caps.version, "0.1.0");
    write_c_buf(&mut caps.supported_codecs, "vp9-alpha,prores4444,h264,hevc,ass,gif,webp");

    let (runtime_ok, has_d3d11, status) = if !inst.is_null() {
        let state = unsafe { &*(inst as *const MpvProBackend) };
        let rt = state.api.is_some();
        let d3d = state.surface.is_some();
        let msg = if let Some(ref e) = state.runtime_error {
            e.clone()
        } else if rt {
            "Ready (libmpv + hwdec=auto-copy + ASS overlays)".to_string()
        } else {
            "Not initialized".to_string()
        };
        (rt, d3d, msg)
    } else {
        let rt = LibMpvApi::try_load().is_ok();
        (
            rt,
            true,
            if rt {
                "libmpv-2.dll available".to_string()
            } else {
                "libmpv-2.dll not found".to_string()
            },
        )
    };

    caps.flags = ALERT_CAP_PREMULTIPLIED_ALPHA
        | ALERT_CAP_HW_DECODE_D3D11VA
        | ALERT_CAP_INTERNAL_AUDIO_OUT
        | ALERT_CAP_NATIVE_TEXT_OVERLAY
        | ALERT_CAP_CPU_FALLBACK
        | if has_d3d11 {
            ALERT_CAP_D3D11_SHARED_TEXTURE
        } else {
            0
        };
    caps.hw_accel_active = runtime_ok && has_d3d11;
    caps.runtime_available = runtime_ok;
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
    let state = unsafe { &*(inst as *const MpvProBackend) };
    state.playing
}

extern "C" fn abi_destroy(inst: *mut c_void) {
    if !inst.is_null() {
        unsafe {
            drop(Box::from_raw(inst as *mut MpvProBackend));
        }
    }
}

#[no_mangle]
pub extern "C" fn create_alert_backend() -> *mut AlertBackendVTable {
    let instance = Box::into_raw(Box::new(MpvProBackend::new())) as *mut c_void;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn premultiply_alpha_scales_rgb_channels() {
        let src = [200, 100, 50, 128, 255, 255, 255, 0, 10, 20, 30, 255];
        let mut dst = [0u8; 12];
        premultiply_rgba(&src, &mut dst);
        assert_eq!(&dst[4..8], &[0, 0, 0, 0]);
        assert_eq!(&dst[8..12], &[10, 20, 30, 255]);
        assert!((dst[0] as i32 - 100).abs() <= 1);
        assert!((dst[1] as i32 - 50).abs() <= 1);
    }
}
