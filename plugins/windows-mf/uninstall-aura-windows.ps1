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
$regsvr = Join-Path $env:SystemRoot "System32\regsvr32.exe"

if (Test-Path $dstDll) {
    $reg = Start-Process -FilePath $regsvr -ArgumentList "/u /s `"$dstDll`"" -Wait -PassThru
    if ($reg.ExitCode -ne 0) {
        Write-Warning "regsvr32 /u returned exit code $($reg.ExitCode); continuing cleanup."
    }
    Remove-Item -Force -Path $dstDll
}

$clsid = "{8F4B9A2E-7D61-4C5A-B3E2-1F9A0C4D8E71}"
Remove-Item -Path "HKLM:\SOFTWARE\Classes\AURA.AudioFile" -Recurse -ErrorAction SilentlyContinue
Remove-ItemProperty -Path "HKLM:\SOFTWARE\Classes\.aura\OpenWithProgids" -Name "AURA.AudioFile" -ErrorAction SilentlyContinue
Remove-ItemProperty -Path "HKLM:\SOFTWARE\Microsoft\Windows Media Foundation\ByteStreamHandlers\.aura" -Name $clsid -ErrorAction SilentlyContinue
Remove-ItemProperty -Path "HKLM:\SOFTWARE\Microsoft\Windows Media Foundation\ByteStreamHandlers\audio/x-aura" -Name $clsid -ErrorAction SilentlyContinue
Remove-Item -Path "HKLM:\SOFTWARE\Classes\CLSID\$clsid" -Recurse -ErrorAction SilentlyContinue
Remove-Item -Path "HKLM:\SOFTWARE\Microsoft\Multimedia\WMPlayer\Extensions\.aura" -Recurse -ErrorAction SilentlyContinue

if (Test-Path $installDir) {
    Remove-Item -Recurse -Force -Path $installDir
}

Write-Host "Uninstalled AURA Media Foundation extension cleanly." -ForegroundColor Green
