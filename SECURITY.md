# Security Policy

## Supported Versions

| Version | Supported |
| :--- | :--- |
| `0.1.x` | :white_check_mark: Yes |
| `< 0.1.0` | :x: No |

---

## Reporting a Vulnerability

Please **do not** open a public GitHub issue for security vulnerabilities, memory safety bugs in the `libobs` host DLL, or ASAR patching issues.

Instead, submit a private report through GitHub Security Advisories:
- **[Report a Security Vulnerability](https://github.com/Kurei1/Better-Alerts/security/advisories/new)**

When reporting, please include:
1. Better Alerts version and host app (**Streamlabs Desktop** or **OBS Studio** version).
2. Exact steps or sample payload/URL needed to reproduce the issue.
3. Expected vs. actual behavior (and any crash dump/logs if applicable).

---

## Why the Installer Requests Administrator (UAC) Access

**`BetterAlerts-Setup.exe`** embeds an Administrator UAC manifest because default installations of **Streamlabs Desktop** and **OBS Studio** live inside protected Windows `Program Files` directories:

- `C:\Program Files\Streamlabs OBS\...`
- `C:\Program Files\obs-studio\...`

Elevated privileges are used **only** during **Install / Repair** and **Uninstall** to:
1. Copy or remove `alert-engine-host.dll` inside the target application's `obs-plugins\64bit\` directory.
2. For **Streamlabs Desktop only**, create a clean backup (`resources\app.asar.bak`), patch UI entries inside `resources\app.asar`, and manage the sibling `force-local-bundles` marker file.

Once installed, **`alert-engine-host.dll`** and **`backend_webview2_gpu.dll`** run inside Streamlabs Desktop or OBS Studio at **standard user privileges** — no background service, kernel driver, scheduled task, or Windows startup entry is ever installed.

---

## Network Connections & Privacy

Better Alerts collects **no usage telemetry, crash tracking, or personal data**. Outbound network requests occur only in four places:

1. **Your Alert Endpoint URL:** Microsoft Edge WebView2 loads the exact `https://`, `http://`, `ws://`, `wss://`, or `file://` URL you configure in Source Properties.
2. **One-Time Anonymous Install Counter (Installer Only):** When clicking **Install / Repair** in `BetterAlerts-Setup.exe` for the first time, the installer sends `{"app_id": "better-alerts"}` to `https://kurei.kureiuser.workers.dev/api/member-register`. The Worker computes a salted SHA-256 hash of the IP address and records only the anonymized hash plus Cloudflare's 2-letter GeoIP country code for unique install count/country stats (`member_registered` is saved in `%APPDATA%\better-alerts\setup-state.json` so subsequent installs skip this request).
3. **Update Checks:** Clicking **Check for Updates** in Plugin Settings or `BetterAlerts-Setup.exe` queries `https://api.github.com/repos/Kurei1/Better-Alerts/releases/latest`.
4. **Explicit User Links:** Opening **GitHub**, **Support Dev**, or the Edge WebView2 download prompt when triggered by clicking a button.

Sensitive query string parameters (such as `?token=...`, `key=...`, or `secret=...`) in alert endpoint URLs are masked in status readouts and logs. When **Special Alert Layer** is active, the embedded WebView2 message handler strictly accepts only read-only `{ "__ba_captured": true, "signature": "...", "label": "..." }` JSON payloads with zero shell, file-system, or host-object access.

---

## Verifying Downloads & Reproducible Builds

Every release publishes a `BetterAlerts-Setup.exe.sha256` checksum alongside `BetterAlerts-Setup.exe` so you can verify file integrity locally in PowerShell before running it:

```powershell
Get-FileHash .\BetterAlerts-Setup.exe -Algorithm SHA256
```

You can also inspect `.github/workflows/release.yml` or build cleanly from the locked dependency graph (`Cargo.lock`) on Windows:

```powershell
.\scripts\build-release.ps1
```
