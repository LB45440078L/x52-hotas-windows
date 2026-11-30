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
    [string]$BaseUrl,
    # The published URL, when it is already known. GitHub rewrites spaces in asset
    # names to dots, so a URL guessed from the local filename can 404 even though
    # the release is correct - CI passes the real URL from the API instead.
    [string]$AssetUrl,
    [string]$BundleDir,
    [string]$Notes = 'Bug fixes and improvements.'
)

if (-not $AssetUrl -and -not $BaseUrl) {
    throw 'pass -AssetUrl (a full URL) or -BaseUrl (a directory URL)'
}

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
            # The installer name contains spaces. An unencoded space makes the URL
            # unparseable, and GitHub rewrites spaces to dots on upload anyway, so
            # an escaped local filename still 404s. Prefer -AssetUrl in CI.
            url       = $(if ($AssetUrl) { $AssetUrl } else { "$($BaseUrl.TrimEnd('/'))/$([uri]::EscapeDataString($setup.Name))" })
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
