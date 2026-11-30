# SPDX-License-Identifier: BSD-3-Clause
#
# Hardware mode for the X52 Pro: MFD, LEDs and the hardware clock.
#
# The vendor control channel (0x40/0x91) is only reachable from user mode through
# WinUSB, and WinUSB can only talk to the device while it is bound instead of
# hidusb. That swap removes the device from DirectInput, so games stop seeing a
# joystick unless a replacement pad is published.
#
# Hence two stages, in this order:
#
#   .\enable-hardware-mode.ps1            # stage 1: install the vJoy pad
#   .\enable-hardware-mode.ps1 -Swap      # stage 2: bind WinUSB, once the
#                                         #          service publishes the pad
#   .\enable-hardware-mode.ps1 -Rollback  # undo: device back to DirectInput
#
# vJoy, not ViGEmBus: ViGEmBus emulates an Xbox 360 pad (~15 buttons, 6 axes) and
# would discard 24 of the X52's 39 buttons. vJoy exposes 128 buttons, 8 axes and
# 4 hats, which matches the device.
#
param(
    [switch]$Swap,
    [switch]$Rollback
)

$ErrorActionPreference = 'Stop'
# NOTE: $PID is a read-only automatic variable in PowerShell (the process id),
# so the USB ids must not use that name.
$VendorId = '06A3'
$ProductId = '0762'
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
        throw "refusing to run a package whose signature is not valid: $Path ($($sig.Status))"
    }
    $subject = $sig.SignerCertificate.Subject -replace '^CN=([^,]+).*', '$1'
    Write-Host "  signed by: $subject" -ForegroundColor DarkGray
}

function Install-VJoy {
    $url = 'https://sourceforge.net/projects/vjoystick/files/latest/download'
    $setup = Join-Path $env:TEMP 'vJoySetup.exe'
    if (-not (Test-Path $setup)) {
        Write-Host 'Downloading vJoy (virtual pad, full fidelity) ...' -ForegroundColor Cyan
        Invoke-WebRequest -Uri $url -OutFile $setup -UseBasicParsing
    }
    Test-Signed $setup
    Write-Host 'Running the vJoy installer (click through it, keep the defaults) ...' -ForegroundColor Cyan
    Start-Process $setup -Wait

    $drivers = Get-PnpDevice -Class 'System' -ErrorAction SilentlyContinue |
        Where-Object { $_.FriendlyName -match 'vJoy' }
    if ($drivers) {
        Write-Host "  vJoy device present: $($drivers[0].FriendlyName)" -ForegroundColor Green
    } else {
        Write-Host '  vJoy device not found - the installer may have been cancelled.' -ForegroundColor Yellow
    }
}

function Show-Rollback {
    Write-Host ''
    Write-Host 'To return to HIDAPI mode (device back in DirectInput, LEDs stop):' -ForegroundColor Yellow
    Write-Host '  Device Manager -> Human Interface Devices -> X52 Professional H.O.T.A.S.'
    Write-Host '  Right-click -> Update driver -> Search automatically for drivers'
    Write-Host "  Restart-Service $ServiceName"
    Write-Host ''
}

Assert-Admin

if ($Rollback) {
    Write-Host 'Rebinding the stock HID driver ...' -ForegroundColor Cyan
    $inf = Join-Path $env:WINDIR 'INF\input.inf'
    if (Test-Path $inf) { & pnputil.exe /add-driver $inf /install | Out-Host }
    Start-Sleep -Seconds 2
    Restart-Service $ServiceName -ErrorAction SilentlyContinue
    & "$PSScriptRoot\..\target\release\x52probe.exe" caps
    Show-Rollback
    exit 0
}

if (-not $Swap) {
    Write-Host ''
    Write-Host 'X52 Pro hardware mode - stage 1 of 2 (virtual pad)' -ForegroundColor Green
    Write-Host '--------------------------------------------------'
    Write-Host 'Installs vJoy so games keep a full-fidelity controller (128 buttons,'
    Write-Host '8 axes, 4 hats) once the physical device leaves DirectInput.'
    Write-Host ''
    Write-Host 'This step is safe on its own: the stick keeps working through hidusb.'
    Write-Host ''
    Install-VJoy
    Write-Host ''
    Write-Host 'Stage 1 done. Run again with -Swap once the service publishes the pad.' -ForegroundColor Green
    exit 0
}

# ---------------------------------------------------------------------------
# Stage 2: bind WinUSB so the vendor channel opens up.
# ---------------------------------------------------------------------------
Write-Host ''
Write-Host 'X52 Pro hardware mode - stage 2 of 2 (bind WinUSB)' -ForegroundColor Green
Write-Host '--------------------------------------------------'
Write-Host 'This rebinds the controller to WinUSB. From then on DirectInput no'
Write-Host 'longer sees it, so the vJoy pad must already be working.' -ForegroundColor Yellow
Write-Host ''
$answer = Read-Host 'Type SWAP to continue'
if ($answer -ne 'SWAP') { Write-Host 'Aborted.'; exit 1 }

$zadig = Join-Path $PSScriptRoot 'zadig-2.9.exe'
if (-not (Test-Path $zadig)) {
    Write-Host 'Downloading Zadig (libusb project driver installer) ...' -ForegroundColor Cyan
    Invoke-WebRequest -Uri 'https://github.com/pbatard/libwdi/releases/download/v1.5.1/zadig-2.9.exe' -OutFile $zadig -UseBasicParsing
}
Test-Signed $zadig

Write-Host ''
Write-Host 'In Zadig:' -ForegroundColor Yellow
Write-Host '  1. Options -> List All Devices'
Write-Host "  2. Select 'X52 Professional H.O.T.A.S. ($VendorId`:$ProductId)'"
Write-Host '  3. Choose "WinUSB" and press "Replace Driver"'
Write-Host '  4. Close Zadig'
Write-Host ''
Start-Process $zadig
Read-Host 'Press Enter once Zadig reports the driver was installed'

Write-Host ''
Write-Host 'Restarting the service ...' -ForegroundColor Cyan
Restart-Service $ServiceName -ErrorAction SilentlyContinue
Start-Sleep -Seconds 3

$probe = Join-Path $PSScriptRoot '..\target\release\x52probe.exe'
if (Test-Path $probe) { & $probe caps } else { Write-Host 'Build first: cargo build --release' -ForegroundColor Yellow }

Write-Host ''
Write-Host 'Done. The panel transport should read "winusb" and the MFD should light.' -ForegroundColor Green
Show-Rollback
