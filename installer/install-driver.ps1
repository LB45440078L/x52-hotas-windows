# SPDX-License-Identifier: BSD-3-Clause
#
# Installs the WinUSB binding for the X52 Pro, unattended.
#
# This replaces the manual Zadig step. It does three things:
#
#   1. trusts the package publisher (the catalog is signed by a certificate this
#      project generates; the machine has to know that certificate),
#   2. stages the driver package into the driver store,
#   3. rebinds the device onto winusb.sys.
#
# WinUSB is what makes the MFD, LEDs and hardware clock reachable, and it is also
# what removes the device from DirectInput - which is why the virtual pad must be
# running first. The installer sequences it that way.
#
#   .\install-driver.ps1            # bind WinUSB
#   .\install-driver.ps1 -Rollback  # return the device to the stock HID driver

param([switch]$Rollback)

$ErrorActionPreference = 'Stop'
$VendorId = '06A3'
$ProductId = '0762'
$HardwareId = "USB\VID_$VendorId&PID_$ProductId"

$Dir = Join-Path $PSScriptRoot 'driver'
# The installer places this script *inside* the driver folder, while the repo has
# it one level up. Accept both, or the packaged layout looks for driver\driver.
if (-not (Test-Path (Join-Path $Dir 'x52pro-winusb.inf'))) {
    $Dir = $PSScriptRoot
}
$inf = Join-Path $Dir 'x52pro-winusb.inf'
$cer = Join-Path $Dir 'x52pro.cer'

function Assert-Admin {
    $principal = [Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()
    if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
        throw 'driver installation needs an elevated shell'
    }
}

function Find-Device {
    Get-PnpDevice -PresentOnly -ErrorAction SilentlyContinue |
        Where-Object { $_.InstanceId -like "$HardwareId*" } |
        Where-Object { $_.InstanceId -notmatch '&MI_' } |
        Select-Object -First 1
}

Assert-Admin

if ($Rollback) {
    Write-Host 'returning the device to the stock HID driver ...' -ForegroundColor Cyan
    $dev = Find-Device
    if ($dev) {
        # Deleting the package is what actually returns the device to the stock
        # HID driver. Removing the node alone just reinstalls the same package,
        # because a staged driver outranks the generic one.
        $infPath = (Get-PnpDeviceProperty -InstanceId $dev.InstanceId -KeyName 'DEVPKEY_Device_DriverInfPath' -ErrorAction SilentlyContinue).Data
        if ($infPath) {
            Write-Host "  removing driver package $infPath" -ForegroundColor DarkGray
            & pnputil.exe /delete-driver $infPath /uninstall /force 2>&1 | Out-Host
            Start-Sleep -Seconds 2
        }
        & pnputil.exe /remove-device $dev.InstanceId 2>&1 | Out-Host
        Start-Sleep -Seconds 2
        & pnputil.exe /scan-devices 2>&1 | Out-Host
        Start-Sleep -Seconds 5
    }
    $after = Find-Device
    if ($after) {
        $svc = (Get-PnpDeviceProperty -InstanceId $after.InstanceId -KeyName 'DEVPKEY_Device_Service' -ErrorAction SilentlyContinue).Data
        Write-Host "device service is now: $svc" -ForegroundColor Green
    }
    exit 0
}

if (-not (Test-Path $inf)) { throw "missing driver package: $inf" }
if (-not (Test-Path $cer)) { throw "missing certificate: $cer" }

# 1. trust the publisher -----------------------------------------------------
# Without this the catalog is signed but the chain ends in an unknown root, and
# Windows refuses the package with 0x800B0109.
Write-Host 'trusting the package publisher ...' -ForegroundColor Cyan
foreach ($store in 'Root', 'TrustedPublisher') {
    $path = "Cert:\LocalMachine\$store"
    $already = Get-ChildItem $path | Where-Object { $_.Thumbprint -eq (Get-PfxCertificate $cer).Thumbprint }
    if ($already) {
        Write-Host "  already trusted in $store" -ForegroundColor DarkGray
    } else {
        Import-Certificate -FilePath $cer -CertStoreLocation $path | Out-Null
        Write-Host "  added to $store" -ForegroundColor Green
    }
}

# 2. stage the package -------------------------------------------------------
Write-Host 'staging the driver package ...' -ForegroundColor Cyan
$output = & pnputil.exe /add-driver $inf /install 2>&1
$output | Out-Host
if ($LASTEXITCODE -ne 0 -and ($output -join "`n") -notmatch 'already') {
    throw "pnputil could not stage the driver: $($output -join ' ')"
}

# 3. rebind the device -------------------------------------------------------
Write-Host 'binding WinUSB to the device ...' -ForegroundColor Cyan
Add-Type -Namespace ND -Name Dev -MemberDefinition @'
[DllImport("newdev.dll", SetLastError = true, CharSet = CharSet.Unicode)]
public static extern bool UpdateDriverForPlugAndPlayDevicesW(
    IntPtr hwndParent, string hardwareId, string fullInfPath, uint installFlags, out bool reboot);
'@

$reboot = $false
$ok = [ND.Dev]::UpdateDriverForPlugAndPlayDevicesW([IntPtr]::Zero, $HardwareId, $inf, 1, [ref]$reboot)
if (-not $ok) {
    $err = [Runtime.InteropServices.Marshal]::GetLastWin32Error()
    Write-Host "  update returned false (win32 $err); falling back to a device restart" -ForegroundColor DarkYellow
    $dev = Find-Device
    if ($dev) {
        & pnputil.exe /disable-device $dev.InstanceId 2>&1 | Out-Host
        Start-Sleep -Seconds 2
        & pnputil.exe /enable-device $dev.InstanceId 2>&1 | Out-Host
    }
}

Start-Sleep -Seconds 4

$dev = Find-Device
if (-not $dev) { throw 'the device disappeared during binding' }
$svc = (Get-PnpDeviceProperty -InstanceId $dev.InstanceId -KeyName 'DEVPKEY_Device_Service' -ErrorAction SilentlyContinue).Data
Write-Host "device service is now: $svc" -ForegroundColor Green

if ($svc -notmatch 'WinUSB') {
    throw "binding did not take: device is on '$svc'"
}
Write-Host 'WinUSB bound - the vendor channel is now available' -ForegroundColor Green
