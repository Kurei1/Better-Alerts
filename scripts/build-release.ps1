$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot
Push-Location $RepoRoot

try {
    Write-Host "Building release binaries (host + WebView2 GPU backend + harness)..."
    cargo build --release -p alert-engine-host -p backend-webview2-gpu -p alert-harness
    if ($LASTEXITCODE -ne 0) {
        throw "cargo build release plugins failed with exit code $LASTEXITCODE"
    }

    Write-Host "Building single-file BetterAlerts-Setup.exe with embedded DLL payloads..."
    cargo build --release -p better-alerts-setup --features embed-payload
    if ($LASTEXITCODE -ne 0) {
        throw "cargo build better-alerts-setup failed with exit code $LASTEXITCODE"
    }

    $shareDir = Join-Path $RepoRoot "to share"
    New-Item -ItemType Directory -Path $shareDir -Force | Out-Null

    $setupSrc = Join-Path $RepoRoot "target\release\better-alerts-setup.exe"
    $setupDst = Join-Path $shareDir "BetterAlerts-Setup.exe"
    Copy-Item $setupSrc $setupDst -Force

    $info = Get-Item $setupDst
    Write-Host "Built standalone installer -> $($info.FullName) ($($info.Length) bytes)"
}
finally {
    Pop-Location
}
