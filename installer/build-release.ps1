# SPDX-License-Identifier: BSD-3-Clause
#
# Local release build: signs the installer with the minisign updater key and
# writes latest.json beside it.
#
#   .\installer\build-release.ps1
#
# The key and its password are read from disk, never passed as arguments, so they
# do not end up in shell history or terminal scrollback. Set them once:
#
#   %USERPROFILE%\.tauri\x52pro.key                  minisign private key
#   %USERPROFILE%\.tauri\x52pro.key.password         its password (optional)
#
# CI does the same thing from repository secrets; see .github/workflows/release.yml.

param(
    [string]$KeyPath = (Join-Path $env:USERPROFILE '.tauri\x52pro.key'),
    [string]$PasswordPath = (Join-Path $env:USERPROFILE '.tauri\x52pro.key.password'),
    [string]$BaseUrl = 'https://github.com/LB45440078L/x52-hotas-windows/releases/latest/download'
)

$ErrorActionPreference = 'Stop'

if (-not (Test-Path $KeyPath)) {
    throw "signing key not found at $KeyPath - updates cannot be signed without it"
}

$env:TAURI_SIGNING_PRIVATE_KEY = $KeyPath
if (Test-Path $PasswordPath) {
    $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = (Get-Content $PasswordPath -Raw).Trim()
} else {
    # An empty password is legitimate for a key generated with -p "".
    $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = ''
}

Write-Host "Signing key : $KeyPath" -ForegroundColor Cyan
Write-Host "Building..." -ForegroundColor Cyan

& npx --yes '@tauri-apps/cli@2' build
if ($LASTEXITCODE -ne 0) { throw "tauri build failed with exit code $LASTEXITCODE" }

& (Join-Path $PSScriptRoot 'make-latest-json.ps1') -BaseUrl $BaseUrl
if ($LASTEXITCODE -ne 0) { throw "manifest generation failed" }

Write-Host 'Release artifacts are ready in target\release\bundle\nsis\' -ForegroundColor Green