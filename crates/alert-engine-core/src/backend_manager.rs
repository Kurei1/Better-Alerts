use crate::alert_client::SHARED_RUNTIME;
use crate::asset_cache::verify_file_sha256;
use crate::backend_loader::{
    backends_root_dir, discover_backends, write_version_json, DiscoveredBackend,
    InstalledVersionInfo,
};
use alert_backend_abi::ALERT_BACKEND_ABI_VERSION;
use futures_util::StreamExt;
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use zip::ZipArchive;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BackendManifestEntry {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub size_bytes: u64,
    #[serde(default)]
    pub download_url: String,
    #[serde(default)]
    pub sha256: String,
    #[serde(default = "default_abi_version")]
    pub abi_version: u32,
}

fn default_abi_version() -> u32 {
    ALERT_BACKEND_ABI_VERSION
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackendManifest {
    #[serde(default = "default_abi_version")]
    pub schema_version: u32,
    pub backends: Vec<BackendManifestEntry>,
}

impl Default for BackendManifest {
    fn default() -> Self {
        Self {
            schema_version: 1,
            backends: vec![
                BackendManifestEntry {
                    id: "test-pattern".into(),
                    name: "Built-in D3D11 Test Pattern".into(),
                    version: "0.1.0".into(),
                    description: "Zero-dependency D3D11 premultiplied RGBA + chime test engine".into(),
                    size_bytes: 512_000,
                    download_url: String::new(),
                    sha256: String::new(),
                    abi_version: ALERT_BACKEND_ABI_VERSION,
                },
                BackendManifestEntry {
                    id: "webview2-gpu".into(),
                    name: "Edge WebView2 GPU (100% Web Fidelity)".into(),
                    version: "0.1.0".into(),
                    description: "GPU-accelerated Edge WebView2 + WGC DirectComposition zero-copy browser renderer".into(),
                    size_bytes: 600_000,
                    download_url: String::new(),
                    sha256: String::new(),
                    abi_version: ALERT_BACKEND_ABI_VERSION,
                },
                BackendManifestEntry {
                    id: "mpv-pro".into(),
                    name: "libmpv Pro Engine (VP9 / ProRes / ASS)".into(),
                    version: "0.1.0".into(),
                    description: "Hardware-decoded WebM VP9+Alpha, ProRes 4444, and styled .ass overlays".into(),
                    size_bytes: 28_500_000,
                    download_url: String::new(),
                    sha256: String::new(),
                    abi_version: ALERT_BACKEND_ABI_VERSION,
                },
                BackendManifestEntry {
                    id: "ffmpeg-raw".into(),
                    name: "FFmpeg D3D11VA Raw".into(),
                    version: "1.1.0".into(),
                    description: "Ultra-low-latency HAP/DXV/HEVC alpha video clips".into(),
                    size_bytes: 18_200_000,
                    download_url: String::new(),
                    sha256: String::new(),
                    abi_version: ALERT_BACKEND_ABI_VERSION,
                },
                BackendManifestEntry {
                    id: "skia-motion".into(),
                    name: "Skia / Lottie Vector & Shaders".into(),
                    version: "1.0.0".into(),
                    description: "Resolution-independent 120 FPS vector animations & HLSL shaders".into(),
                    size_bytes: 14_000_000,
                    download_url: String::new(),
                    sha256: String::new(),
                    abi_version: ALERT_BACKEND_ABI_VERSION,
                },
                BackendManifestEntry {
                    id: "ultralight-lite".into(),
                    name: "Ultralight GPU WebCore".into(),
                    version: "1.0.0".into(),
                    description: "Lightweight GPU HTML/CSS/JS alert renderer without CEF OSR".into(),
                    size_bytes: 24_000_000,
                    download_url: String::new(),
                    sha256: String::new(),
                    abi_version: ALERT_BACKEND_ABI_VERSION,
                },
            ],
        }
    }
}

pub type HotSwapCallback = Arc<dyn Fn(&str, bool) + Send + Sync>;

pub struct BackendManager {
    appdata_root: PathBuf,
    host_dir: Option<PathBuf>,
    manifest: Arc<RwLock<BackendManifest>>,
    status_text: Arc<RwLock<String>>,
    busy: Arc<RwLock<bool>>,
    on_ui_refresh: Arc<dyn Fn() + Send + Sync>,
}

impl BackendManager {
    pub fn new(host_dir: Option<PathBuf>, on_ui_refresh: Arc<dyn Fn() + Send + Sync>) -> Self {
        Self {
            appdata_root: backends_root_dir(),
            host_dir,
            manifest: Arc::new(RwLock::new(BackendManifest::default())),
            status_text: Arc::new(RwLock::new("Ready".to_string())),
            busy: Arc::new(RwLock::new(false)),
            on_ui_refresh,
        }
    }

    pub fn with_roots(
        appdata_root: PathBuf,
        host_dir: Option<PathBuf>,
        on_ui_refresh: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        Self {
            appdata_root,
            host_dir,
            manifest: Arc::new(RwLock::new(BackendManifest::default())),
            status_text: Arc::new(RwLock::new("Ready".to_string())),
            busy: Arc::new(RwLock::new(false)),
            on_ui_refresh,
        }
    }

    pub fn installed_backends(&self) -> Vec<DiscoveredBackend> {
        discover_backends(&self.appdata_root, self.host_dir.as_deref())
    }

    pub fn manifest_entries(&self) -> Vec<BackendManifestEntry> {
        self.manifest.read().backends.clone()
    }

    pub fn status_for(&self, backend_id: &str) -> String {
        if *self.busy.read() {
            return self.status_text.read().clone();
        }
        let installed = self.installed_backends();
        let local = installed.iter().find(|b| b.id == backend_id);
        let remote = self
            .manifest
            .read()
            .backends
            .iter()
            .find(|b| b.id == backend_id)
            .cloned();

        match (local, remote) {
            (None, Some(r)) if r.download_url.is_empty() => {
                "Not Installed (No remote download URL configured in manifest)".to_string()
            }
            (None, _) => "Not Installed".to_string(),
            (Some(l), Some(r)) if is_newer_version(&r.version, &l.version) => {
                format!("Update Available (v{} -> v{})", l.version, r.version)
            }
            (Some(l), _) => format!("Installed — Up to Date (v{})", l.version),
        }
    }

    pub fn can_install(&self, backend_id: &str) -> bool {
        if *self.busy.read() {
            return false;
        }
        let is_installed = self.installed_backends().iter().any(|b| b.id == backend_id);
        let has_url = self
            .manifest
            .read()
            .backends
            .iter()
            .find(|b| b.id == backend_id)
            .is_some_and(|e| !e.download_url.trim().is_empty());
        !is_installed && has_url
    }

    pub fn can_update(&self, backend_id: &str) -> bool {
        if *self.busy.read() {
            return false;
        }
        let installed = self.installed_backends();
        let Some(local) = installed.iter().find(|b| b.id == backend_id) else {
            return false;
        };
        let Some(remote) = self
            .manifest
            .read()
            .backends
            .iter()
            .find(|b| b.id == backend_id)
            .cloned()
        else {
            return false;
        };
        !remote.download_url.trim().is_empty() && is_newer_version(&remote.version, &local.version)
    }

    pub fn can_remove(&self, backend_id: &str, active_backend_id: &str) -> bool {
        if *self.busy.read() || backend_id == active_backend_id {
            return false;
        }
        self.appdata_root.join(backend_id).exists()
    }

    pub fn refresh_manifest_async(&self, manifest_url: String) {
        if manifest_url.trim().is_empty() {
            *self.status_text.write() =
                "Manifest URL is empty — showing built-in catalog".to_string();
            (self.on_ui_refresh)();
            return;
        }
        if *self.busy.read() {
            return;
        }
        *self.busy.write() = true;
        *self.status_text.write() = "Checking manifest...".to_string();
        (self.on_ui_refresh)();

        let manifest_lock = Arc::clone(&self.manifest);
        let status_lock = Arc::clone(&self.status_text);
        let busy_lock = Arc::clone(&self.busy);
        let refresh = Arc::clone(&self.on_ui_refresh);

        SHARED_RUNTIME.spawn(async move {
            let client = reqwest::Client::builder()
                .user_agent("SlobsAlertEngine/0.1")
                .build()
                .unwrap_or_else(|_| reqwest::Client::new());

            match client.get(manifest_url.trim()).send().await {
                Ok(resp) if resp.status().is_success() => {
                    match resp.json::<BackendManifest>().await {
                        Ok(parsed) => {
                            *manifest_lock.write() = parsed;
                            *status_lock.write() = "Manifest updated".to_string();
                        }
                        Err(e) => {
                            *status_lock.write() = format!("Invalid manifest JSON: {e}");
                        }
                    }
                }
                Ok(resp) => {
                    *status_lock.write() = format!("Manifest HTTP {}", resp.status().as_u16());
                }
                Err(e) => {
                    *status_lock.write() = format!("Manifest fetch failed: {e}");
                }
            }
            *busy_lock.write() = false;
            refresh();
        });
    }

    pub fn install_or_update_async(
        &self,
        backend_id: String,
        active_backend_id: String,
        hot_swap: HotSwapCallback,
    ) {
        if *self.busy.read() {
            return;
        }
        let Some(entry) = self
            .manifest
            .read()
            .backends
            .iter()
            .find(|b| b.id == backend_id)
            .cloned()
        else {
            return;
        };
        if entry.download_url.trim().is_empty() {
            *self.status_text.write() = "No download URL in manifest".to_string();
            (self.on_ui_refresh)();
            return;
        }

        *self.busy.write() = true;
        *self.status_text.write() = "Downloading: 0%...".to_string();
        (self.on_ui_refresh)();

        let root = self.appdata_root.clone();
        let status_lock = Arc::clone(&self.status_text);
        let busy_lock = Arc::clone(&self.busy);
        let refresh = Arc::clone(&self.on_ui_refresh);
        let is_active = backend_id == active_backend_id;

        SHARED_RUNTIME.spawn(async move {
            let res = download_verify_and_stage(&entry, &root, &status_lock, &refresh).await;
            match res {
                Ok(staged_dir) => {
                    if is_active {
                        // Unload active DLL before replacing files on Windows
                        hot_swap(&entry.id, true);
                    }
                    match atomic_swap_directory(&staged_dir, &root.join(&entry.id), &entry) {
                        Ok(()) => {
                            *status_lock.write() =
                                format!("Installed {} v{}", entry.id, entry.version);
                            if is_active {
                                hot_swap(&entry.id, false);
                            }
                        }
                        Err(e) => {
                            *status_lock.write() = format!("Swap failed (rolled back): {e}");
                            if is_active {
                                hot_swap(&entry.id, false);
                            }
                        }
                    }
                }
                Err(e) => {
                    *status_lock.write() = format!("Install failed: {e}");
                }
            }
            *busy_lock.write() = false;
            refresh();
        });
    }

    pub fn remove_backend(&self, backend_id: &str, active_backend_id: &str) -> Result<(), String> {
        if backend_id == active_backend_id {
            return Err("Cannot remove the currently active backend".to_string());
        }
        let dir = self.appdata_root.join(backend_id);
        if dir.exists() {
            fs::remove_dir_all(&dir).map_err(|e| format!("failed removing backend: {e}"))?;
        }
        *self.status_text.write() = format!("Removed {backend_id}");
        (self.on_ui_refresh)();
        Ok(())
    }
}

async fn download_verify_and_stage(
    entry: &BackendManifestEntry,
    root: &Path,
    status_lock: &Arc<RwLock<String>>,
    refresh: &Arc<dyn Fn() + Send + Sync>,
) -> Result<PathBuf, String> {
    if entry.abi_version != ALERT_BACKEND_ABI_VERSION {
        return Err(format!(
            "Incompatible ABI v{} (host requires v{})",
            entry.abi_version, ALERT_BACKEND_ABI_VERSION
        ));
    }

    let client = reqwest::Client::builder()
        .user_agent("SlobsAlertEngine/0.1")
        .build()
        .unwrap_or_else(|_| reqwest::Client::new());

    let resp = client
        .get(&entry.download_url)
        .send()
        .await
        .map_err(|e| format!("download failed: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status().as_u16()));
    }

    let total = resp.content_length().unwrap_or(entry.size_bytes).max(1);
    let zip_path = std::env::temp_dir().join(format!("slobs_backend_{}.zip", entry.id));
    let mut file = fs::File::create(&zip_path).map_err(|e| e.to_string())?;

    let mut downloaded = 0u64;
    let mut last_pct = 0u64;
    let mut stream = resp.bytes_stream();
    while let Some(chunk_res) = stream.next().await {
        let chunk = chunk_res.map_err(|e| e.to_string())?;
        file.write_all(&chunk).map_err(|e| e.to_string())?;
        downloaded += chunk.len() as u64;
        let pct = ((downloaded * 100) / total).min(100);
        if pct >= last_pct + 5 || pct == 100 {
            last_pct = pct;
            *status_lock.write() = format!("Downloading: {pct}%...");
            refresh();
        }
    }
    file.flush().map_err(|e| e.to_string())?;
    drop(file);

    if !entry.sha256.trim().is_empty() {
        let ok = verify_file_sha256(&zip_path, &entry.sha256)?;
        if !ok {
            let _ = fs::remove_file(&zip_path);
            return Err("SHA-256 verification failed".to_string());
        }
    }

    let staging = root.join(format!(".staging_{}", entry.id));
    if staging.exists() {
        let _ = fs::remove_dir_all(&staging);
    }
    fs::create_dir_all(&staging).map_err(|e| e.to_string())?;

    extract_zip(&zip_path, &staging)?;
    let _ = fs::remove_file(&zip_path);
    Ok(staging)
}

fn extract_zip(zip_path: &Path, dest: &Path) -> Result<(), String> {
    let f = fs::File::open(zip_path).map_err(|e| e.to_string())?;
    let mut archive = ZipArchive::new(f).map_err(|e| format!("invalid zip archive: {e}"))?;
    for i in 0..archive.len() {
        let mut item = archive.by_index(i).map_err(|e| e.to_string())?;
        let Some(rel) = item.enclosed_name().map(|p| p.to_path_buf()) else {
            continue;
        };
        let out_path = dest.join(rel);
        if item.is_dir() {
            fs::create_dir_all(&out_path).map_err(|e| e.to_string())?;
        } else {
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            let mut out_file = fs::File::create(&out_path).map_err(|e| e.to_string())?;
            let mut buf = [0u8; 8192];
            loop {
                let n = item.read(&mut buf).map_err(|e| e.to_string())?;
                if n == 0 {
                    break;
                }
                out_file.write_all(&buf[..n]).map_err(|e| e.to_string())?;
            }
        }
    }
    Ok(())
}

fn atomic_swap_directory(
    staging: &Path,
    target: &Path,
    entry: &BackendManifestEntry,
) -> Result<(), String> {
    let backup = target.with_file_name(format!(".backup_{}", entry.id));
    if backup.exists() {
        let _ = fs::remove_dir_all(&backup);
    }

    let had_existing = target.exists();
    if had_existing {
        fs::rename(target, &backup).map_err(|e| format!("backup rename failed: {e}"))?;
    }

    if let Err(e) = fs::rename(staging, target) {
        if had_existing && backup.exists() {
            let _ = fs::rename(&backup, target);
        }
        return Err(format!("staging commit failed: {e}"));
    }

    if let Err(e) = write_version_json(
        &target.join("version.json"),
        &InstalledVersionInfo {
            id: entry.id.clone(),
            version: entry.version.clone(),
            display_name: Some(entry.name.clone()),
        },
    ) {
        let _ = fs::remove_dir_all(target);
        if had_existing && backup.exists() {
            let _ = fs::rename(&backup, target);
        }
        return Err(e);
    }

    if backup.exists() {
        let _ = fs::remove_dir_all(&backup);
    }
    Ok(())
}

pub fn is_newer_version(remote: &str, local: &str) -> bool {
    let parse = |s: &str| -> (u64, u64, u64) {
        let clean = s.trim().trim_start_matches('v');
        let mut parts = clean.split('.').map(|p| p.parse::<u64>().unwrap_or(0));
        (
            parts.next().unwrap_or(0),
            parts.next().unwrap_or(0),
            parts.next().unwrap_or(0),
        )
    };
    parse(remote) > parse(local)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_comparison_works() {
        assert!(is_newer_version("1.5.0", "1.4.2"));
        assert!(is_newer_version("v2.0.0", "1.9.9"));
        assert!(!is_newer_version("1.4.2", "1.4.2"));
        assert!(!is_newer_version("1.3.0", "1.4.2"));
    }

    #[test]
    fn atomic_swap_preserves_version_json() {
        let root = std::env::temp_dir().join(format!("slobs_swap_test_{}", std::process::id()));
        let staging = root.join(".staging_demo");
        let target = root.join("demo");
        fs::create_dir_all(&staging).unwrap();
        fs::write(staging.join("backend_demo.dll"), b"new_bytes").unwrap();

        let entry = BackendManifestEntry {
            id: "demo".into(),
            name: "Demo".into(),
            version: "1.2.0".into(),
            ..Default::default()
        };
        atomic_swap_directory(&staging, &target, &entry).unwrap();
        assert!(target.join("backend_demo.dll").exists());
        assert!(target.join("version.json").exists());

        let _ = fs::remove_dir_all(&root);
    }
}
