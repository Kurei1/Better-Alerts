use libloading::{Library, Symbol};
use std::ffi::{c_char, c_double, c_int, c_void, CString};
use std::path::PathBuf;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::LibraryLoader::{
    GetModuleFileNameW, GetModuleHandleExW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
    GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
};

pub const MPV_EVENT_NONE: c_int = 0;
pub const MPV_EVENT_START_FILE: c_int = 6;
pub const MPV_EVENT_END_FILE: c_int = 7;
pub const MPV_EVENT_FILE_LOADED: c_int = 8;
pub const MPV_EVENT_IDLE: c_int = 11;

pub const MPV_RENDER_PARAM_INVALID: c_int = 0;
pub const MPV_RENDER_PARAM_API_TYPE: c_int = 1;
pub const MPV_RENDER_PARAM_SW_SIZE: c_int = 17;
pub const MPV_RENDER_PARAM_SW_FORMAT: c_int = 18;
pub const MPV_RENDER_PARAM_SW_STRIDE: c_int = 19;
pub const MPV_RENDER_PARAM_SW_POINTER: c_int = 20;

pub const MPV_RENDER_UPDATE_FRAME: u64 = 1 << 0;

#[repr(C)]
pub struct MpvHandle {
    _private: [u8; 0],
}

#[repr(C)]
pub struct MpvRenderContext {
    _private: [u8; 0],
}

#[repr(C)]
pub struct MpvEvent {
    pub event_id: c_int,
    pub error: c_int,
    pub reply_userdata: u64,
    pub data: *mut c_void,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MpvRenderParam {
    pub param_type: c_int,
    pub data: *mut c_void,
}

type FnMpvCreate = unsafe extern "C" fn() -> *mut MpvHandle;
type FnMpvInitialize = unsafe extern "C" fn(*mut MpvHandle) -> c_int;
type FnMpvTerminateDestroy = unsafe extern "C" fn(*mut MpvHandle);
type FnMpvSetOptionString =
    unsafe extern "C" fn(*mut MpvHandle, *const c_char, *const c_char) -> c_int;
type FnMpvSetPropertyString =
    unsafe extern "C" fn(*mut MpvHandle, *const c_char, *const c_char) -> c_int;
type FnMpvCommand = unsafe extern "C" fn(*mut MpvHandle, *const *const c_char) -> c_int;
type FnMpvWaitEvent = unsafe extern "C" fn(*mut MpvHandle, c_double) -> *mut MpvEvent;
type FnMpvRenderContextCreate = unsafe extern "C" fn(
    *mut *mut MpvRenderContext,
    *mut MpvHandle,
    *mut MpvRenderParam,
) -> c_int;
type FnMpvRenderContextFree = unsafe extern "C" fn(*mut MpvRenderContext);
type FnMpvRenderContextUpdate = unsafe extern "C" fn(*mut MpvRenderContext) -> u64;
type FnMpvRenderContextRender =
    unsafe extern "C" fn(*mut MpvRenderContext, *mut MpvRenderParam) -> c_int;

pub struct LibMpvApi {
    _lib: Library,
    pub mpv_create: FnMpvCreate,
    pub mpv_initialize: FnMpvInitialize,
    pub mpv_terminate_destroy: FnMpvTerminateDestroy,
    pub mpv_set_option_string: FnMpvSetOptionString,
    pub mpv_set_property_string: FnMpvSetPropertyString,
    pub mpv_command: FnMpvCommand,
    pub mpv_wait_event: FnMpvWaitEvent,
    pub mpv_render_context_create: FnMpvRenderContextCreate,
    pub mpv_render_context_free: FnMpvRenderContextFree,
    pub mpv_render_context_update: FnMpvRenderContextUpdate,
    pub mpv_render_context_render: FnMpvRenderContextRender,
}

impl LibMpvApi {
    /// Attempts to load `libmpv-2.dll` (or `mpv-2.dll`) from the backend folder, `%APPDATA%`, or `PATH`.
    pub fn try_load() -> Result<Self, String> {
        let candidates = candidate_dll_paths();
        let mut last_err = String::from("libmpv-2.dll not found");

        for path in candidates {
            match unsafe { Library::new(&path) } {
                Ok(lib) => return unsafe { Self::bind(lib) },
                Err(e) => {
                    last_err = format!("{} ({})", path.display(), e);
                }
            }
        }

        for name in ["libmpv-2.dll", "mpv-2.dll"] {
            if let Ok(lib) = unsafe { Library::new(name) } {
                return unsafe { Self::bind(lib) };
            }
        }

        Err(last_err)
    }

    unsafe fn bind(lib: Library) -> Result<Self, String> {
        macro_rules! load_sym {
            ($name:literal, $ty:ty) => {{
                let sym: Symbol<$ty> = lib
                    .get($name)
                    .map_err(|e| format!("missing symbol {:?}: {e}", $name))?;
                *sym
            }};
        }

        let mpv_create = load_sym!(b"mpv_create\0", FnMpvCreate);
        let mpv_initialize = load_sym!(b"mpv_initialize\0", FnMpvInitialize);
        let mpv_terminate_destroy = load_sym!(b"mpv_terminate_destroy\0", FnMpvTerminateDestroy);
        let mpv_set_option_string = load_sym!(b"mpv_set_option_string\0", FnMpvSetOptionString);
        let mpv_set_property_string =
            load_sym!(b"mpv_set_property_string\0", FnMpvSetPropertyString);
        let mpv_command = load_sym!(b"mpv_command\0", FnMpvCommand);
        let mpv_wait_event = load_sym!(b"mpv_wait_event\0", FnMpvWaitEvent);
        let mpv_render_context_create =
            load_sym!(b"mpv_render_context_create\0", FnMpvRenderContextCreate);
        let mpv_render_context_free =
            load_sym!(b"mpv_render_context_free\0", FnMpvRenderContextFree);
        let mpv_render_context_update =
            load_sym!(b"mpv_render_context_update\0", FnMpvRenderContextUpdate);
        let mpv_render_context_render =
            load_sym!(b"mpv_render_context_render\0", FnMpvRenderContextRender);

        Ok(Self {
            _lib: lib,
            mpv_create,
            mpv_initialize,
            mpv_terminate_destroy,
            mpv_set_option_string,
            mpv_set_property_string,
            mpv_command,
            mpv_wait_event,
            mpv_render_context_create,
            mpv_render_context_free,
            mpv_render_context_update,
            mpv_render_context_render,
        })
    }

    pub unsafe fn set_option(&self, handle: *mut MpvHandle, key: &str, val: &str) -> c_int {
        let Ok(ck) = CString::new(key) else {
            return -1;
        };
        let Ok(cv) = CString::new(val) else {
            return -1;
        };
        (self.mpv_set_option_string)(handle, ck.as_ptr(), cv.as_ptr())
    }

    pub unsafe fn set_property(&self, handle: *mut MpvHandle, key: &str, val: &str) -> c_int {
        let Ok(ck) = CString::new(key) else {
            return -1;
        };
        let Ok(cv) = CString::new(val) else {
            return -1;
        };
        (self.mpv_set_property_string)(handle, ck.as_ptr(), cv.as_ptr())
    }

    pub unsafe fn command(&self, handle: *mut MpvHandle, args: &[&str]) -> c_int {
        let cargs: Vec<CString> = args
            .iter()
            .filter_map(|s| CString::new(*s).ok())
            .collect();
        if cargs.len() != args.len() {
            return -1;
        }
        let mut ptrs: Vec<*const c_char> = cargs.iter().map(|c| c.as_ptr()).collect();
        ptrs.push(std::ptr::null());
        (self.mpv_command)(handle, ptrs.as_ptr())
    }
}

fn candidate_dll_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Some(dir) = current_module_dir() {
        paths.push(dir.join("libmpv-2.dll"));
        paths.push(dir.join("mpv-2.dll"));
    }
    if let Ok(appdata) = std::env::var("APPDATA") {
        let base = PathBuf::from(appdata)
            .join("slobs-client")
            .join("alert-backends")
            .join("mpv-pro");
        paths.push(base.join("libmpv-2.dll"));
        paths.push(base.join("mpv-2.dll"));
    }
    paths
}

fn current_module_dir() -> Option<PathBuf> {
    let mut hmod = HMODULE::default();
    let addr = current_module_dir as *const () as *const u16;
    let ok = unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS
                | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            windows::core::PCWSTR(addr),
            &mut hmod,
        )
    };
    if ok.is_err() || hmod.is_invalid() {
        return None;
    }
    let mut buf = [0u16; 1024];
    let len = unsafe { GetModuleFileNameW(hmod, &mut buf) } as usize;
    if len == 0 || len >= buf.len() {
        return None;
    }
    let full = String::from_utf16_lossy(&buf[..len]);
    PathBuf::from(full).parent().map(|p| p.to_path_buf())
}
