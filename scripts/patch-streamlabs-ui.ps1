param(
    [switch]$Restore,
    [switch]$Force
)

$ErrorActionPreference = "Stop"

$repoRoot = Split-Path -Parent $PSScriptRoot
$pyScript = Join-Path $PSScriptRoot "patch-streamlabs-ui.py"

if ($Force) {
    Stop-Process -Name "Streamlabs OBS" -Force -ErrorAction SilentlyContinue
    Start-Sleep -Milliseconds 600
} else {
    $running = Get-Process -Name "Streamlabs OBS" -ErrorAction SilentlyContinue
    if ($running) {
        Write-Error "Streamlabs Desktop is currently running. Close it first or re-run with -Force."
        exit 1
    }
}

$pyArgs = @($pyScript)
if ($Restore) { $pyArgs += "--restore" }
if ($Force) { $pyArgs += "--force" }

python @pyArgs
if ($LASTEXITCODE -ne 0) {
    Write-Error "Failed updating Streamlabs UI bundle. Make sure you are running PowerShell as Administrator."
    exit $LASTEXITCODE
}

if (-not $Restore) {
    Write-Host ""
    Write-Host "Done! Open Streamlabs Desktop -> Add Source (+) -> Essentials -> Native Alert Player."
    Write-Host "To undo this UI patch later, run: .\scripts\patch-streamlabs-ui.ps1 -Restore"
}
