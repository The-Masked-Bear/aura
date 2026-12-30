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
if ($LASTEXITCODE -ne 0) {
    Write-Warning "icacls returned exit code $LASTEXITCODE; continuing with install."
}

$regsvr = Join-Path $env:SystemRoot "System32\regsvr32.exe"
$reg = Start-Process -FilePath $regsvr -ArgumentList "/s `"$dstDll`"" -Wait -PassThru
if ($reg.ExitCode -ne 0) {
    Write-Error "regsvr32 failed with exit code $($reg.ExitCode)"
    exit $reg.ExitCode
}

# Register dedicated AURA.AudioFile ProgID pointing to Windows Media Player Legacy (without altering MP3 associations).
$wmpExe = Join-Path ${env:ProgramFiles(x86)} "Windows Media Player\wmplayer.exe"
if (-not (Test-Path $wmpExe)) {
    $wmpExe = Join-Path $env:ProgramFiles "Windows Media Player\wmplayer.exe"
}
New-Item -Path "HKLM:\SOFTWARE\Classes\AURA.AudioFile\shell\open\command" -Force | Out-Null
Set-ItemProperty -Path "HKLM:\SOFTWARE\Classes\AURA.AudioFile" -Name "(Default)" -Value "AURA Lossless Audio File" | Out-Null
Set-ItemProperty -Path "HKLM:\SOFTWARE\Classes\AURA.AudioFile\shell\open\command" -Name "(Default)" -Value "`"$wmpExe`" `"%1`"" | Out-Null
New-Item -Path "HKLM:\SOFTWARE\Classes\.aura\OpenWithProgids" -Force | Out-Null
New-ItemProperty -Path "HKLM:\SOFTWARE\Classes\.aura\OpenWithProgids" -Name "AURA.AudioFile" -PropertyType String -Value "" -Force | Out-Null

Write-Host "Installed AURA Media Foundation extension to $dstDll" -ForegroundColor Green
Write-Host "Windows Media Player Legacy (wmplayer.exe) and Win32 Media Foundation apps can now play .aura files." -ForegroundColor Cyan
Write-Host "Note: Microsoft restricts the new Windows 11 UWP Media Player app to Store/signed MSIX uap4:MediaCodec extensions." -ForegroundColor Yellow
