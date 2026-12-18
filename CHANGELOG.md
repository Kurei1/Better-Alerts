# Changelog

All notable changes to **Better Alerts** are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

---

## [Unreleased]

- Nothing queued yet.

---

## [0.2.3] - 2026-12-18

### Added
- **Auto-Mute Hidden Layers & Inactive Scenes:** Hooked `libobs` `activate`, `deactivate`, `show`, and `hide` callbacks via `obs_source_showing` and `obs_source_active` so WebView2 sources in inactive scenes or hidden eye-off layers are muted automatically until shown.
- **"Shutdown source when not visible" Option:** Added a per-source checkbox below `Mute Audio` (also copied when using Streamlabs **Duplicate as Better Alert**) to unload hidden/inactive pages cleanly (`about:blank`) and reload automatically when visible again.
- **Automatic Update Check in Plugin Settings:** Opening **Open Plugin Settings** now checks GitHub Releases automatically in the background and highlights the update button as `Update (v...)` when a newer version is available.
- **Verified In-App Auto-Updater:** Clicking `Update (v...)` in either **Open Plugin Settings** or `BetterAlerts-Setup.exe` downloads the release installer into `%TEMP%\better-alerts-update\`, verifies its SHA-256 hash against the release `.sha256` checksum (enforcing HTTPS GitHub hosts on all redirects), hands off cleanly across the single-instance lock, launches the verified updater, and cleans up old temp installers on the next run.

---

## [0.2.2] - 2026-12-18

### Added
- **Streamlabs Right-Click → "Duplicate as Better Alert":** Right-clicking any `browser_source` or Streamlabs widget layer in Streamlabs Desktop shows **Duplicate as Better Alert**, creating `Better Alerts - <old layer name>` (`native_alert_player`) via worker IPC with its URL, dimensions, mute state, transform/crop/rotation, visibility, scale/blending settings, and scene placement preserved.
- **Single-Instance Setup Guard:** Launching `BetterAlerts-Setup.exe` while an instance is already open restores and focuses the existing installer window instead of opening a duplicate.

### Changed
- **Automatic Installer Update Check & One-Click Open/Close:** `BetterAlerts-Setup.exe` checks GitHub Releases automatically on launch, switches the button to `Update (v...)` when a newer release exists, and opens the release page then closes the old installer when clicked.

---

## [0.2.1] - 2026-12-18

### Fixed
- **Desktop Click-Blocking While Streaming App Is Open:** Moved the hidden off-screen WebView2 host window (`SlobsNativeAlertWebView2`) to `(-32000, -32000)` with `WS_DISABLED | WS_EX_TRANSPARENT | WS_EX_LAYERED` so `msedgewebview2.exe`'s companion `Chrome_WidgetWin_1` window no longer covers `(0, 0)–(1920, 1080)` and intercepts desktop mouse clicks while Streamlabs Desktop or OBS Studio is running.

---

## [0.2.0] - 2026-12-16

### Added
- **Persistent Per-App Local Media Cache:** Background WinHTTP downloader streams remote alert media (`http://`/`https://` video, audio, and animated images) to `%APPDATA%\better-alerts\<streamlabs|obs>\webview2-gpu\media-cache\` so subsequent triggers load offline from disk with full `200 OK` / `206 Partial Content` byte-range and CORS headers, even if the first trigger had slow internet.
- **Media Cache Status & Instant Clearing:** **Open Plugin Settings** displays the number and size of cached media files, and **Clear Cache** removes cached media immediately without waiting for app restart.

### Changed
- **Namespace-Separated Alert Routing (`evt:` vs `media:`):** Event-filtered layers (WebSocket / EventSource) skip DOM mutation/media observation completely for zero timer/DOM overhead, while DOM media layers suppress visuals and host audio uniformly without calling `el.pause()`.

### Fixed
- **Spurious Alert Captures & Blackout:** Removed `fetch()`/`XMLHttpRequest` hooks and generic JSON `fallbackPairs` fingerprinting that could capture widget metadata JSON and break Special/Normal layer playback.
- **Startup Synchronization & Late Iframes:** Hydrated `captured_alert_rules_json` on deferred `source_update`, hooked `FrameNavigationCompleted` + `__ba_req_filter` for dynamically loaded `<iframe>`s, and added `childDrivesSuppression` so `window.top` does not override iframe media visibility.

---

## [0.1.0] - 2026-12-16

### Added
- **WebView2 GPU Rendering Engine (`backend_webview2_gpu.dll`):** Hardware-accelerated Microsoft Edge WebView2 (`ICoreWebView2CompositionController`) rendered through DirectComposition and captured zero-copy via Windows Graphics Capture into a premultiplied-alpha (`OBS_EFFECT_PREMULTIPLIED_ALPHA`) D3D11 shared texture.
- **Native `libobs` Source Plugin (`alert-engine-host.dll`):** Exposes **Better Alerts** (`1920 × 1080` default canvas, configurable `128`–`3840` × `128`–`2160`) with `Alert URL`, `Width`, `Height`, `Mute Audio`, `Special Alert Layer` routing, `Reload Page`, `Open Plugin Settings`, and masked `Status`.
- **Special Alert Layer & Cross-Layer Auto-Blacklist:** Platform-agnostic WebSocket/EventSource alert fingerprint listener that lets users isolate specific alerts onto dedicated layers with clickable `×` pill tags while automatically suppressing them on normal layers sharing the same URL.
- **Dual-Target Installer & Uninstaller (`BetterAlerts-Setup.exe`):** Dark-mode Win32 UI supporting both **Streamlabs Desktop** and **OBS Studio**, smart initial mode selection, and clean per-app install/repair/uninstall.
- **Remembered Post-Install Options:** Side-by-side checkboxes (`Open <App> after installing` and `Close installer after installing`, both enabled by default) persisted in `%APPDATA%\better-alerts\setup-state.json`.
- **Per-App Settings & WebView2 Profiles:** Isolated configuration and Edge WebView2 user data under `%APPDATA%\better-alerts\streamlabs\` and `%APPDATA%\better-alerts\obs\`.
- **Global Plugin Settings Window:** Foreground dark-mode settings dialog with hardware GPU flags (`--ignore-gpu-blocklist`), background throttling disablement, media autoplay without click, custom Chromium/WebView2 flags, `Reset to Defaults`, `Clear Cache`, `Check for Updates`, `Open Data Folder`, `Open GitHub`, and `Support Dev`.
- **Matching Globe Source Icons:** Uses `fas fa-globe` inside Streamlabs Desktop's source list and native `OBS_ICON_TYPE_BROWSER` inside OBS Studio.
- **Update-Resilient Streamlabs UI Patcher:** Automatically creates `resources\app.asar.bak` and self-heals `resources\app.asar` + `force-local-bundles` if a Streamlabs Desktop update overwrites bundled UI files.
- **Documentation, Security & Reproducible Builds:** Added `SECURITY.md`, `CHANGELOG.md`, `Cargo.lock`-locked release builds (`--locked`), `BetterAlerts-Setup.exe.sha256` generation in `scripts/build-release.ps1`, and `.github/workflows/release.yml`.
