param(
    [ValidateSet("Streamlabs", "OBS", "Both")]
    [string]$Target = "Streamlabs",
    [switch]$Release,
    [switch]$AllBackends
)

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot
Push-Location $RepoRoot

try {
    $profileDir = if ($Release) { "release" } else { "debug" }
    $cargoArgs = @("build")
    if ($Release) { $cargoArgs += "--release" }
    if (-not $AllBackends) {
        $cargoArgs += @("-p", "alert-engine-host", "-p", "backend-webview2-gpu")
    } else {
        $cargoArgs += "--workspace"
    }

    & cargo @cargoArgs
    if ($LASTEXITCODE -ne 0) {
        throw "cargo build failed with exit code $LASTEXITCODE"
    }

    $binDir = Join-Path $RepoRoot "target\$profileDir"
    $hostDll = Join-Path $binDir "alert_engine_host.dll"
    if (-not (Test-Path $hostDll)) {
        throw "Missing built host DLL: $hostDll"
    }

    $slobsPlugins = "C:\Program Files\Streamlabs OBS\resources\app.asar.unpacked\node_modules\obs-studio-node\obs-plugins\64bit"
    $obsPlugins = "C:\Program Files\obs-studio\obs-plugins\64bit"

    if ($Target -eq "Streamlabs" -or $Target -eq "Both") {
        if (-not (Test-Path $slobsPlugins)) {
            throw "Streamlabs plugin folder not found: $slobsPlugins"
        }
        Copy-Item $hostDll (Join-Path $slobsPlugins "alert-engine-host.dll") -Force
        Write-Host "Installed host plugin -> $slobsPlugins\alert-engine-host.dll"
    }

    if ($Target -eq "OBS" -or $Target -eq "Both") {
        if (-not (Test-Path $obsPlugins)) {
            throw "OBS Studio plugin folder not found: $obsPlugins"
        }
        Copy-Item $hostDll (Join-Path $obsPlugins "alert-engine-host.dll") -Force
        Write-Host "Installed host plugin -> $obsPlugins\alert-engine-host.dll"
    }

    $backendsRoot = Join-Path $env:APPDATA "slobs-client\alert-backends"
    $wv2Dir = Join-Path $backendsRoot "webview2-gpu"
    New-Item -ItemType Directory -Path $wv2Dir -Force | Out-Null

    $wv2Dll = Join-Path $binDir "backend_webview2_gpu.dll"
    if (-not (Test-Path $wv2Dll)) {
        throw "Missing built backend DLL: $wv2Dll"
    }
    Copy-Item $wv2Dll (Join-Path $wv2Dir "backend_webview2_gpu.dll") -Force
    '{"id":"webview2-gpu","version":"0.1.0","display_name":"Edge WebView2 GPU (Browser Exact)"}' |
        Set-Content -Path (Join-Path $wv2Dir "version.json") -Encoding UTF8

    if ($AllBackends) {
        foreach ($extra in @(
            @{ Id = "test-pattern"; Dll = "backend_test_pattern.dll"; Name = "Built-in Test Pattern" },
            @{ Id = "mpv-pro"; Dll = "backend_mpv_pro.dll"; Name = "mpv-pro (libmpv + D3D11)" }
        )) {
            $src = Join-Path $binDir $extra.Dll
            if (Test-Path $src) {
                $dst = Join-Path $backendsRoot $extra.Id
                New-Item -ItemType Directory -Path $dst -Force | Out-Null
                Copy-Item $src (Join-Path $dst $extra.Dll) -Force
            }
        }
    }

    Write-Host "Installed webview2-gpu backend -> $wv2Dir"
}
finally {
    Pop-Location
}
