# SPDX-License-Identifier: BSD-3-Clause
#
# Builds the WinUSB driver package that ships with the installer.
#
# The package is an INF plus a catalog signed by a certificate this script
# creates. That sounds heavier than it is: winusb.sys is Microsoft's own driver,
# so the catalog only has to convince Windows that *this INF* is intact and comes
# from a publisher the machine trusts. The installer imports the certificate into
# the machine's Trusted Root and Trusted Publisher stores, which is exactly what
# libwdi (and therefore Zadig) does.
#
# Run once at build time. The output is committed, so users never need the WDK:
#
#   .\installer\build-driver.ps1
#
# Produces installer/driver/{x52pro-winusb.inf, x52pro-winusb.cat, x52pro.cer}

param(
    [string]$Subject = 'CN=X52 Pro Contributors, O=X52 Pro, C=IT',
    [string]$Dir = (Join-Path $PSScriptRoot 'driver')
)

$ErrorActionPreference = 'Stop'

function Find-SdkTool([string]$Name) {
    $roots = @(
        "${env:ProgramFiles(x86)}\Windows Kits\10\bin",
        "$env:ProgramFiles\Windows Kits\10\bin"
    )
    foreach ($root in $roots) {
        if (-not (Test-Path $root)) { continue }
        # Prefer the x64 build, but Inf2Cat ships only as x86 and still emits
        # x64 catalogs, so fall back to whatever is present.
        $hits = Get-ChildItem $root -Recurse -Filter $Name -ErrorAction SilentlyContinue
        $hit = $hits | Where-Object { $_.FullName -match '\\x64\\' } |
            Sort-Object FullName -Descending | Select-Object -First 1
        if (-not $hit) {
            $hit = $hits | Sort-Object FullName -Descending | Select-Object -First 1
        }
        if ($hit) { return $hit.FullName }
    }
    return $null
}

$inf2cat = Find-SdkTool 'Inf2Cat.exe'
$signtool = Find-SdkTool 'signtool.exe'
if (-not $inf2cat) { throw 'Inf2Cat.exe not found - install the Windows Driver Kit (winget install Microsoft.WindowsWDK.10.0.22621)' }
if (-not $signtool) { throw 'signtool.exe not found - install the Windows SDK' }

$inf = Join-Path $Dir 'x52pro-winusb.inf'
$cat = Join-Path $Dir 'x52pro-winusb.cat'
$cer = Join-Path $Dir 'x52pro.cer'
if (-not (Test-Path $inf)) { throw "missing $inf" }

# ---------------------------------------------------------------- certificate
# Reuse the certificate if it is already in the machine store, so rebuilding does
# not orphan the one that was previously installed on test machines.
$cert = Get-ChildItem Cert:\LocalMachine\My |
    Where-Object { $_.Subject -eq $Subject -and $_.HasPrivateKey } |
    Select-Object -First 1

if (-not $cert) {
    Write-Host 'creating code-signing certificate ...' -ForegroundColor Cyan
    $cert = New-SelfSignedCertificate `
        -Type CodeSigningCert `
        -Subject $Subject `
        -CertStoreLocation 'Cert:\LocalMachine\My' `
        -KeyUsage DigitalSignature `
        -KeyLength 2048 `
        -HashAlgorithm SHA256 `
        -NotAfter (Get-Date).AddYears(10) `
        -TextExtension @('2.5.29.37={text}1.3.6.1.5.5.7.3.3', '2.5.29.19={text}')
} else {
    Write-Host "reusing certificate $($cert.Thumbprint)" -ForegroundColor DarkGray
}

Export-Certificate -Cert $cert -FilePath $cer -Type CERT | Out-Null
Write-Host "exported $cer" -ForegroundColor Green

# -------------------------------------------------------------------- catalog
Write-Host 'generating catalog ...' -ForegroundColor Cyan
& $inf2cat /driver:$Dir /os:10_X64,10_VB_X64,10_CO_X64 /verbose 2>&1 | ForEach-Object { "  $_" }
if (-not (Test-Path $cat)) { throw 'Inf2Cat did not produce a catalog' }

# ----------------------------------------------------------------------- sign
Write-Host 'signing catalog ...' -ForegroundColor Cyan
& $signtool sign /fd SHA256 /sm /sha1 $cert.Thumbprint $cat 2>&1 | ForEach-Object { "  $_" }
if ($LASTEXITCODE -ne 0) { throw 'signtool failed' }

& $signtool verify /pa /v $cat 2>&1 | Select-Object -Last 3 | ForEach-Object { "  $_" }

Write-Host ''
Write-Host 'driver package ready:' -ForegroundColor Green
Get-ChildItem $Dir | Select-Object Name, Length | Format-Table -AutoSize
