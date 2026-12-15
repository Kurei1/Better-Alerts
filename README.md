# Better Alerts

High-performance native **Edge WebView2 GPU** alert source plugin for **Streamlabs Desktop** (`libobs` / `obs-studio-node`).

Better Alerts replaces the sluggish Chromium Embedded Framework (CEF) browser source with a lightweight native host plugin (`alert-engine-host.dll`) paired with an out-of-process hardware-accelerated **WebView2 GPU** backend (`backend_webview2_gpu.dll`) capturing transparent frames via **Windows Graphics Capture** directly into a **Direct3D 11 shared GPU texture**.

## Download & Install (Recommended)

1. Download the latest **`BetterAlerts-Setup.exe`** from [Releases](https://github.com/Kurei1/Better-Alerts/releases/latest).
2. Double-click **`BetterAlerts-Setup.exe`** (accept the Windows Administrator prompt).
3. Verify your **Streamlabs Desktop** folder (auto-detected) and click **Install / Repair**.
4. Open Streamlabs Desktop → **Add Source (+)** → **Better Alerts**.

> To uninstall cleanly and restore Streamlabs Desktop's original UI files, open `BetterAlerts-Setup.exe` and click **Uninstall**.

## Source Properties

- **Alert URL** — Paste any widget or browser alert URL (TikFinity, StreamElements, Streamlabs, local HTML5/WebM pages).
- **Width / Height** — Canvas capture dimensions (default `1280 × 720`).
- **Mute Audio** — Mutes or unmutes the WebView2 page natively (`ICoreWebView2_8::SetIsMuted`).
- **Reload Page** — Reloads the current alert URL immediately.
- **Open Plugin Settings** — Opens global Better Alerts settings.
- **Status** — Live playback / URL state readout.

## Global Plugin Settings

Accessible via the **Open Plugin Settings** button inside source properties (saved in `%APPDATA%\slobs-client\alert-backends\webview2-gpu\settings.json`):

- **Force GPU Hardware Acceleration** (`--ignore-gpu-blocklist`, enabled by default)
- **Disable Background Throttling & Occlusion Sleep** (`--disable-background-timer-throttling --disable-renderer-backgrounding --disable-backgrounding-occluded-windows`, enabled by default)
- **Allow Media & Audio Autoplay Without Click** (`--autoplay-policy=no-user-gesture-required`, enabled by default)
- **Extra Chromium / WebView2 Flags** — Optional advanced flags
- **Reset to Defaults** — Restores all performance flags to their recommended defaults
- **Clear Browser Cache** — Clears stored WebView2 cache/userdata
- **Check for Updates** — Checks GitHub Releases (`Kurei1/Better-Alerts`) for newer versions

## Requirements

- Windows 10 / 11 (64-bit)
- **Streamlabs Desktop**
- **Microsoft Edge WebView2 Runtime** (preinstalled on Windows 11 and modern Windows 10)

## Building from Source

Requirements: Rust toolchain (`stable-x86_64-pc-windows-msvc`) with Visual Studio C++ build tools.

```powershell
# Run workspace unit tests
cargo test --workspace

# Build host DLL, WebView2 GPU backend, and standalone BetterAlerts-Setup.exe in ".\to share\"
.\scripts\build-release.ps1
```

## License

GPL-2.0-or-later
