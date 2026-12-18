mod obs_ffi;
mod properties;
mod settings_dialog;
mod tags_dialog;

use std::collections::HashMap;
use std::ffi::{c_char, c_void, CString};
use std::mem::offset_of;
use std::path::PathBuf;
use std::ptr::{self, NonNull};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, Weak};
use std::time::Instant;

use alert_backend_abi::ALERT_OK;
use alert_engine_core::alert_routing::{
    dedup_rules, format_listen_status, format_tags_summary, parse_rules_json, serialize_rules_json,
    shared_routing_registry, CapturedAlertRule, EffectiveFilterConfig,
};
use alert_engine_core::backend_loader::{backends_root_dir, LoadedBackend};
use alert_engine_core::plugin_settings::{backend_dir_path_for, HostApp};
use alert_engine_core::slobs_ui_patcher::{ensure_streamlabs_ui_patched, PatchStatus};
use obs_ffi::{
    gs_draw_sprite, gs_effect_get_param_by_name, gs_effect_loop, gs_effect_set_texture,
    gs_get_device_obj, gs_texture_create, gs_texture_destroy, gs_texture_open_shared,
    gs_texture_set_image, obs_data_release, obs_enter_graphics, obs_get_base_effect,
    obs_leave_graphics, obs_log, obs_register_source_s, obs_source_active,
    obs_source_get_settings, obs_source_showing, obs_source_update_properties, GsEffect,
    GsTexture, ObsData, ObsModule, ObsSource, ObsSourceInfo, GS_DYNAMIC, GS_RGBA, LIBOBS_API_VER,
    LOG_INFO, LOG_WARNING, OBS_EFFECT_PREMULTIPLIED_ALPHA, OBS_ICON_TYPE_BROWSER,
    OBS_SOURCE_CUSTOM_DRAW, OBS_SOURCE_SRGB, OBS_SOURCE_TYPE_INPUT, OBS_SOURCE_VIDEO,
};
use parking_lot::Mutex;
use properties::{
    get_bool, get_defaults, get_i64, get_properties, get_str, set_str, update_status_on_source,
    PROP_ALERT_URL, PROP_CAPTURED_RULES_JSON, PROP_CAPTURED_TAGS_DISPLAY, PROP_CONN_STATUS,
    PROP_HEIGHT, PROP_LISTEN_STATUS, PROP_MUTE_AUDIO, PROP_SHUTDOWN_HIDDEN, PROP_SPECIAL_LAYER,
    PROP_WIDTH,
};
use windows::core::PCWSTR;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::LibraryLoader::{
    GetModuleFileNameW, GetModuleHandleExW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
    GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
};

static mut OBS_MODULE_POINTER: *mut ObsModule = ptr::null_mut();
static NEXT_SOURCE_ID: AtomicU64 = AtomicU64::new(1);
static ACTIVE_SOURCES: OnceLock<Mutex<HashMap<u64, Weak<AlertSourceState>>>> = OnceLock::new();

fn active_sources_map() -> &'static Mutex<HashMap<u64, Weak<AlertSourceState>>> {
    ACTIVE_SOURCES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn broadcast_routing_updates(updates: Vec<(u64, EffectiveFilterConfig)>) {
    if updates.is_empty() {
        return;
    }
    let resolved: Vec<(Arc<AlertSourceState>, EffectiveFilterConfig)> = {
        let map = active_sources_map().lock();
        updates
            .into_iter()
            .filter_map(|(id, cfg)| map.get(&id).and_then(Weak::upgrade).map(|s| (s, cfg)))
            .collect()
    };
    for (src, cfg) in resolved {
        src.apply_effective_filter(&cfg);
    }
}

pub struct SafeSourceRef {
    source: Mutex<*mut ObsSource>,
    alive: AtomicBool,
}

unsafe impl Send for SafeSourceRef {}
unsafe impl Sync for SafeSourceRef {}

impl SafeSourceRef {
    fn new(source: *mut ObsSource) -> Self {
        Self {
            source: Mutex::new(source),
            alive: AtomicBool::new(!source.is_null()),
        }
    }

    pub fn get_settings(&self) -> Option<*mut ObsData> {
        if !self.alive.load(Ordering::Acquire) {
            return None;
        }
        let guard = self.source.lock();
        if (*guard).is_null() {
            return None;
        }
        let data = unsafe { obs_source_get_settings(*guard) };
        if data.is_null() {
            None
        } else {
            Some(data)
        }
    }

    pub fn release_settings(&self, data: *mut ObsData) {
        if !data.is_null() {
            unsafe { obs_data_release(data) };
        }
    }

    pub fn update_properties(&self) {
        if !self.alive.load(Ordering::Acquire) {
            return;
        }
        let guard = self.source.lock();
        if !(*guard).is_null() {
            unsafe { obs_source_update_properties(*guard) };
        }
    }

    pub fn is_visible_in_obs(&self) -> bool {
        if !self.alive.load(Ordering::Acquire) {
            return false;
        }
        let guard = self.source.lock();
        if (*guard).is_null() {
            return true;
        }
        unsafe { obs_source_showing(*guard) || obs_source_active(*guard) }
    }

    fn clear(&self) {
        self.alive.store(false, Ordering::Release);
        *self.source.lock() = ptr::null_mut();
    }
}

struct RenderState {
    width: u32,
    height: u32,
    backend_width: u32,
    backend_height: u32,
    alert_url: String,
    mute_audio: bool,
    shutdown_when_hidden: bool,
    is_visible: bool,
    navigated_active: bool,
    special_mode: bool,
    listening: bool,
    captured_rules: Vec<CapturedAlertRule>,
    last_filter_json: String,
    backend: Option<LoadedBackend>,
    last_shared_handle: usize,
    shared_tex: Option<NonNull<GsTexture>>,
    fallback_tex: Option<NonNull<GsTexture>>,
    fallback_size: (u32, u32),
    last_tick_at: Option<Instant>,
    last_status: String,
    backend_load_error: Option<String>,
}

unsafe impl Send for RenderState {}

impl Default for RenderState {
    fn default() -> Self {
        Self {
            width: 1920,
            height: 1080,
            backend_width: 0,
            backend_height: 0,
            alert_url: String::new(),
            mute_audio: false,
            shutdown_when_hidden: false,
            is_visible: false,
            navigated_active: false,
            special_mode: false,
            listening: false,
            captured_rules: Vec::new(),
            last_filter_json: String::new(),
            backend: None,
            last_shared_handle: 0,
            shared_tex: None,
            fallback_tex: None,
            fallback_size: (0, 0),
            last_tick_at: None,
            last_status: "Enter an Alert URL and click Done or Reload Page.".into(),
            backend_load_error: None,
        }
    }
}

pub struct AlertSourceState {
    id: u64,
    source_ref: Arc<SafeSourceRef>,
    render: Arc<Mutex<RenderState>>,
}

impl AlertSourceState {
    fn new(id: u64, source: *mut ObsSource) -> Self {
        Self {
            id,
            source_ref: Arc::new(SafeSourceRef::new(source)),
            render: Arc::new(Mutex::new(RenderState::default())),
        }
    }

    pub fn is_special_mode(&self) -> bool {
        self.render.lock().special_mode
    }

    pub fn snapshot_routing(&self) -> (bool, bool, Vec<CapturedAlertRule>) {
        let r = self.render.lock();
        (r.special_mode, r.listening, r.captured_rules.clone())
    }

    pub fn open_tag_manager(&self) {
        let weak = active_sources_map()
            .lock()
            .get(&self.id)
            .cloned()
            .unwrap_or_default();
        tags_dialog::open_tags_dialog(weak);
    }

    fn apply_effective_filter(&self, cfg: &EffectiveFilterConfig) {
        let Ok(json) = serde_json::to_string(cfg) else {
            return;
        };
        let mut r = self.render.lock();
        r.last_filter_json = json.clone();
        if let Some(ref backend) = r.backend {
            let _ = backend.set_filter_json(&json);
        }
    }

    fn sync_routing_and_broadcast(&self) {
        let (url, special, listening, rules) = {
            let r = self.render.lock();
            (
                r.alert_url.clone(),
                r.special_mode,
                r.listening,
                r.captured_rules.clone(),
            )
        };
        let updates = shared_routing_registry()
            .lock()
            .register_or_update(self.id, &url, special, listening, rules);
        broadcast_routing_updates(updates);
    }

    fn persist_rules_and_summary(&self, rules: &[CapturedAlertRule], listening: bool) {
        if let Some(settings) = self.source_ref.get_settings() {
            set_str(settings, PROP_CAPTURED_RULES_JSON, &serialize_rules_json(rules));
            set_str(
                settings,
                PROP_CAPTURED_TAGS_DISPLAY,
                &format_tags_summary(rules),
            );
            set_str(
                settings,
                PROP_LISTEN_STATUS,
                &format_listen_status(listening, rules.len()),
            );
            self.source_ref.release_settings(settings);
            self.source_ref.update_properties();
        }
    }

    pub fn set_special_mode(&self, enabled: bool) {
        let (rules, listening) = {
            let mut r = self.render.lock();
            r.special_mode = enabled;
            if !enabled {
                r.listening = false;
            }
            (r.captured_rules.clone(), r.listening)
        };
        if let Some(settings) = self.source_ref.get_settings() {
            set_str(
                settings,
                PROP_CAPTURED_TAGS_DISPLAY,
                &format_tags_summary(&rules),
            );
            set_str(
                settings,
                PROP_LISTEN_STATUS,
                &format_listen_status(listening, rules.len()),
            );
            self.source_ref.release_settings(settings);
        }
        self.sync_routing_and_broadcast();
    }

    pub fn toggle_listen(&self) {
        let (rules, listening) = {
            let mut r = self.render.lock();
            if !r.special_mode {
                r.listening = false;
            } else {
                r.listening = !r.listening;
            }
            (r.captured_rules.clone(), r.listening)
        };
        self.persist_rules_and_summary(&rules, listening);
        self.sync_routing_and_broadcast();
    }

    pub fn remove_tag_at(&self, idx: usize) {
        let (rules, listening) = {
            let mut r = self.render.lock();
            if idx < r.captured_rules.len() {
                r.captured_rules.remove(idx);
            }
            (r.captured_rules.clone(), r.listening)
        };
        self.persist_rules_and_summary(&rules, listening);
        self.sync_routing_and_broadcast();
    }

    fn handle_captured_alert(&self, raw_json: &str) {
        let Ok(val) = serde_json::from_str::<serde_json::Value>(raw_json) else {
            return;
        };
        let sig = val
            .get("signature")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let label = val
            .get("label")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if sig.is_empty() {
            return;
        }

        let (rules, listening) = {
            let mut r = self.render.lock();
            if !r.special_mode || !r.listening {
                return;
            }
            r.listening = false;
            r.captured_rules.push(CapturedAlertRule {
                signature: sig,
                label: if label.is_empty() {
                    "Captured Alert".into()
                } else {
                    label
                },
            });
            r.captured_rules = dedup_rules(std::mem::take(&mut r.captured_rules));
            (r.captured_rules.clone(), r.listening)
        };

        self.persist_rules_and_summary(&rules, listening);
        self.sync_routing_and_broadcast();
    }

    fn ensure_backend_ready(&self, width: u32, height: u32) -> Result<(), String> {
        {
            let guard = self.render.lock();
            if guard.backend.as_ref().is_some_and(LoadedBackend::is_initialized)
                && guard.backend_width == width
                && guard.backend_height == height
            {
                return Ok(());
            }
        }

        let d3d11_dev = unsafe {
            obs_enter_graphics();
            let ptr = gs_get_device_obj();
            obs_leave_graphics();
            ptr
        };

        let mut guard = self.render.lock();
        if guard.backend.is_none() {
            let dll_path = resolve_webview2_backend_dll().ok_or_else(|| {
                format!(
                    "backend_webview2_gpu.dll not found in {}",
                    backends_root_dir().join("webview2-gpu").display()
                )
            })?;
            let loaded = LoadedBackend::load("webview2-gpu", &dll_path)?;
            guard.backend = Some(loaded);
            guard.backend_load_error = None;
        }

        if guard.backend_width != width
            || guard.backend_height != height
            || !guard
                .backend
                .as_ref()
                .is_some_and(LoadedBackend::is_initialized)
        {
            let backend = guard.backend.as_mut().expect("backend loaded above");
            let rc = backend.init(d3d11_dev, width, height, 60);
            if rc != ALERT_OK {
                return Err(format!("webview2-gpu init failed (code {rc})"));
            }
            guard.backend_width = width;
            guard.backend_height = height;
            guard.last_shared_handle = 0;
        }
        Ok(())
    }

    fn apply_settings(&self, settings: *mut ObsData, is_initial: bool) {
        let width = get_i64(settings, PROP_WIDTH, 1920).clamp(128, 3840) as u32;
        let height = get_i64(settings, PROP_HEIGHT, 1080).clamp(128, 2160) as u32;
        let alert_url = get_str(settings, PROP_ALERT_URL).trim().to_string();
        let mute_audio = get_bool(settings, PROP_MUTE_AUDIO, false);
        let shutdown_when_hidden = get_bool(settings, PROP_SHUTDOWN_HIDDEN, false);
        let special_mode = get_bool(settings, PROP_SPECIAL_LAYER, false);
        let rules_raw = get_str(settings, PROP_CAPTURED_RULES_JSON);
        let obs_visible = self.source_ref.is_visible_in_obs();

        let (prev_url, prev_mute, prev_w, prev_h, had_backend, current_rules, current_listening) = {
            let mut r = self.render.lock();
            let prev_url = r.alert_url.clone();
            let prev_mute = r.mute_audio || !r.is_visible;
            let prev_w = r.width;
            let prev_h = r.height;
            let had_backend = r.backend.is_some();

            r.width = width;
            r.height = height;
            r.alert_url = alert_url.clone();
            r.mute_audio = mute_audio;
            r.shutdown_when_hidden = shutdown_when_hidden;
            r.is_visible = obs_visible;
            r.special_mode = special_mode;
            if !special_mode {
                r.listening = false;
            }
            if is_initial
                || (r.captured_rules.is_empty()
                    && !rules_raw.trim().is_empty()
                    && rules_raw.trim() != "[]")
            {
                r.captured_rules = parse_rules_json(&rules_raw);
            }
            (
                prev_url,
                prev_mute,
                prev_w,
                prev_h,
                had_backend,
                r.captured_rules.clone(),
                r.listening,
            )
        };

        set_str(
            settings,
            PROP_CAPTURED_RULES_JSON,
            &serialize_rules_json(&current_rules),
        );
        set_str(
            settings,
            PROP_CAPTURED_TAGS_DISPLAY,
            &format_tags_summary(&current_rules),
        );
        set_str(
            settings,
            PROP_LISTEN_STATUS,
            &format_listen_status(current_listening, current_rules.len()),
        );

        let size_changed = prev_w != width || prev_h != height;
        if let Err(err) = self.ensure_backend_ready(width, height) {
            obs_log(LOG_WARNING, &format!("Native Alert Player backend error: {err}"));
            let mut r = self.render.lock();
            r.backend_load_error = Some(err.clone());
            r.last_status = err.clone();
            drop(r);
            set_str(settings, PROP_CONN_STATUS, &err);
            return;
        }

        let effective_muted = mute_audio || !obs_visible;
        let need_navigate = is_initial || !had_backend || size_changed || prev_url != alert_url;
        let need_mute_sync = is_initial || !had_backend || size_changed || prev_mute != effective_muted;

        let new_status = {
            let mut r = self.render.lock();
            if r.backend.is_none() {
                return;
            }
            if need_mute_sync {
                let vt = r.backend.as_mut().unwrap().vtable();
                let vol = if effective_muted { 0.0 } else { 1.0 };
                (vt.set_volume)(vt.instance, vol);
            }

            if alert_url.is_empty() {
                if need_navigate || r.navigated_active {
                    let vt = r.backend.as_mut().unwrap().vtable();
                    (vt.stop)(vt.instance);
                    (vt.clear)(vt.instance);
                    r.navigated_active = false;
                }
                "Idle — Enter an Alert URL".to_string()
            } else if !is_supported_alert_url(&alert_url) {
                if need_navigate || r.navigated_active {
                    let vt = r.backend.as_mut().unwrap().vtable();
                    (vt.stop)(vt.instance);
                    r.navigated_active = false;
                }
                "Unsupported URL (expected https://, http://, ws://, wss://, or file://)"
                    .to_string()
            } else if shutdown_when_hidden && !obs_visible {
                if need_navigate || r.navigated_active {
                    let vt = r.backend.as_mut().unwrap().vtable();
                    (vt.stop)(vt.instance);
                    (vt.clear)(vt.instance);
                    r.navigated_active = false;
                }
                "Paused (not visible)".to_string()
            } else {
                let must_nav = need_navigate || !r.navigated_active;
                if must_nav {
                    if let Ok(c_url) = CString::new(alert_url.as_str()) {
                        let vt = r.backend.as_mut().unwrap().vtable();
                        let rc = (vt.play)(vt.instance, c_url.as_ptr(), ptr::null(), true);
                        if rc != ALERT_OK {
                            r.navigated_active = false;
                            format!("WebView2 navigation failed (code {rc})")
                        } else {
                            r.navigated_active = true;
                            let muted_suffix = if mute_audio { " [Muted]" } else if !obs_visible { " [Hidden/Muted]" } else { "" };
                            format!(
                                "Active ({width}x{height}){muted_suffix}: {}",
                                summarize_url(&alert_url)
                            )
                        }
                    } else {
                        "Invalid Alert URL (contains null byte)".to_string()
                    }
                } else {
                    let muted_suffix = if mute_audio { " [Muted]" } else if !obs_visible { " [Hidden/Muted]" } else { "" };
                    format!(
                        "Active ({width}x{height}){muted_suffix}: {}",
                        summarize_url(&alert_url)
                    )
                }
            }
        };

        let status_changed = {
            let mut r = self.render.lock();
            let changed = r.last_status != new_status;
            r.last_status = new_status.clone();
            changed
        };
        if status_changed || is_initial {
            set_str(settings, PROP_CONN_STATUS, &new_status);
        }
        self.sync_routing_and_broadcast();
    }

    fn sync_visibility(&self, visible_hint: bool) {
        let obs_visible = self.source_ref.is_visible_in_obs() || visible_hint;
        let mut need_routing_sync = false;
        let updated_status: Option<String> = {
            let mut r = self.render.lock();
            r.is_visible = obs_visible;
            let effective_muted = r.mute_audio || !obs_visible;
            let url = r.alert_url.clone();
            let width = r.width;
            let height = r.height;
            let shutdown = r.shutdown_when_hidden;
            let was_active = r.navigated_active;
            if let Some(backend) = r.backend.as_mut() {
                let vt = backend.vtable();
                (vt.set_volume)(vt.instance, if effective_muted { 0.0 } else { 1.0 });
                if shutdown && !obs_visible {
                    if was_active {
                        (vt.stop)(vt.instance);
                        (vt.clear)(vt.instance);
                        r.navigated_active = false;
                        Some("Paused (not visible)".to_string())
                    } else {
                        None
                    }
                } else if !url.is_empty() && is_supported_alert_url(&url) {
                    if !was_active {
                        if let Ok(c_url) = CString::new(url.as_str()) {
                            let rc = (vt.play)(vt.instance, c_url.as_ptr(), ptr::null(), true);
                            if rc == ALERT_OK {
                                r.navigated_active = true;
                                need_routing_sync = true;
                            }
                        }
                    }
                    let muted_suffix = if r.mute_audio { " [Muted]" } else if !obs_visible { " [Hidden/Muted]" } else { "" };
                    Some(format!(
                        "Active ({width}x{height}){muted_suffix}: {}",
                        summarize_url(&url)
                    ))
                } else {
                    None
                }
            } else {
                None
            }
        };
        if let Some(status) = updated_status {
            let mut r = self.render.lock();
            if r.last_status != status {
                r.last_status = status.clone();
                drop(r);
                update_status_on_source(&self.source_ref, &status);
            }
        }
        if need_routing_sync {
            self.sync_routing_and_broadcast();
        }
    }

    pub fn reload_page(&self) {
        let (width, height, alert_url, mute_audio, is_visible) = {
            let mut r = self.render.lock();
            r.is_visible = self.source_ref.is_visible_in_obs();
            (r.width, r.height, r.alert_url.clone(), r.mute_audio, r.is_visible)
        };

        if let Err(err) = self.ensure_backend_ready(width, height) {
            update_status_on_source(&self.source_ref, &err);
            return;
        }

        let status = {
            let mut r = self.render.lock();
            if r.backend.is_some() {
                let effective_muted = mute_audio || !is_visible;
                let vt = r.backend.as_mut().unwrap().vtable();
                (vt.set_volume)(vt.instance, if effective_muted { 0.0 } else { 1.0 });
                if alert_url.trim().is_empty() {
                    (vt.stop)(vt.instance);
                    (vt.clear)(vt.instance);
                    r.navigated_active = false;
                    "Idle — Enter an Alert URL".to_string()
                } else if !is_supported_alert_url(&alert_url) {
                    r.navigated_active = false;
                    "Unsupported URL (expected https://, http://, ws://, wss://, or file://)"
                        .to_string()
                } else if let Ok(c_url) = CString::new(alert_url.as_str()) {
                    (vt.stop)(vt.instance);
                    let rc = (vt.play)(vt.instance, c_url.as_ptr(), ptr::null(), true);
                    if rc == ALERT_OK {
                        r.navigated_active = true;
                        format!(
                            "Reloaded ({width}x{height}): {}",
                            summarize_url(&alert_url)
                        )
                    } else {
                        r.navigated_active = false;
                        format!("Reload failed (code {rc})")
                    }
                } else {
                    "Invalid Alert URL".to_string()
                }
            } else {
                "WebView2 backend not loaded".to_string()
            }
        };

        self.render.lock().last_status = status.clone();
        update_status_on_source(&self.source_ref, &status);
        self.sync_routing_and_broadcast();
    }

    fn destroy_textures(r: &mut RenderState) {
        unsafe {
            obs_enter_graphics();
            if let Some(tex) = r.shared_tex.take() {
                gs_texture_destroy(tex.as_ptr());
            }
            if let Some(tex) = r.fallback_tex.take() {
                gs_texture_destroy(tex.as_ptr());
            }
            obs_leave_graphics();
        }
        r.last_shared_handle = 0;
        r.fallback_size = (0, 0);
    }
}

impl Drop for AlertSourceState {
    fn drop(&mut self) {
        self.source_ref.clear();
        let mut r = self.render.lock();
        Self::destroy_textures(&mut r);
        if let Some(backend) = r.backend.take() {
            drop(backend);
        }
    }
}

fn is_supported_alert_url(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    lower.starts_with("https://")
        || lower.starts_with("http://")
        || lower.starts_with("wss://")
        || lower.starts_with("ws://")
        || lower.starts_with("file://")
}

fn summarize_url(url: &str) -> String {
    let trimmed = url.trim();
    if let Some((before_q, _)) = trimmed.split_once('?') {
        if before_q.len() > 64 {
            format!("{}...", &before_q[..64])
        } else {
            format!("{before_q}?***")
        }
    } else if trimmed.len() > 72 {
        format!("{}...", &trimmed[..72])
    } else {
        trimmed.to_string()
    }
}

fn current_module_dll_path() -> Option<PathBuf> {
    let mut hmodule = HMODULE::default();
    let ok = unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            PCWSTR(obs_module_load as *const u16),
            &mut hmodule,
        )
    };
    if ok.is_err() || hmodule.is_invalid() {
        return None;
    }
    let mut buf = vec![0u16; 4096];
    let len = unsafe { GetModuleFileNameW(hmodule, &mut buf) } as usize;
    if len == 0 || len >= buf.len() {
        return None;
    }
    Some(PathBuf::from(String::from_utf16_lossy(&buf[..len])))
}

pub fn detected_host_app() -> HostApp {
    current_module_dll_path()
        .map(|p| HostApp::detect_from_dll_path(&p))
        .unwrap_or(HostApp::Streamlabs)
}

fn resolve_webview2_backend_dll() -> Option<PathBuf> {
    if let Some(mod_dir) = current_module_dll_path().and_then(|p| p.parent().map(PathBuf::from)) {
        for rel in [
            mod_dir.join("backend_webview2_gpu.dll"),
            mod_dir
                .join("alert-backends")
                .join("webview2-gpu")
                .join("backend_webview2_gpu.dll"),
        ] {
            if rel.is_file() {
                return Some(rel);
            }
        }
    }

    let host_app = detected_host_app();
    let per_app_candidate = backend_dir_path_for(host_app).join("backend_webview2_gpu.dll");
    if per_app_candidate.is_file() {
        return Some(per_app_candidate);
    }

    if host_app == HostApp::Streamlabs {
        let legacy_candidate = backends_root_dir()
            .join("webview2-gpu")
            .join("backend_webview2_gpu.dll");
        if legacy_candidate.is_file() {
            return Some(legacy_candidate);
        }
    }

    None
}

unsafe extern "C" fn source_get_name(_type_data: *mut c_void) -> *const c_char {
    c"Better Alerts".as_ptr()
}

unsafe extern "C" fn source_create(settings: *mut ObsData, source: *mut ObsSource) -> *mut c_void {
    let source_id = NEXT_SOURCE_ID.fetch_add(1, Ordering::Relaxed);
    let state = Arc::new(AlertSourceState::new(source_id, source));
    active_sources_map()
        .lock()
        .insert(source_id, Arc::downgrade(&state));
    state.apply_settings(settings, true);
    Arc::into_raw(state) as *mut c_void
}

unsafe extern "C" fn source_destroy(data: *mut c_void) {
    if !data.is_null() {
        let state = Arc::from_raw(data as *const AlertSourceState);
        let id = state.id;
        active_sources_map().lock().remove(&id);
        let updates = shared_routing_registry().lock().remove(id);
        broadcast_routing_updates(updates);
        drop(state);
    }
}

unsafe extern "C" fn source_get_width(data: *mut c_void) -> u32 {
    if data.is_null() {
        return 1920;
    }
    let state = &*(data as *mut AlertSourceState);
    state.render.lock().width
}

unsafe extern "C" fn source_get_height(data: *mut c_void) -> u32 {
    if data.is_null() {
        return 1080;
    }
    let state = &*(data as *mut AlertSourceState);
    state.render.lock().height
}

unsafe extern "C" fn source_update(data: *mut c_void, settings: *mut ObsData) {
    if data.is_null() {
        return;
    }
    let state = &*(data as *mut AlertSourceState);
    state.apply_settings(settings, false);
}

unsafe extern "C" fn source_activate(data: *mut c_void) {
    if !data.is_null() {
        let state = &*(data as *mut AlertSourceState);
        state.sync_visibility(true);
    }
}

unsafe extern "C" fn source_deactivate(data: *mut c_void) {
    if !data.is_null() {
        let state = &*(data as *mut AlertSourceState);
        state.sync_visibility(false);
    }
}

unsafe extern "C" fn source_show(data: *mut c_void) {
    if !data.is_null() {
        let state = &*(data as *mut AlertSourceState);
        state.sync_visibility(true);
    }
}

unsafe extern "C" fn source_hide(data: *mut c_void) {
    if !data.is_null() {
        let state = &*(data as *mut AlertSourceState);
        state.sync_visibility(false);
    }
}

unsafe extern "C" fn source_video_tick(data: *mut c_void, seconds: f32) {
    if data.is_null() {
        return;
    }
    let state = &*(data as *mut AlertSourceState);
    let mut captured_msgs = Vec::new();
    {
        let mut r = state.render.lock();
        let now = Instant::now();
        let delta_ns = r
            .last_tick_at
            .map(|prev| now.saturating_duration_since(prev).as_nanos() as u64)
            .unwrap_or_else(|| (seconds.max(0.0) * 1_000_000_000.0) as u64);
        r.last_tick_at = Some(now);

        if let Some(backend) = r.backend.as_mut() {
            let vt = backend.vtable();
            (vt.tick)(vt.instance, delta_ns);
            while let Some(msg) = backend.poll_captured_alert() {
                captured_msgs.push(msg);
            }
        }
    }
    for msg in captured_msgs {
        state.handle_captured_alert(&msg);
    }
}

unsafe extern "C" fn source_video_render(data: *mut c_void, _effect: *mut GsEffect) {
    if data.is_null() {
        return;
    }
    let state = &*(data as *mut AlertSourceState);
    let mut r = state.render.lock();
    let width = r.width;
    let height = r.height;

    let Some(backend) = r.backend.as_ref() else {
        return;
    };
    let vt = backend.vtable();
    let handle = (vt.get_shared_texture_handle)(vt.instance) as usize;

    let mut tex_to_draw: Option<*mut GsTexture> = None;
    if handle != 0 {
        if handle != r.last_shared_handle || r.shared_tex.is_none() {
            if let Some(old) = r.shared_tex.take() {
                gs_texture_destroy(old.as_ptr());
            }
            let opened = gs_texture_open_shared(handle as u32);
            r.last_shared_handle = handle;
            r.shared_tex = NonNull::new(opened);
        }
        tex_to_draw = r.shared_tex.map(NonNull::as_ptr);
    } else {
        let mut frame_ptr: *const u8 = ptr::null();
        let mut fw: u32 = 0;
        let mut fh: u32 = 0;
        let mut stride: u32 = 0;
        let rc =
            (vt.get_frame_rgba_fallback)(vt.instance, &mut frame_ptr, &mut fw, &mut fh, &mut stride);
        if rc == ALERT_OK && !frame_ptr.is_null() && fw > 0 && fh > 0 {
            if r.fallback_tex.is_none() || r.fallback_size != (fw, fh) {
                if let Some(old) = r.fallback_tex.take() {
                    gs_texture_destroy(old.as_ptr());
                }
                let created =
                    gs_texture_create(fw, fh, GS_RGBA, 1, ptr::null_mut(), GS_DYNAMIC);
                r.fallback_tex = NonNull::new(created);
                r.fallback_size = (fw, fh);
            }
            if let Some(tex) = r.fallback_tex {
                gs_texture_set_image(tex.as_ptr(), frame_ptr, stride, false);
                tex_to_draw = Some(tex.as_ptr());
            }
        }
    }

    let Some(tex) = tex_to_draw else {
        return;
    };
    let eff = obs_get_base_effect(OBS_EFFECT_PREMULTIPLIED_ALPHA);
    if eff.is_null() {
        return;
    }
    let image_param = gs_effect_get_param_by_name(eff, c"image".as_ptr());
    if !image_param.is_null() {
        gs_effect_set_texture(image_param, tex);
    }
    while gs_effect_loop(eff, c"Draw".as_ptr()) {
        gs_draw_sprite(tex, 0, width, height);
    }
}

#[no_mangle]
pub unsafe extern "C" fn obs_module_set_pointer(module: *mut ObsModule) {
    OBS_MODULE_POINTER = module;
}

#[no_mangle]
pub unsafe extern "C" fn obs_module_ver() -> u32 {
    LIBOBS_API_VER
}

#[no_mangle]
pub extern "C" fn obs_module_name() -> *const c_char {
    c"Better Alerts".as_ptr()
}

#[no_mangle]
pub extern "C" fn obs_module_author() -> *const c_char {
    c"Kurei1".as_ptr()
}

#[no_mangle]
pub extern "C" fn obs_module_description() -> *const c_char {
    c"Hardware-accelerated WebView2 GPU alert player for Streamlabs Desktop.".as_ptr()
}

#[no_mangle]
pub extern "C" fn obs_module_load() -> bool {
    alert_engine_core::set_logger(obs_log);

    let host_app = detected_host_app();
    if let Some(dll_path) = current_module_dll_path() {
        if host_app == HostApp::Streamlabs {
            std::thread::spawn(move || match ensure_streamlabs_ui_patched(&dll_path) {
                Ok(PatchStatus::AlreadyPatched) => {
                    obs_log(LOG_INFO, "Streamlabs UI hooks verified (already patched).");
                }
                Ok(PatchStatus::Patched) => {
                    obs_log(
                        LOG_INFO,
                        "Restored Streamlabs UI hooks (force-local-bundles / app.asar); restart Streamlabs if the new source is missing from Add Source.",
                    );
                }
                Ok(PatchStatus::NotStreamlabs) => {}
                Err(err) => {
                    obs_log(
                        LOG_WARNING,
                        &format!("Streamlabs UI auto-patch check could not complete: {err}"),
                    );
                }
            });
        }
    }

    let info = ObsSourceInfo {
        id: c"native_alert_player".as_ptr(),
        source_type: OBS_SOURCE_TYPE_INPUT,
        output_flags: OBS_SOURCE_VIDEO | OBS_SOURCE_CUSTOM_DRAW | OBS_SOURCE_SRGB,
        get_name: Some(source_get_name),
        create: Some(source_create),
        destroy: Some(source_destroy),
        get_width: Some(source_get_width),
        get_height: Some(source_get_height),
        get_defaults: Some(get_defaults),
        get_properties: Some(get_properties),
        update: Some(source_update),
        activate: Some(source_activate),
        deactivate: Some(source_deactivate),
        show: Some(source_show),
        hide: Some(source_hide),
        video_tick: Some(source_video_tick),
        video_render: Some(source_video_render),
        icon_type: if host_app == HostApp::Obs {
            OBS_ICON_TYPE_BROWSER
        } else {
            0
        },
        version: 0,
        ..Default::default()
    };

    unsafe {
        if host_app == HostApp::Obs {
            obs_register_source_s(&info, std::mem::size_of::<ObsSourceInfo>());
        } else {
            // Streamlabs obs.dll (v31.1.3) has a different trailing layout in obs_source_info
            // (icon_type at 296 vs 288 in upstream 31.1.2). Passing offset_of!(filter_video)
            // guarantees all trailing callbacks/fields (including audio_mix) are zeroed safely.
            obs_register_source_s(&info, offset_of!(ObsSourceInfo, filter_video));
        }
    }
    obs_log(LOG_INFO, "Registered Better Alerts source plugin (WebView2 GPU)");
    true
}

#[no_mangle]
pub extern "C" fn obs_module_unload() {
    obs_log(LOG_INFO, "Unloaded Better Alerts source plugin");
}

#[no_mangle]
pub extern "C" fn obs_module_post_load() {}

#[no_mangle]
pub extern "C" fn obs_module_set_locale(_locale: *const c_char) {}

#[no_mangle]
pub extern "C" fn obs_module_free_locale() {}
