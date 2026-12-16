use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

pub const PLUGIN_NAME: &str = "Better Alerts";
pub const PLUGIN_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const GITHUB_REPO: &str = "Kurei1/Better-Alerts";
pub const GITHUB_REPO_URL: &str = "https://github.com/Kurei1/Better-Alerts";
pub const GITHUB_RELEASES_API: &str =
    "https://api.github.com/repos/Kurei1/Better-Alerts/releases/latest";
pub const GITHUB_RELEASES_PAGE: &str = "https://github.com/Kurei1/Better-Alerts/releases";
pub const SUPPORT_DEV_URL: &str = "https://kurei.kureiuser.workers.dev";
pub const MEMBER_REGISTER_URL: &str = "https://kurei.kureiuser.workers.dev/api/member-register";
pub const MEMBER_APP_ID: &str = "better-alerts";

fn default_true() -> bool {
    true
}

/// Global settings for Better Alerts persisted in `settings.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GlobalPluginSettings {
    #[serde(default = "default_true")]
    pub force_gpu: bool,
    #[serde(default = "default_true")]
    pub disable_background_throttling: bool,
    #[serde(default = "default_true")]
    pub allow_autoplay: bool,
    #[serde(default = "default_true")]
    pub enable_media_cache: bool,
    #[serde(default)]
    pub extra_browser_args: String,
}

impl Default for GlobalPluginSettings {
    fn default() -> Self {
        Self {
            force_gpu: true,
            disable_background_throttling: true,
            allow_autoplay: true,
            enable_media_cache: true,
            extra_browser_args: String::new(),
        }
    }
}

impl GlobalPluginSettings {
    /// Builds the Chromium/WebView2 command-line argument string from these settings.
    pub fn build_browser_arguments(&self) -> String {
        let mut args: Vec<&str> = Vec::new();
        if self.allow_autoplay {
            args.push("--autoplay-policy=no-user-gesture-required");
        }
        if self.disable_background_throttling {
            args.push("--disable-background-timer-throttling");
            args.push("--disable-renderer-backgrounding");
            args.push("--disable-backgrounding-occluded-windows");
        }
        if self.force_gpu {
            args.push("--ignore-gpu-blocklist");
        }
        let extra = self.extra_browser_args.trim();
        if !extra.is_empty() {
            args.push(extra);
        }
        args.join(" ")
    }
}

/// Result returned by [`check_for_updates`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateCheckResult {
    UpToDate {
        current_version: String,
        latest_version: String,
    },
    UpdateAvailable {
        current_version: String,
        latest_version: String,
        url: String,
    },
    Error(String),
}

/// Target streaming host application for Better Alerts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HostApp {
    Streamlabs,
    Obs,
}

impl HostApp {
    pub fn id(self) -> &'static str {
        match self {
            HostApp::Streamlabs => "streamlabs",
            HostApp::Obs => "obs",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            HostApp::Streamlabs => "Streamlabs Desktop",
            HostApp::Obs => "OBS Studio",
        }
    }

    /// Detects whether `alert-engine-host.dll` was loaded by Streamlabs Desktop or OBS Studio.
    pub fn detect_from_dll_path(dll_path: &Path) -> Self {
        if crate::slobs_ui_patcher::find_streamlabs_root(dll_path).is_some() {
            return HostApp::Streamlabs;
        }
        let lower = dll_path.to_string_lossy().to_ascii_lowercase();
        if lower.contains("streamlabs") || lower.contains("obs-studio-node") {
            HostApp::Streamlabs
        } else {
            HostApp::Obs
        }
    }
}

/// Persisted installer preferences so `BetterAlerts-Setup.exe` remembers the last selected target
/// and post-install actions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SetupStatePref {
    pub last_mode: Option<HostApp>,
    pub streamlabs_dir: Option<String>,
    pub obs_dir: Option<String>,
    #[serde(default = "default_true")]
    pub open_app_after_install: bool,
    #[serde(default = "default_true")]
    pub close_setup_after_install: bool,
    #[serde(default)]
    pub member_registered: bool,
}

impl Default for SetupStatePref {
    fn default() -> Self {
        Self {
            last_mode: None,
            streamlabs_dir: None,
            obs_dir: None,
            open_app_after_install: true,
            close_setup_after_install: true,
            member_registered: false,
        }
    }
}

/// Smart initial mode rule:
/// - Installed only in Streamlabs -> Streamlabs
/// - Installed only in OBS -> OBS
/// - Installed in both -> last selected mode (defaults to Streamlabs)
/// - Installed in neither -> Streamlabs
pub fn choose_initial_host_app(
    slobs_installed: bool,
    obs_installed: bool,
    last_mode: Option<HostApp>,
) -> HostApp {
    match (slobs_installed, obs_installed) {
        (true, false) => HostApp::Streamlabs,
        (false, true) => HostApp::Obs,
        (true, true) => last_mode.unwrap_or(HostApp::Streamlabs),
        (false, false) => HostApp::Streamlabs,
    }
}

pub fn better_alerts_root_dir() -> PathBuf {
    if let Ok(appdata) = std::env::var("APPDATA") {
        PathBuf::from(appdata).join("better-alerts")
    } else {
        std::env::temp_dir().join("better-alerts")
    }
}

pub fn app_root_dir(app: HostApp) -> PathBuf {
    better_alerts_root_dir().join(app.id())
}

pub fn backend_dir_path_for(app: HostApp) -> PathBuf {
    app_root_dir(app).join("webview2-gpu")
}

pub fn userdata_dir_path_for(app: HostApp) -> PathBuf {
    backend_dir_path_for(app).join("userdata")
}

pub fn media_cache_dir_path_for(app: HostApp) -> PathBuf {
    backend_dir_path_for(app).join("media-cache")
}

pub fn media_cache_stats_at(dir: &Path) -> (usize, u64) {
    let Ok(entries) = fs::read_dir(dir) else {
        return (0, 0);
    };
    let mut count = 0usize;
    let mut total_bytes = 0u64;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.extension().and_then(|e| e.to_str()) == Some("bin") {
            if let Ok(meta) = entry.metadata() {
                count += 1;
                total_bytes = total_bytes.saturating_add(meta.len());
            }
        }
    }
    (count, total_bytes)
}

pub fn media_cache_stats_for(app: HostApp) -> (usize, u64) {
    media_cache_stats_at(&media_cache_dir_path_for(app))
}

pub fn clear_media_cache_at(dir: &Path) -> Result<(usize, u64), String> {
    if !dir.exists() {
        return Ok((0, 0));
    }
    let mut removed_bins = 0usize;
    let mut freed_bytes = 0u64;
    let entries = fs::read_dir(dir)
        .map_err(|e| format!("Failed reading {}: {e}", dir.display()))?;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_file() {
            let is_bin = p.extension().and_then(|e| e.to_str()) == Some("bin");
            let len = entry.metadata().map(|m| m.len()).unwrap_or(0);
            if fs::remove_file(&p).is_ok() && is_bin {
                removed_bins += 1;
                freed_bytes = freed_bytes.saturating_add(len);
            }
        } else if p.is_dir() {
            let _ = fs::remove_dir_all(&p);
        }
    }
    Ok((removed_bins, freed_bytes))
}

pub fn settings_file_path_for(app: HostApp) -> PathBuf {
    app_root_dir(app).join("settings.json")
}

pub fn setup_state_file_path() -> PathBuf {
    better_alerts_root_dir().join("setup-state.json")
}

pub fn load_setup_state() -> SetupStatePref {
    match fs::read_to_string(setup_state_file_path()) {
        Ok(raw) => serde_json::from_str(&raw).unwrap_or_default(),
        Err(_) => SetupStatePref::default(),
    }
}

pub fn save_setup_state(pref: &SetupStatePref) -> Result<(), String> {
    let path = setup_state_file_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Failed creating {}: {e}", parent.display()))?;
    }
    let json = serde_json::to_string_pretty(pref)
        .map_err(|e| format!("Failed serializing setup state: {e}"))?;
    fs::write(&path, json).map_err(|e| format!("Failed writing {}: {e}", path.display()))
}

pub fn data_dir_path() -> PathBuf {
    backend_dir_path_for(HostApp::Streamlabs)
}

pub fn userdata_dir_path() -> PathBuf {
    userdata_dir_path_for(HostApp::Streamlabs)
}

pub fn settings_file_path() -> PathBuf {
    settings_file_path_for(HostApp::Streamlabs)
}

pub fn load_global_settings_for(app: HostApp) -> GlobalPluginSettings {
    load_global_settings_from(&settings_file_path_for(app))
}

pub fn load_global_settings() -> GlobalPluginSettings {
    load_global_settings_for(HostApp::Streamlabs)
}

pub fn load_global_settings_from(path: &PathBuf) -> GlobalPluginSettings {
    match fs::read_to_string(path) {
        Ok(raw) => serde_json::from_str(&raw).unwrap_or_default(),
        Err(_) => GlobalPluginSettings::default(),
    }
}

pub fn save_global_settings_for(
    app: HostApp,
    settings: &GlobalPluginSettings,
) -> Result<(), String> {
    save_global_settings_to(&settings_file_path_for(app), settings)
}

pub fn save_global_settings(settings: &GlobalPluginSettings) -> Result<(), String> {
    save_global_settings_for(HostApp::Streamlabs, settings)
}

pub fn save_global_settings_to(
    path: &PathBuf,
    settings: &GlobalPluginSettings,
) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Failed creating settings directory {}: {e}", parent.display()))?;
    }
    let json = serde_json::to_string_pretty(settings)
        .map_err(|e| format!("Failed serializing settings: {e}"))?;
    fs::write(path, json).map_err(|e| format!("Failed writing {}: {e}", path.display()))
}

pub fn reset_global_settings_for(app: HostApp) -> Result<GlobalPluginSettings, String> {
    let defaults = GlobalPluginSettings::default();
    save_global_settings_for(app, &defaults)?;
    Ok(defaults)
}

pub fn reset_global_settings() -> Result<GlobalPluginSettings, String> {
    reset_global_settings_for(HostApp::Streamlabs)
}

/// Deletes local media cache and WebView2 cache/userdata folders for `app`.
pub fn clear_webview2_cache_for(app: HostApp) -> Result<usize, String> {
    let (media_removed, _) = clear_media_cache_at(&media_cache_dir_path_for(app))?;
    match clear_webview2_cache_at(&userdata_dir_path_for(app)) {
        Ok(wv_removed) => Ok(media_removed + wv_removed),
        Err(e) => {
            if media_removed > 0 {
                Ok(media_removed)
            } else {
                Err(e)
            }
        }
    }
}

/// Deletes WebView2 cache/userdata folders under `userdata_dir_path()` when unlocked.
pub fn clear_webview2_cache() -> Result<usize, String> {
    clear_webview2_cache_for(HostApp::Streamlabs)
}

pub fn clear_webview2_cache_at(dir: &PathBuf) -> Result<usize, String> {
    if !dir.exists() {
        return Ok(0);
    }
    let mut removed = 0usize;
    let mut locked = 0usize;
    let entries = fs::read_dir(dir)
        .map_err(|e| format!("Failed reading {}: {e}", dir.display()))?;
    for entry in entries.flatten() {
        let p = entry.path();
        let res = if p.is_dir() {
            fs::remove_dir_all(&p)
        } else {
            fs::remove_file(&p)
        };
        if res.is_ok() {
            removed += 1;
        } else {
            locked += 1;
        }
    }
    if locked > 0 && removed == 0 {
        return Err(
            "Cache files are in use by WebView2; close or restart the streaming app first.".into(),
        );
    }
    Ok(removed)
}

#[derive(Deserialize)]
struct GithubReleaseDto {
    tag_name: String,
    #[serde(default)]
    html_url: String,
}

pub fn check_for_updates() -> UpdateCheckResult {
    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => return UpdateCheckResult::Error(format!("Runtime init failed: {e}")),
    };

    rt.block_on(async {
        let client = match reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .user_agent(format!("BetterAlerts/{PLUGIN_VERSION}"))
            .build()
        {
            Ok(c) => c,
            Err(e) => return UpdateCheckResult::Error(format!("HTTP client error: {e}")),
        };

        let resp = match client.get(GITHUB_RELEASES_API).send().await {
            Ok(r) => r,
            Err(e) => return UpdateCheckResult::Error(format!("Request failed: {e}")),
        };

        if resp.status().as_u16() == 404 {
            return UpdateCheckResult::UpToDate {
                current_version: PLUGIN_VERSION.to_string(),
                latest_version: PLUGIN_VERSION.to_string(),
            };
        }
        if !resp.status().is_success() {
            return UpdateCheckResult::Error(format!("GitHub API returned HTTP {}", resp.status()));
        }

        let release: GithubReleaseDto = match resp.json().await {
            Ok(dto) => dto,
            Err(e) => return UpdateCheckResult::Error(format!("Invalid GitHub response: {e}")),
        };

        let latest_clean = release.tag_name.trim().trim_start_matches('v').to_string();
        if is_version_newer(&latest_clean, PLUGIN_VERSION) {
            let url = if release.html_url.trim().is_empty() {
                GITHUB_RELEASES_PAGE.to_string()
            } else {
                release.html_url
            };
            UpdateCheckResult::UpdateAvailable {
                current_version: PLUGIN_VERSION.to_string(),
                latest_version: latest_clean,
                url,
            }
        } else {
            UpdateCheckResult::UpToDate {
                current_version: PLUGIN_VERSION.to_string(),
                latest_version: latest_clean,
            }
        }
    })
}

/// Registers this install once via Cloudflare Worker, which hashes the client IP with SHA-256
/// and reads Cloudflare's 2-letter GeoIP country code for `app_members` deduplication.
/// Returns `true` on HTTP 2xx; never panics or blocks installation on network failure.
pub fn register_install_member() -> bool {
    let Ok(rt) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return false;
    };

    rt.block_on(async {
        let Ok(client) = reqwest::Client::builder()
            .timeout(Duration::from_secs(5))
            .user_agent("okhttp/4.12.0")
            .build()
        else {
            return false;
        };

        let Ok(resp) = client
            .post(MEMBER_REGISTER_URL)
            .json(&serde_json::json!({ "app_id": MEMBER_APP_ID }))
            .send()
            .await
        else {
            return false;
        };

        resp.status().is_success()
    })
}

pub fn is_version_newer(candidate: &str, current: &str) -> bool {
    match (parse_semver_triplet(candidate), parse_semver_triplet(current)) {
        (Some(cand), Some(cur)) => cand > cur,
        _ => false,
    }
}

fn parse_semver_triplet(s: &str) -> Option<(u64, u64, u64)> {
    let trimmed = s.trim().trim_start_matches(['v', 'V']);
    let main_part = trimmed.split(['-', '+']).next()?;
    let mut parts = main_part.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    Some((major, minor, patch))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn defaults_enable_all_performance_flags() {
        let def = GlobalPluginSettings::default();
        assert!(def.force_gpu);
        assert!(def.disable_background_throttling);
        assert!(def.allow_autoplay);
        assert!(def.enable_media_cache);
        assert!(def.extra_browser_args.is_empty());

        let args = def.build_browser_arguments();
        assert!(args.contains("--autoplay-policy=no-user-gesture-required"));
        assert!(args.contains("--disable-background-timer-throttling"));
        assert!(args.contains("--ignore-gpu-blocklist"));
    }

    #[test]
    fn save_load_and_reset_roundtrip() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("better_alerts_settings_{nanos}"));
        let path = dir.join("settings.json");

        let custom = GlobalPluginSettings {
            force_gpu: false,
            disable_background_throttling: true,
            allow_autoplay: false,
            enable_media_cache: false,
            extra_browser_args: "--mute-audio".into(),
        };
        save_global_settings_to(&path, &custom).unwrap();
        let loaded = load_global_settings_from(&path);
        assert_eq!(loaded, custom);
        assert_eq!(
            loaded.build_browser_arguments(),
            "--disable-background-timer-throttling --disable-renderer-backgrounding --disable-backgrounding-occluded-windows --mute-audio"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn semver_comparison_handles_v_prefix() {
        assert!(is_version_newer("v0.2.0", "0.1.0"));
        assert!(is_version_newer("1.0.0", "0.9.9"));
        assert!(!is_version_newer("v0.1.0", "0.1.0"));
        assert!(!is_version_newer("0.0.9", "0.1.0"));
    }

    #[test]
    fn smart_initial_mode_selection_and_per_app_paths() {
        assert_eq!(choose_initial_host_app(true, false, None), HostApp::Streamlabs);
        assert_eq!(choose_initial_host_app(true, false, Some(HostApp::Obs)), HostApp::Streamlabs);
        assert_eq!(choose_initial_host_app(false, true, None), HostApp::Obs);
        assert_eq!(choose_initial_host_app(false, true, Some(HostApp::Streamlabs)), HostApp::Obs);
        assert_eq!(choose_initial_host_app(true, true, None), HostApp::Streamlabs);
        assert_eq!(choose_initial_host_app(true, true, Some(HostApp::Obs)), HostApp::Obs);
        assert_eq!(choose_initial_host_app(false, false, Some(HostApp::Obs)), HostApp::Streamlabs);
        let default_pref = SetupStatePref::default();
        assert!(default_pref.open_app_after_install);
        assert!(default_pref.close_setup_after_install);

        assert_eq!(
            HostApp::detect_from_dll_path(Path::new(
                r"C:\Program Files\Streamlabs OBS\resources\app.asar.unpacked\node_modules\obs-studio-node\obs-plugins\64bit\alert-engine-host.dll"
            )),
            HostApp::Streamlabs
        );
        assert_eq!(
            HostApp::detect_from_dll_path(Path::new(
                r"C:\Program Files\obs-studio\obs-plugins\64bit\alert-engine-host.dll"
            )),
            HostApp::Obs
        );

        let slobs_cfg = settings_file_path_for(HostApp::Streamlabs);
        let obs_cfg = settings_file_path_for(HostApp::Obs);
        assert_ne!(slobs_cfg, obs_cfg);
        assert!(slobs_cfg.to_string_lossy().contains("streamlabs"));
        assert!(obs_cfg.to_string_lossy().contains("obs"));
    }

    #[test]
    fn media_cache_stats_and_clear_work() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("better_alerts_mcache_{nanos}"));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("aaa.bin"), vec![1u8; 2048]).unwrap();
        fs::write(dir.join("aaa.meta"), b"video/mp4").unwrap();
        fs::write(dir.join("bbb.bin"), vec![2u8; 1024]).unwrap();
        fs::write(dir.join("ccc.tmp.1"), vec![3u8; 512]).unwrap();

        assert_eq!(media_cache_stats_at(&dir), (2, 3072));
        let (removed, freed) = clear_media_cache_at(&dir).unwrap();
        assert_eq!(removed, 2);
        assert_eq!(freed, 3072);
        assert_eq!(media_cache_stats_at(&dir), (0, 0));
        let _ = fs::remove_dir_all(&dir);
    }
}
