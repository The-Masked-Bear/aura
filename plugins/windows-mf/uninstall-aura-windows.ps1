# Requires Administrator PowerShell.
# Unregisters and removes the AURA Media Foundation plugin.

$ErrorActionPreference = "Stop"

$isAdmin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
if (-not $isAdmin) {
    Write-Error "Run this script from an Administrator PowerShell window."
    exit 1
}

$installDir = Join-Path $env:ProgramFiles "AURA Media Extension"
$dstDll = Join-Path $installDir "aura_mf.dll"

if (Test-Path $dstDll) {
    Start-Process -FilePath "regsvr32.exe" -ArgumentList "/u /s `"$dstDll`"" -Wait | Out-Null
    Remove-Item -Force -Path $dstDll
}
if (Test-Path $installDir) {
    Remove-Item -Recurse -Force -Path $installDir
}

Write-Host "Uninstalled AURA Media Foundation extension cleanly." -ForegroundColor Green
