# SPDX-License-Identifier: BSD-3-Clause
#
# Enables hardware mode for the X52 Pro.
#
# Hardware mode is what makes the MFD, LEDs and hardware clock work: the vendor
# control channel (0x40/0x91) is only reachable from user mode through WinUSB,
# and WinUSB can only talk to the device while it is bound instead of hidusb.
#
# That swap has a cost, which this script states before it does anything:
# once hidusb is gone the device disappears from DirectInput, so games stop
# seeing the joystick. A virtual pad (ViGEmBus) is installed first so games keep
# a controller.
#
# Run from an elevated PowerShell:
#   .\enable-hardware-mode.ps1
#   .\enable-hardware-mode.ps1 -Rollback
#
param(
    [switch]$Rollback,
    [switch]$PadOnly
)

$ErrorActionPreference = 'Stop'
$Vid = '06A3'
$Pid = '0762'
$ServiceName = 'x52pro-service'

function Assert-Admin {
    $principal = [Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()
    if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
        Write-Host 'This script changes drivers and must run elevated.' -ForegroundColor Yellow
        Write-Host 'Right-click PowerShell -> Run as administrator, then re-run it.' -ForegroundColor Yellow
        exit 1
    }
}

function Test-Signed([string]$Path) {
    $sig = Get-AuthenticodeSignature -FilePath $Path
    if ($sig.Status -ne 'Valid') {
        throw "refusing to run an unsigned package: $Path ($($sig.Status))"
    }
    Write-Host ("  signature: {0}" -f $sig.SignerCertificate.Subject) -ForegroundColor DarkGray
}

function Install-ViGEmBus {
    # The repository is archived (last release 2023) but the package is still
    # signed and works on Windows 11; it is the only widely available signed
    # virtual-pad driver with a documented API.
    $url = 'https://github.com/nefarius/ViGEmBus/releases/download/v1.22.0/ViGEmBus_1.22.0_x64_x86_arm64.exe'
    $setup = Join-Path $env:TEMP 'ViGEmBus_1.22.0_x64_x86_arm64.exe'
    if (-not (Test-Path $setup)) {
        Write-Host 'Downloading ViGEmBus (the virtual pad) ...' -ForegroundColor Cyan
        Invoke-WebRequest -Uri $url -OutFile $setup -UseBasicParsing
    }
    Test-Signed $setup
    Write-Host 'Running the ViGEmBus installer (click through it) ...' -ForegroundColor Cyan
    Start-Process $setup -Wait
    $svc = Get-Service -Name 'ViGEmBus' -ErrorAction SilentlyContinue
    if (-not $svc) {
        Write-Host '  ViGEmBus service not found - the installer may have been cancelled.' -ForegroundColor Yellow
    } else {
        Write-Host "  ViGEmBus installed ($($svc.Status))." -ForegroundColor Green
    }
}

function Show-Rollback {
    Write-Host ''
    Write-Host 'To go back to HIDAPI mode (device returns to DirectInput, LEDs stop):' -ForegroundColor Yellow
    Write-Host '  1. Device Manager -> Human Interface Devices -> X52 Professional H.O.T.A.S.'
    Write-Host '  2. Right-click -> Update driver -> Search automatically for drivers'
    Write-Host '  3. Restart the service:  Restart-Service ' -NoNewline
    Write-Host $ServiceName
    Write-Host ''
}

Assert-Admin

if ($Rollback) {
    Show-Rollback
    Write-Host 'Attempting to rebind the stock HID driver ...' -ForegroundColor Cyan
    $inf = Join-Path $env:WINDIR 'INF\input.inf'
    if (Test-Path $inf) {
        & pnputil.exe /add-driver $inf /install | Out-Host
    }
    Restart-Service $ServiceName -ErrorAction SilentlyContinue
    & "$PSScriptRoot\..\target\release\x52probe.exe" caps
    exit 0
}

Write-Host ''
Write-Host 'X52 Pro hardware mode' -ForegroundColor Green
Write-Host '---------------------'
Write-Host 'This enables the MFD, LEDs and hardware clock by binding WinUSB to the'
Write-Host 'controller, and installs a virtual pad so games keep seeing a controller.'
Write-Host ''
Write-Host 'Without the virtual pad the joystick would vanish from every game, which'
Write-Host 'is why it is installed first.' -ForegroundColor Yellow
Write-Host ''

if (-not $PadOnly) {
    Install-ViGEmBus
}

# WinUSB binding needs a driver package with a Microsoft-signed catalog. Zadig
# ships the libusb project's pre-signed packages; a hand-written INF cannot be
# installed without one, which is why this step is interactive.
$zadig = Join-Path $PSScriptRoot 'zadig-2.9.exe'
if (-not (Test-Path $zadig)) {
    Write-Host ''
    Write-Host 'WinUSB binding is the one interactive step.' -ForegroundColor Cyan
    Write-Host 'Downloading Zadig (libusb project driver installer) ...'
    Invoke-WebRequest -Uri 'https://github.com/pbatard/libwdi/releases/download/v1.5.1/zadig-2.9.exe' -OutFile $zadig -UseBasicParsing
}
Test-Signed $zadig

Write-Host ''
Write-Host 'In Zadig:' -ForegroundColor Yellow
Write-Host '  1. Options -> List All Devices'
Write-Host "  2. Select 'X52 Professional H.O.T.A.S. ($Vid`:$Pid)'"
Write-Host '  3. Pick "WinUSB" in the driver box and press "Replace Driver"'
Write-Host '  4. Close Zadig'
Write-Host ''
Start-Process $zadig
Read-Host 'Press Enter once Zadig says the driver was installed'

Write-Host ''
Write-Host 'Restarting the service ...' -ForegroundColor Cyan
Restart-Service $ServiceName -ErrorAction SilentlyContinue
Start-Sleep -Seconds 3

$probe = Join-Path $PSScriptRoot '..\target\release\x52probe.exe'
if (Test-Path $probe) {
    & $probe caps
} else {
    Write-Host 'Build the release binaries first: cargo build --release' -ForegroundColor Yellow
}

Write-Host ''
Write-Host 'Done. In the panel, Transport should read "winusb" and the MFD should light up.' -ForegroundColor Green
Show-Rollback
