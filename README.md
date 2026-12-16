<div align="center">

<p dir="rtl">
  <strong>بسم الله الرحمان الرحيم</strong><br />
  اللهم علمنا ما ينفعنا، وانفعنا بما علمتنا، وزدنا علما
</p>

<img src="assets/better-alerts-256.png" width="96" alt="Better Alerts Icon" />

# Better Alerts

**Hardware-Accelerated Edge WebView2 GPU Alert Source for Streamlabs Desktop & OBS Studio**

[![Platform](https://img.shields.io/badge/Windows-10%2F11%20(64--bit)-0078D4?style=for-the-badge&logo=windows&logoColor=white)](https://github.com/Kurei1/Better-Alerts/releases)
[![Rust](https://img.shields.io/badge/Rust-WebView2%20GPU-DEA584?style=for-the-badge&logo=rust&logoColor=black)](https://www.rust-lang.org)
[![License: GPL v3](https://img.shields.io/badge/License-GPLv3-blue?style=for-the-badge)](LICENSE)
<br />
[![GitHub Downloads](https://img.shields.io/github/downloads/Kurei1/Better-Alerts/total?style=for-the-badge&logo=github&color=10B981&label=Downloads&cacheSeconds=3600)](https://github.com/Kurei1/Better-Alerts/releases)
[![GitHub Stars](https://img.shields.io/github/stars/Kurei1/Better-Alerts?style=for-the-badge&logo=github&color=F59E0B&label=Stars&cacheSeconds=3600)](https://github.com/Kurei1/Better-Alerts/stargazers)
[![Ko-fi](https://img.shields.io/badge/Support-Ko--fi-FF5E5B?style=for-the-badge&logo=ko-fi&logoColor=white)](https://ko-fi.com/kurei1)

[Project Page & Support](https://kurei.kureiuser.workers.dev/) · [Download Latest Release](https://github.com/Kurei1/Better-Alerts/releases/latest) · [Report a Bug](https://github.com/Kurei1/Better-Alerts/issues)

</div>

---

## Overview

**Better Alerts** is a free, open-source native `libobs` source plugin for **Streamlabs Desktop** (`obs-studio-node`) and **OBS Studio**, built for streamers who want 100% browser-identical stream alerts without sluggish Chromium Embedded Framework (CEF) browser-source overhead.

Everything renders locally on your GPU via **Microsoft Edge WebView2** + **DirectComposition** and is captured zero-copy through **Windows Graphics Capture** straight into a **Direct3D 11 shared texture** (`OBS_EFFECT_PREMULTIPLIED_ALPHA`) — preserving every animation timing, custom font, sound effect, shader, transparency mask, and dashboard rule (TikFinity, StreamElements, Streamlabs, custom HTML5/WebM) exactly as it plays in a real browser.

---

## Installation & Uninstall

### 1-Click Installer (Recommended)
1. Download the latest **`BetterAlerts-Setup.exe`** from [GitHub Releases](https://github.com/Kurei1/Better-Alerts/releases/latest).
2. Double-click **`BetterAlerts-Setup.exe`** (accept the Windows Administrator UAC prompt).
3. Choose **Streamlabs Desktop** or **OBS Studio** at the top (smartly remembers your installed/last-used target) and verify the auto-detected folder.
4. Click **Install / Repair** (optionally toggle the remembered **Open `<App>` after installing** and **Close installer after installing** checkboxes, both on by default).
5. In Streamlabs Desktop or OBS Studio, click **Add Source (+)** → **Better Alerts**.

### Clean Uninstall
Open **`BetterAlerts-Setup.exe`**, select the target app (**Streamlabs Desktop** or **OBS Studio**), and click **Uninstall** — it cleanly removes only that target's plugin DLL and data folder (and for Streamlabs Desktop, restores your original `resources/app.asar` from `app.asar.bak` and removes `force-local-bundles`).

---

## Features

### WebView2 GPU Rendering Engine
- **100% Browser Fidelity** — renders live alert widgets in real Microsoft Edge WebView2 (`ICoreWebView2CompositionController`) so durations, overlays, CSS filters, fonts, and interactive audio behave identically to your browser.
- **Zero-Copy D3D11 Texture Pipeline** — captures transparent (`RGBA 0,0,0,0`) compositor frames directly into a GPU shared texture matched to the host app's D3D11 adapter via **Windows Graphics Capture**.
- **Full Transparency & Multi-Source Safe** — uses a safe system `"Static"` host window class cleanly cleaned up across source reload/removal cycles.

### Source Properties
- **Alert URL** — paste any browser alert link (`https://`, `http://`, `ws://`, `wss://`, or `file://`).
- **Width / Height** — configurable capture canvas (`128`–`3840` × `128`–`2160`, default `1920 × 1080`).
- **Mute Audio** — native page audio mute/unmute toggle (`ICoreWebView2_8::SetIsMuted`).
- **Reload Page** — reloads the current alert URL cleanly on demand.
- **Open Plugin Settings** — opens the global dark-mode Better Alerts settings window directly in the foreground.
- **Status** — live URL & resolution status readout (query tokens masked).

### Global Plugin Settings
Persisted separately per app so Streamlabs and OBS never mix settings or caches (`%APPDATA%\better-alerts\streamlabs\settings.json` and `%APPDATA%\better-alerts\obs\settings.json`), with all performance options **enabled by default**:
- **Force GPU Hardware Acceleration** (`--ignore-gpu-blocklist`) — enabled by default for hardware compositing.
- **Disable Background Throttling & Occlusion Sleep** — keeps off-screen alerts running at full frame rate without Chromium timer throttling.
- **Allow Media & Audio Autoplay Without Click** (`--autoplay-policy=no-user-gesture-required`) — lets alert videos and audio fire automatically.
- **Extra Chromium / WebView2 Flags** — optional advanced command-line arguments box.
- **Reset to Defaults**, **Clear Cache**, **Check for Updates**, **Open Data Folder**, **Open GitHub**, and **Support Dev**.

### Host Integration & Updater
- **Matching Globe Source Icon** — displays a clean matching globe icon in both apps (`fas fa-globe` in Streamlabs Desktop and the native browser icon `OBS_ICON_TYPE_BROWSER` in OBS Studio).
- **Update-Resilient ASAR Patcher** — on plugin startup, checks `force-local-bundles` and all 5 UI anchors inside Streamlabs `resources/app.asar` and restores them automatically if a Streamlabs Desktop update overwrote UI bundles.
- **Built-In GitHub Release Updater** — checks [`Kurei1/Better-Alerts`](https://github.com/Kurei1/Better-Alerts/releases) from both **Plugin Settings** and **`BetterAlerts-Setup.exe`**.

---

## Tech Stack

| Layer | Technology |
| :--- | :--- |
| Core & Host Plugin | Rust (`alert-engine-host.dll`, `alert-engine-core`, `alert-backend-abi`) |
| Web Rendering | Microsoft Edge WebView2 (`webview2-com`, `ICoreWebView2CompositionController`) |
| GPU Capture & Output | Direct3D 11, DirectComposition (`ContainerVisual`), Windows Graphics Capture |
| App Integration | Native `libobs` (`obs.dll` FFI), auto OBS Studio support & Streamlabs ASAR UI patcher |
| Desktop UI & Installer | Native Win32 Dark UI (DWM dark titlebar, owner-drawn controls, `rc.exe` icon + UAC) |
| Serialization & Network | `serde` / `serde_json`, `reqwest`, `tokio`, `sha2` |

---

## Building from Source

### Prerequisites
- **Windows 10 / 11 (64-bit)**
- **Rust toolchain** (`stable-x86_64-pc-windows-msvc`)
- **Visual Studio Build Tools** (Desktop development with C++ & Windows 10/11 SDK for `rc.exe` / MSVC linker)
- **Microsoft Edge WebView2 Runtime** (preinstalled on Windows 11 and modern Windows 10)

### Steps
```powershell
git clone https://github.com/Kurei1/Better-Alerts.git
cd Better-Alerts

# Run workspace unit tests
cargo test --workspace

# Build release DLLs + self-contained "to share\BetterAlerts-Setup.exe"
.\scripts\build-release.ps1
```

---

## Support

Better Alerts is built and maintained independently. If it helps your stream:
- Visit the [Support & Project Page](https://kurei.kureiuser.workers.dev/)
- Support development on [Ko-fi](https://ko-fi.com/kurei1)
- Star this repository or report issues on [GitHub Issues](https://github.com/Kurei1/Better-Alerts/issues)

---

## License & Credits

Better Alerts is free software licensed under the **GNU General Public License v3.0 (GPL-3.0)** — see [LICENSE](LICENSE) for details.

- **[obs-studio / obs-studio-node](https://github.com/stream-labs/obs-studio-node)** (`libobs` plugin ABI) — GNU GPLv2+
- **[windows-rs](https://github.com/microsoft/windows-rs)** & **[webview2-com](https://github.com/wravery/webview2-rs)** — MIT / Apache-2.0
