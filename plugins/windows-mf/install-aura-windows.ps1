# Requires Administrator PowerShell.
# Installs AURA Media Foundation plugin (`aura_mf.dll`) so Windows Media Player Legacy (wmplayer.exe)
# and Win32 Media Foundation applications can open and play `.aura` files natively.

$ErrorActionPreference = "Stop"

$isAdmin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
if (-not $isAdmin) {
    Write-Error "Run this script from an Administrator PowerShell window."
    exit 1
}

$scriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$srcDll = Join-Path $scriptDir "aura_mf.dll"
if (-not (Test-Path $srcDll)) {
    Write-Error "aura_mf.dll not found next to install-aura-windows.ps1"
    exit 1
}

$installDir = Join-Path $env:ProgramFiles "AURA Media Extension"
New-Item -ItemType Directory -Force -Path $installDir | Out-Null
$dstDll = Join-Path $installDir "aura_mf.dll"
Copy-Item -Force -Path $srcDll -Destination $dstDll

# Allow packaged/sandboxed readers to load the DLL when permitted by OS policy.
icacls $installDir /grant "*S-1-15-2-1:(OI)(CI)RX" | Out-Null

$reg = Start-Process -FilePath "regsvr32.exe" -ArgumentList "/s `"$dstDll`"" -Wait -PassThru
if ($reg.ExitCode -ne 0) {
    Write-Error "regsvr32 failed with exit code $($reg.ExitCode)"
    exit $reg.ExitCode
}

# Associate .aura OpenWithProgids with Windows Media Player Legacy for convenient opening.
New-Item -Path "HKLM:\SOFTWARE\Classes\.aura\OpenWithProgids" -Force | Out-Null
New-ItemProperty -Path "HKLM:\SOFTWARE\Classes\.aura\OpenWithProgids" -Name "WMP11.AssocFile.MP3" -PropertyType String -Value "" -Force | Out-Null

Write-Host "Installed AURA Media Foundation extension to $dstDll" -ForegroundColor Green
Write-Host "Windows Media Player Legacy (wmplayer.exe) and Win32 Media Foundation apps can now play .aura files." -ForegroundColor Cyan
Write-Host "Note: Microsoft restricts the new Windows 11 UWP Media Player app to Store/signed MSIX uap4:MediaCodec extensions." -ForegroundColor Yellow
