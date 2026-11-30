# SPDX-License-Identifier: BSD-3-Clause
#
# Signs the built installer with an Authenticode certificate.
#
# This is the step that removes the SmartScreen warning, and it needs a
# certificate issued by a trusted CA - nothing here can substitute for that. The
# script exists so that once the certificate is bought, signing is one command
# rather than an afternoon of finding signtool.
#
#   # by thumbprint, from the machine's certificate store
#   .\installer\sign-installer.ps1 -Thumbprint ABC123...
#
#   # or from a PFX
#   .\installer\sign-installer.ps1 -Pfx C:\path\cert.pfx -Password 'secret'
#
# Without arguments it signs with the project's own code-signing certificate,
# which is what signs the driver catalog. That produces a valid signature with the
# project name on it, but because that certificate is not issued by a CA it will
# not satisfy SmartScreen - useful for testing the pipeline, not for shipping.

param(
    [string]$Thumbprint,
    [string]$Pfx,
    [string]$Password,
    [string]$BundleDir,
    [string]$TimestampUrl = 'http://timestamp.digicert.com',
    [string]$Subject = 'CN=X52 Pro Contributors, O=X52 Pro, C=IT'
)

$ErrorActionPreference = 'Stop'

if (-not $BundleDir) {
    $BundleDir = Join-Path $PSScriptRoot '..\target\release\bundle\nsis'
}

$setup = Get-ChildItem $BundleDir -Filter '*-setup.exe' | Select-Object -First 1
if (-not $setup) { throw "no setup exe in $BundleDir - run the bundler first" }

$signtool = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin" -Recurse -Filter 'signtool.exe' -ErrorAction SilentlyContinue |
    Where-Object { $_.FullName -match '\\x64\\' } |
    Sort-Object FullName -Descending |
    Select-Object -First 1
if (-not $signtool) { throw 'signtool.exe not found - install the Windows SDK' }

$signArgs = @('sign', '/fd', 'SHA256', '/td', 'SHA256', '/tr', $TimestampUrl)

if ($Pfx) {
    $signArgs += @('/f', $Pfx)
    if ($Password) { $signArgs += @('/p', $Password) }
} elseif ($Thumbprint) {
    $signArgs += @('/sha1', $Thumbprint)
} else {
    # /n needs the subject exactly as stored, including attribute order, which is
    # fragile. Find the certificate and sign by thumbprint instead.
    $cert = Get-ChildItem Cert:\LocalMachine\My -ErrorAction SilentlyContinue |
        Where-Object { $_.Subject -like '*X52 Pro Contributors*' -and $_.HasPrivateKey } |
        Sort-Object NotAfter -Descending | Select-Object -First 1
    if (-not $cert) {
        throw 'no project certificate in LocalMachine\My - run installer\build-driver.ps1 first, or pass -Thumbprint/-Pfx'
    }
    $signArgs += @('/sm', '/sha1', $cert.Thumbprint)
    Write-Host "no certificate supplied - using the project certificate $($cert.Thumbprint)" -ForegroundColor Yellow
    Write-Host 'SmartScreen will still warn until this is signed by a CA-issued certificate.' -ForegroundColor Yellow
}

$signArgs += $setup.FullName

& $signtool.FullName @signArgs
if ($LASTEXITCODE -ne 0) { throw "signtool failed with $LASTEXITCODE" }

Write-Host ''
& $signtool.FullName verify /pa /v $setup.FullName 2>&1 | Select-Object -Last 4
