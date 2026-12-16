use alert_backend_abi::{
    read_c_buf, AlertBackendCapabilities, AlertBackendVTable, CreateAlertBackendFn,
    DestroyAlertBackendVTableFn, ALERT_BACKEND_ABI_VERSION, ALERT_OK,
};
use libloading::{Library, Symbol};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstalledVersionInfo {
    pub id: String,
    pub version: String,
    #[serde(default)]
    pub display_name: Option<String>,
}

#[derive(Debug, Clone)]
pub struct DiscoveredBackend {
    pub id: String,
    pub display_name: String,
    pub version: String,
    pub dll_path: PathBuf,
}

/// Safely owns an initialized backend DLL instance and enforces destruction order before `FreeLibrary`.
pub struct LoadedBackend {
    pub id: String,
    pub dll_path: PathBuf,
    vtable: *mut AlertBackendVTable,
    destroy_vtable_fn: DestroyAlertBackendVTableFn,
    _lib: Library,
    initialized: bool,
}

// Safety: Host plugin serializes backend access behind a Mutex on render/tick/hot-swap paths.
unsafe impl Send for LoadedBackend {}

impl LoadedBackend {
    pub fn load(id: &str, dll_path: &Path) -> Result<Self, String> {
        let lib = unsafe { Library::new(dll_path) }
            .map_err(|e| format!("failed to load {}: {e}", dll_path.display()))?;

        let create_fn: CreateAlertBackendFn = unsafe {
            let sym: Symbol<CreateAlertBackendFn> = lib
                .get(b"create_alert_backend\0")
                .map_err(|e| format!("missing create_alert_backend in {}: {e}", dll_path.display()))?;
            *sym
        };
        let destroy_vtable_fn: DestroyAlertBackendVTableFn = unsafe {
            let sym: Symbol<DestroyAlertBackendVTableFn> = lib
                .get(b"destroy_alert_backend_vtable\0")
                .map_err(|e| format!("missing destroy_alert_backend_vtable: {e}"))?;
            *sym
        };

        let vtable = unsafe { create_fn() };
        if vtable.is_null() {
            return Err("create_alert_backend returned null".to_string());
        }

        let abi_ver = unsafe { (*vtable).abi_version };
        let struct_size = unsafe { (*vtable).struct_size } as usize;
        let expected_size = std::mem::size_of::<AlertBackendVTable>();
        if abi_ver != ALERT_BACKEND_ABI_VERSION || struct_size < expected_size {
            unsafe {
                destroy_vtable_fn(vtable);
            }
            return Err(format!(
                "ABI version/size mismatch: expected v{ALERT_BACKEND_ABI_VERSION} ({expected_size}B), got v{abi_ver} ({struct_size}B). Re-run BetterAlerts-Setup.exe to update."
            ));
        }

        Ok(Self {
            id: id.to_string(),
            dll_path: dll_path.to_path_buf(),
            vtable,
            destroy_vtable_fn,
            _lib: lib,
            initialized: false,
        })
    }

    pub fn vtable(&self) -> &AlertBackendVTable {
        unsafe { &*self.vtable }
    }

    pub fn is_initialized(&self) -> bool {
        self.initialized
    }

    pub fn init(
        &mut self,
        d3d11_device_ptr: *mut c_void,
        width: u32,
        height: u32,
        target_fps: u32,
    ) -> i32 {
        let vt = self.vtable();
        let rc = (vt.init)(vt.instance, d3d11_device_ptr, width, height, target_fps);
        self.initialized = rc == ALERT_OK;
        rc
    }

    pub fn capabilities(&self) -> Option<AlertBackendCapabilities> {
        let vt = self.vtable();
        let mut caps = AlertBackendCapabilities::default();
        let rc = (vt.get_capabilities)(vt.instance, &mut caps);
        if rc == ALERT_OK {
            Some(caps)
        } else {
            None
        }
    }

    pub fn set_filter_json(&self, filter_json: &str) -> i32 {
        let Ok(cstr) = std::ffi::CString::new(filter_json.replace('\0', "")) else {
            return -1;
        };
        let vt = self.vtable();
        (vt.set_filter_json)(vt.instance, cstr.as_ptr())
    }

    pub fn poll_captured_alert(&self) -> Option<String> {
        let vt = self.vtable();
        let mut buf = [0u8; 2048];
        let n = (vt.poll_captured_alert)(vt.instance, buf.as_mut_ptr(), buf.len() as u32);
        if n > 0 {
            let len = (n as usize).min(buf.len());
            Some(String::from_utf8_lossy(&buf[..len]).into_owned())
        } else {
            None
        }
    }
}

impl Drop for LoadedBackend {
    fn drop(&mut self) {
        if !self.vtable.is_null() {
            unsafe {
                let inst = (*self.vtable).instance;
                if !inst.is_null() {
                    ((*self.vtable).destroy)(inst);
                }
                (self.destroy_vtable_fn)(self.vtable);
                self.vtable = std::ptr::null_mut();
            }
        }
    }
}

pub fn backends_root_dir() -> PathBuf {
    if let Ok(appdata) = std::env::var("APPDATA") {
        PathBuf::from(appdata)
            .join("slobs-client")
            .join("alert-backends")
    } else {
        std::env::temp_dir().join("slobs-alert-backends")
    }
}

/// Discovers installed backends from `%APPDATA%\slobs-client\alert-backends\<id>\`
/// and alongside `host_dir` (e.g. build output or plugin dir).
pub fn discover_backends(
    appdata_root: &Path,
    host_dir: Option<&Path>,
) -> Vec<DiscoveredBackend> {
    let mut map: BTreeMap<String, DiscoveredBackend> = BTreeMap::new();

    if let Some(dir) = host_dir {
        scan_flat_dir(dir, &mut map);
    }

    if appdata_root.exists() {
        if let Ok(entries) = fs::read_dir(appdata_root) {
            for entry in entries.flatten() {
                let p = entry.path();
                if !p.is_dir() {
                    continue;
                }
                let folder_id = entry.file_name().to_string_lossy().into_owned();
                if let Some(dll) = find_backend_dll_in_dir(&p) {
                    let ver_info = read_version_json(&p.join("version.json"));
                    let id = ver_info
                        .as_ref()
                        .map(|v| v.id.clone())
                        .unwrap_or(folder_id);
                    let version = ver_info
                        .as_ref()
                        .map(|v| v.version.clone())
                        .unwrap_or_else(|| "0.1.0".to_string());
                    let display_name = ver_info
                        .and_then(|v| v.display_name)
                        .unwrap_or_else(|| id.clone());
                    map.insert(
                        id.clone(),
                        DiscoveredBackend {
                            id,
                            display_name,
                            version,
                            dll_path: dll,
                        },
                    );
                }
            }
        }
    }

    map.into_values().collect()
}

fn scan_flat_dir(dir: &Path, out: &mut BTreeMap<String, DiscoveredBackend>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        let Some(fname) = p.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if fname.starts_with("backend_") && fname.ends_with(".dll") {
            let id = fname
                .trim_start_matches("backend_")
                .trim_end_matches(".dll")
                .replace('_', "-");
            let (display_name, version) = probe_dll_metadata(&p)
                .unwrap_or_else(|| (id.clone(), "0.1.0".to_string()));
            out.insert(
                id.clone(),
                DiscoveredBackend {
                    id,
                    display_name,
                    version,
                    dll_path: p,
                },
            );
        }
    }
}

fn probe_dll_metadata(dll: &Path) -> Option<(String, String)> {
    let loaded = LoadedBackend::load("probe", dll).ok()?;
    let caps = loaded.capabilities()?;
    Some((
        read_c_buf(&caps.display_name),
        read_c_buf(&caps.version),
    ))
}

fn find_backend_dll_in_dir(dir: &Path) -> Option<PathBuf> {
    let entries = fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_file() {
            if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                if name.starts_with("backend_") && name.ends_with(".dll") {
                    return Some(p);
                }
            }
        }
    }
    None
}

pub fn read_version_json(path: &Path) -> Option<InstalledVersionInfo> {
    let text = fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

pub fn write_version_json(path: &Path, info: &InstalledVersionInfo) -> Result<(), String> {
    let json = serde_json::to_string_pretty(info).map_err(|e| e.to_string())?;
    fs::write(path, json).map_err(|e| format!("failed writing version.json: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovers_backend_in_appdata_layout() {
        let root = std::env::temp_dir().join(format!("slobs_loader_test_{}", std::process::id()));
        let mod_dir = root.join("mpv-pro");
        fs::create_dir_all(&mod_dir).unwrap();
        fs::write(mod_dir.join("backend_mpv_pro.dll"), b"dummy").unwrap();
        write_version_json(
            &mod_dir.join("version.json"),
            &InstalledVersionInfo {
                id: "mpv-pro".into(),
                version: "1.4.2".into(),
                display_name: Some("libmpv Pro".into()),
            },
        )
        .unwrap();

        let found = discover_backends(&root, None);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, "mpv-pro");
        assert_eq!(found[0].version, "1.4.2");
        assert_eq!(found[0].display_name, "libmpv Pro");

        let _ = fs::remove_dir_all(&root);
    }
}
