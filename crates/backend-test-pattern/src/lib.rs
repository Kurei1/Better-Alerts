pub mod d3d11_surface;
pub mod renderer;

use alert_backend_abi::{
    c_str_to_string, write_c_buf, AlertBackendCapabilities, AlertBackendVTable, OverlaySpec,
    ALERT_BACKEND_ABI_VERSION, ALERT_CAP_CPU_FALLBACK, ALERT_CAP_D3D11_SHARED_TEXTURE,
    ALERT_CAP_NATIVE_TEXT_OVERLAY, ALERT_CAP_PCM_AUDIO_PULL, ALERT_CAP_PREMULTIPLIED_ALPHA,
    ALERT_ERR_INIT_FAILED, ALERT_ERR_INVALID_ARG, ALERT_ERR_NOT_READY, ALERT_OK,
};
use d3d11_surface::D3d11SharedSurface;
use renderer::{TestPatternRenderer, AUDIO_CHANNELS, AUDIO_SAMPLE_RATE};
use std::ffi::{c_char, c_void};
use std::mem::size_of;

struct TestPatternBackend {
    surface: Option<D3d11SharedSurface>,
    renderer: Option<TestPatternRenderer>,
    init_error: Option<String>,
}

impl TestPatternBackend {
    fn new() -> Self {
        Self {
            surface: None,
            renderer: None,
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
    let state = unsafe { &mut *(inst as *mut TestPatternBackend) };
    state.renderer = Some(TestPatternRenderer::new(width, height));

    match unsafe { D3d11SharedSurface::new(d3d11_device_ptr, width, height) } {
        Ok(surf) => {
            if let Some(ref ren) = state.renderer {
                surf.upload_rgba(&ren.rgba, width * 4);
            }
            state.surface = Some(surf);
            state.init_error = None;
            ALERT_OK
        }
        Err(err) => {
            state.surface = None;
            state.init_error = Some(format!("D3D11 init failed (CPU fallback ready): {err}"));
            // Still usable via CPU fallback if D3D11 shared surface creation failed.
            if state.renderer.is_some() {
                ALERT_OK
            } else {
                ALERT_ERR_INIT_FAILED
            }
        }
    }
}

extern "C" fn abi_play(
    inst: *mut c_void,
    _media_path_utf8: *const c_char,
    overlay_json_utf8: *const c_char,
    loop_playback: bool,
) -> i32 {
    if inst.is_null() {
        return ALERT_ERR_INVALID_ARG;
    }
    let state = unsafe { &mut *(inst as *mut TestPatternBackend) };
    let Some(ref mut ren) = state.renderer else {
        return ALERT_ERR_NOT_READY;
    };

    let overlay = unsafe { c_str_to_string(overlay_json_utf8) }
        .and_then(|s| {
            if s.trim().is_empty() {
                None
            } else {
                serde_json::from_str::<OverlaySpec>(&s).ok()
            }
        })
        .unwrap_or_default();

    ren.start(overlay, loop_playback);
    if let Some(ref surf) = state.surface {
        surf.upload_rgba(&ren.rgba, ren.width * 4);
    }
    ALERT_OK
}

extern "C" fn abi_stop(inst: *mut c_void) -> i32 {
    if inst.is_null() {
        return ALERT_ERR_INVALID_ARG;
    }
    let state = unsafe { &mut *(inst as *mut TestPatternBackend) };
    if let Some(ref mut ren) = state.renderer {
        ren.stop();
        if let Some(ref surf) = state.surface {
            surf.upload_rgba(&ren.rgba, ren.width * 4);
        }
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
    let state = unsafe { &mut *(inst as *mut TestPatternBackend) };
    if let Some(ref mut ren) = state.renderer {
        ren.volume = volume.clamp(0.0, 1.0);
    }
    ALERT_OK
}

extern "C" fn abi_tick(inst: *mut c_void, delta_ns: u64) -> i32 {
    if inst.is_null() {
        return ALERT_ERR_INVALID_ARG;
    }
    let state = unsafe { &mut *(inst as *mut TestPatternBackend) };
    if let Some(ref mut ren) = state.renderer {
        if ren.tick(delta_ns) {
            if let Some(ref surf) = state.surface {
                surf.upload_rgba(&ren.rgba, ren.width * 4);
            }
        }
    }
    ALERT_OK
}

extern "C" fn abi_get_shared_texture_handle(inst: *mut c_void) -> u64 {
    if inst.is_null() {
        return 0;
    }
    let state = unsafe { &*(inst as *const TestPatternBackend) };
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
    let state = unsafe { &*(inst as *const TestPatternBackend) };
    let Some(ref ren) = state.renderer else {
        return ALERT_ERR_NOT_READY;
    };
    unsafe {
        *out_ptr = ren.rgba.as_ptr();
        if !out_width.is_null() {
            *out_width = ren.width;
        }
        if !out_height.is_null() {
            *out_height = ren.height;
        }
        if !out_stride.is_null() {
            *out_stride = ren.width * 4;
        }
    }
    ALERT_OK
}

extern "C" fn abi_pull_audio_pcm(
    inst: *mut c_void,
    out_interleaved_f32: *mut f32,
    max_frames: u32,
    out_sample_rate: *mut u32,
    out_channels: *mut u32,
) -> u32 {
    if inst.is_null() || out_interleaved_f32.is_null() || max_frames == 0 {
        return 0;
    }
    let state = unsafe { &mut *(inst as *mut TestPatternBackend) };
    let Some(ref mut ren) = state.renderer else {
        return 0;
    };
    unsafe {
        if !out_sample_rate.is_null() {
            *out_sample_rate = AUDIO_SAMPLE_RATE;
        }
        if !out_channels.is_null() {
            *out_channels = AUDIO_CHANNELS;
        }
        let slice = std::slice::from_raw_parts_mut(
            out_interleaved_f32,
            (max_frames as usize) * (AUDIO_CHANNELS as usize),
        );
        ren.pull_audio(slice, max_frames)
    }
}

extern "C" fn abi_get_capabilities(
    inst: *mut c_void,
    out_caps: *mut AlertBackendCapabilities,
) -> i32 {
    if out_caps.is_null() {
        return ALERT_ERR_INVALID_ARG;
    }
    let mut caps = AlertBackendCapabilities::default();
    write_c_buf(&mut caps.id, "test-pattern");
    write_c_buf(&mut caps.display_name, "Built-in D3D11 Test Pattern");
    write_c_buf(&mut caps.version, "0.1.0");
    write_c_buf(&mut caps.supported_codecs, "procedural-rgba,pcm-chime");

    let has_d3d11 = if !inst.is_null() {
        let state = unsafe { &*(inst as *const TestPatternBackend) };
        state.surface.is_some()
    } else {
        true
    };

    caps.flags = ALERT_CAP_PREMULTIPLIED_ALPHA
        | ALERT_CAP_PCM_AUDIO_PULL
        | ALERT_CAP_NATIVE_TEXT_OVERLAY
        | ALERT_CAP_CPU_FALLBACK
        | if has_d3d11 {
            ALERT_CAP_D3D11_SHARED_TEXTURE
        } else {
            0
        };
    caps.hw_accel_active = has_d3d11;
    caps.runtime_available = true;

    let status = if !inst.is_null() {
        let state = unsafe { &*(inst as *const TestPatternBackend) };
        state
            .init_error
            .as_deref()
            .unwrap_or("Ready (D3D11 Shared Texture + PCM Audio)")
            .to_string()
    } else {
        "Ready".to_string()
    };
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
    let state = unsafe { &*(inst as *const TestPatternBackend) };
    state.renderer.as_ref().is_some_and(|r| r.playing)
}

extern "C" fn abi_destroy(inst: *mut c_void) {
    if !inst.is_null() {
        unsafe {
            drop(Box::from_raw(inst as *mut TestPatternBackend));
        }
    }
}

#[no_mangle]
pub extern "C" fn create_alert_backend() -> *mut AlertBackendVTable {
    let instance = Box::into_raw(Box::new(TestPatternBackend::new())) as *mut c_void;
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
    fn renderer_produces_nonzero_premultiplied_pixels_and_audio() {
        let mut ren = TestPatternRenderer::new(640, 360);
        let spec = OverlaySpec {
            title: Some("NEW FOLLOWER".into()),
            username: Some("Alex".into()),
            message: Some("Welcome!".into()),
            accent_color: Some("#FF00AA".into()),
            ..Default::default()
        };
        ren.start(spec, false);
        ren.tick(350_000_000); // past fade-in

        assert!(ren.playing);
        assert!(ren.rgba.iter().any(|&b| b > 0));

        let mut pcm = vec![0.0_f32; 1024 * 2];
        let frames = ren.pull_audio(&mut pcm, 1024);
        assert!(frames > 0);
        assert!(pcm.iter().any(|&s| s.abs() > 0.001));

        ren.stop();
        assert!(!ren.playing);
        assert!(ren.rgba.iter().all(|&b| b == 0));
    }
}
