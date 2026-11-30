# SPDX-License-Identifier: BSD-3-Clause
#
# Generates the updater manifest (latest.json) from the bundled artifacts.
#
# Tauri signs the installer and writes a .sig beside it, but it does not emit the
# manifest the updater endpoint serves - that is normally left to CI. This does it
# locally so a self-hosted endpoint can be tested without any extra tooling.
#
#   .\installer\make-latest-json.ps1 -BaseUrl https://example.com/x52pro
#
# The result is written to target/release/bundle/nsis/latest.json and expects the
# installer and .sig to be published at -BaseUrl with their current file names.

param(
    [Parameter(Mandatory = $true)][string]$BaseUrl,
    [string]$BundleDir,
    [string]$Notes = 'Bug fixes and improvements.'
)

$ErrorActionPreference = 'Stop'

# $PSScriptRoot is not populated while parameter defaults are evaluated.
if (-not $BundleDir) {
    $BundleDir = Join-Path $PSScriptRoot '..\target\release\bundle\nsis'
}

$setup = Get-ChildItem $BundleDir -Filter '*-setup.exe' | Select-Object -First 1
if (-not $setup) { throw "no setup exe in $BundleDir - run the bundler first" }

$sig = "$($setup.FullName).sig"
if (-not (Test-Path $sig)) {
    throw "missing $sig - build with createUpdaterArtifacts and TAURI_SIGNING_PRIVATE_KEY set"
}

# Version comes from the installer name (X52 Pro Control_0.1.0_x64-setup.exe).
if ($setup.Name -notmatch '_(\d+\.\d+\.\d+)') { throw "cannot read the version from $($setup.Name)" }
$version = $Matches[1]

$manifest = [ordered]@{
    version   = $version
    notes     = $Notes
    pub_date  = (Get-Date).ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ssZ')
    platforms = [ordered]@{
        'windows-x86_64' = [ordered]@{
            signature = (Get-Content $sig -Raw).Trim()
            # The installer name contains spaces; an unencoded space makes the
            # URL unparseable and the updater fails before it downloads anything.
            url       = "$($BaseUrl.TrimEnd('/'))/$([uri]::EscapeDataString($setup.Name))"
        }
    }
}

$out = Join-Path $BundleDir 'latest.json'
$manifest | ConvertTo-Json -Depth 6 | Set-Content -Path $out -Encoding UTF8

Write-Host "wrote $out" -ForegroundColor Green
Write-Host "  version   $version"
Write-Host "  installer $($setup.Name)"
Write-Host "  signature $((Get-Content $sig -Raw).Length) bytes"
Write-Host ''
Write-Host 'Publish the setup exe, its .sig and latest.json at the endpoint in' -ForegroundColor Cyan
Write-Host 'crates/x52-gui/tauri.conf.json -> plugins.updater.endpoints'
