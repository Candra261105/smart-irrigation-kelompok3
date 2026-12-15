<#
.SYNOPSIS
    Build, flash, dan monitor firmware Smart Irrigation (ESP32 DevKit V1)
    dari Windows PowerShell.

.DESCRIPTION
    Script ini menanyakan nama dan password Wi-Fi (password memakai
    prompt tersembunyi), menampilkan daftar COM port yang terdeteksi,
    lalu menjalankan cargo run --release pada folder firmware.
    Nama/password dibaca firmware saat compile (option_env!), karena itu
    script menyentuh src/main.rs agar build ulang memakai kredensial baru.

.PARAMETER Port
    COM port tujuan, misalnya COM5. Kosongkan untuk auto-detect espflash.

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File .\scripts\windows-build-flash.ps1
    powershell -ExecutionPolicy Bypass -File .\scripts\windows-build-flash.ps1 -Port COM5
#>
[CmdletBinding()]
param(
    [string]$Port = ""
)

$ErrorActionPreference = "Stop"

$repoRoot = Split-Path -Parent $PSScriptRoot
$firmwareDir = Join-Path $repoRoot "firmware"

function Assert-Command {
    param([string]$Name, [string]$Hint)
    if (-not (Get-Command $Name -ErrorAction SilentlyContinue)) {
        throw "Perintah '$Name' tidak ditemukan di PATH. $Hint"
    }
}

Write-Host "== Smart Irrigation Kelompok 3 - build & flash Windows =="

Assert-Command "cargo"   "Pasang Rust dulu lewat rustup-init.exe dari rustup.rs, lalu buka PowerShell baru."
Assert-Command "espflash" "Pasang dengan: cargo install espflash --locked"

Write-Host "`nCOM port yang terdeteksi:"
espflash list-ports

$ssid = Read-Host "`nNama Wi-Fi (SSID)"
$secure = Read-Host "Password Wi-Fi" -AsSecureString
$plainPassword = [System.Net.NetworkCredential]::new("", $secure).Password

$env:IRR_WIFI_SSID = $ssid
$env:IRR_WIFI_PASSWORD = $plainPassword
if ($Port) {
    $env:ESPFLASH_PORT = $Port
    Write-Host "Memakai port: $Port"
}

# Kredensial dibaca saat compile; sentuh sumber agar build ulang pasti terjadi.
(Get-Item (Join-Path $firmwareDir "src\main.rs")).LastWriteTime = Get-Date

Write-Host "`nBuild + flash + monitor (Ctrl+C untuk berhenti dari monitor serial)..."
Write-Host "Bila flashing gagal tersambung, tahan tombol BOOT pada board lalu coba lagi."
Push-Location $firmwareDir
try {
    cargo run --release
    if ($LASTEXITCODE -ne 0) {
        throw "cargo run gagal dengan exit code $LASTEXITCODE"
    }
}
finally {
    Pop-Location
}
