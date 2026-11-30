# Hardware mode: why the driver has to change

The MFD, the LEDs and the hardware clock are not reachable through HID on
Windows. This page explains why, and what the project does about it.

## What the device exposes

Measured on the attached unit (`x52probe caps`):

| Probe | Result |
| --- | --- |
| `HidP_GetCaps` | `InputReportByteLength = 16`, `OutputReportByteLength = 0`, `FeatureReportByteLength = 0` |
| `HidD_SetFeature` | fails, Win32 error 1 (`ERROR_INVALID_FUNCTION`) |
| `HidD_SetOutputReport` | fails, Win32 error 1 |
| `WriteFile` on the HID handle | fails, Win32 error 1 |
| `ReadFile` | works, 16 bytes (report ID 0 + 15 bytes) |

The descriptor declares one interface with a single interrupt-IN endpoint. There
is no output endpoint and no feature report, so **there is nothing valid to
write**. This is not a bug in any library: `HidD_SetFeature` is being asked to
send a report type the device never declared.

## What the device actually accepts

A vendor control request on endpoint 0, with no data stage:

```
bmRequestType = 0x40   (host to device, vendor, recipient device)
bRequest      = 0x91
wIndex        = command
wValue        = argument
```

Every MFD, LED and clock operation is one of these. Confirmed against
[gx52's protocol notes](https://github.com/leinardi/gx52/blob/main/docs/protocol.md)
and exercised on this unit.

## Why WinUSB is the only route

A control transfer goes through whichever driver owns the device. With `hidusb`
bound, that stack only exposes the HID report API. `winusb.sys` exposes
`WinUsb_ControlTransfer`, which is exactly the primitive needed.

The alternatives were checked and are not alternatives:

- **WinRT `Windows.Devices.Usb`** requires the device to be bound to WinUSB too.
- **libusb / libusbK** are winusb.sys or a replacement with the same consequence.
- **Sending it as a HID feature report** cannot work: no such report exists.
- **A filter driver** would need kernel signing for a problem that user mode can already solve.

So the device is rebound to WinUSB, and that is what the installer does.

## The cost, and how it is paid

Binding WinUSB removes the device from DirectInput. Games stop seeing a
joystick. The service therefore publishes a virtual pad through **vJoy**, which
offers 128 buttons, 8 axes and 4 hats — enough for all 39 buttons, 7 axes, the
hat and the ministick.

ViGEmBus was rejected: it emulates an Xbox 360 pad, roughly 15 buttons and 6
axes, which would discard 24 of this stick's buttons.

This is why installation order matters: the service is installed and started
*before* the driver is bound, and uninstalling rebinds the stock HID driver.

## Status

| Piece | State |
| --- | --- |
| HIDAPI backend (input) | done, verified on hardware |
| WinUSB backend (control transfers + interrupt reads) | done, **verified on hardware** |
| Binding detection (`x52probe caps`, service auto-select) | done, verified |
| Driver package + unattended bind (`installer/install-driver.ps1`) | done, verified both directions |
| Driver rollback on uninstall | done, verified (device returns to `HidUsb`) |
| Virtual pad (vJoy) | done, verified by driver read-back |
| Service running in Session 0 | done, verified (WinUSB + pad reachable) |

## If something goes wrong

Return the device to the stock driver at any time:

```powershell
.\installer\install-driver.ps1 -Rollback
```

That deletes the WinUSB package rather than just the device node — a staged
driver outranks the generic one, so removing the node alone reinstalls WinUSB.

With the device back on `hidusb` the joystick works in games again, and the MFD
and LEDs go dark. Nothing is left in a broken state.
