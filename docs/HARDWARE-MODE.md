# Hardware mode: driving the MFD, LEDs and clock

The X52 Pro's display and lights are **not** HID output reports. They are vendor
control transfers:

```text
bmRequestType  0x40   Host -> Device, Vendor, Device
bRequest       0x91
wValue         data
wIndex         command
wLength        0
```

On Linux `libusb` can issue that against the device node while `usbhid` owns the
interface, because control transfers on endpoint 0 do not require claiming the
interface.

**Windows cannot do that from user mode.** Verified on the unit this port was
developed against (`bcdDevice 2000`, Logitech firmware 8.x):

| Probe | Result |
| --- | --- |
| `HidP_GetCaps` | `InputReportByteLength = 16`, `OutputReportByteLength = 0`, `FeatureReportByteLength = 0` |
| `HidD_SetFeature` | fails, Win32 error 1 (`ERROR_INVALID_FUNCTION`) |
| `HidD_SetOutputReport` | fails, Win32 error 1 |
| `WriteFile` on the HID handle | fails, Win32 error 1 |
| `ReadFile` | works, 16 bytes (report ID 0 + 15 bytes) |

The report descriptor declares no output and no feature report, so there is
nothing for HIDAPI to write to. `x52probe caps` prints this probe on demand.

## The two modes

### HIDAPI mode (default)

- Reads input at the device rate (~47 Hz measured here).
- Profiles, remapping to keyboard/mouse, macros, diagnostics, telemetry, the
  MFD *model* in the panel — all work.
- **LEDs, MFD and the hardware clock cannot be driven.** They stay dark.
- The physical stick stays visible to DirectInput, so games see it natively.

This is the default because it is the only mode that keeps the joystick working
in games with no driver installation.

### Hardware mode (WinUSB)

WinUSB is a Microsoft-supplied driver that *can* issue control transfers from
user mode. Binding it to the device replaces `hidusb`, which has two
consequences:

1. The vendor channel becomes reachable, so LEDs, MFD and clock work.
2. **The device disappears from DirectInput.** Games stop seeing a joystick
   unless a virtual pad is provided.

That second point is why hardware mode is not the default and is not silently
applied. It needs a virtual pad (ViGEmBus) to keep games working.

## Enabling hardware mode

1. Bind WinUSB to `USB\VID_06A3&PID_0762`. The pre-signed packages from the
   libusb project (Zadig) install without disabling driver signature
   enforcement; a hand-rolled INF cannot, because a driver package must carry a
   Microsoft-signed catalog.
2. Set the panel's **Settings → virtual pad** option once a pad provider exists.
3. Start the service with the `winusb` feature built in and the device bound:

   ```powershell
   cargo build -p x52-service --features winusb --release
   ```

To roll back, use Device Manager → *Update driver* → *Search automatically*, or
Zadig's *Replace Driver* with the HID driver.

## Status in this build

| Piece | State |
| --- | --- |
| Transport trait and mode plumbing | done |
| HIDAPI backend (input) | done, verified on hardware |
| WinUSB backend (control transfers + interrupt reads) | done, **not yet exercised** (needs the driver swap) |
| Binding detection (`x52probe caps`, service auto-select) | done, verified on hardware |
| Elevated installer (`installer/enable-hardware-mode.ps1`) | done, packages signature-checked |
| Virtual pad (vJoy client) | **not implemented** — vJoy is installed and verified; protocol captured below |
| Panel/CLI reporting of the limitation | done |

### vJoy protocol (verified from the upstream headers)

Fetched from `jshafer817/vJoy` (`inc/public.h`, `SDK/inc/vjoyinterface.h`), not
guessed:

- Device interface: `GUID_DEVINTERFACE_VJOY = {781EF630-72B2-11D2-B852-00C04FAD5101}`
- Open the interface path with `CreateFile`, then write a position with
  `DeviceIoControl(handle, 100, &position, sizeof(position), NULL, 0, &bytes, NULL)`
- `JOYSTICK_POSITION` starts with `BYTE bDevice` (1-based device index) followed
  by 18 `LONG` axis slots (`wAxisX`, `wAxisY`, `wAxisZ`, `wAxisXRot`,
  `wAxisYRot`, `wAxisZRot`, `wSlider`, `wDial`, `wWheel`, `wThrottle`,
  `wRudder`, `wAileron`, plus virtual axes), then `LONG lButtons` (button 1 =
  0x00000001) and four `DWORD` hat fields.
- `JOYSTICK_POSITION_V2` appends buttons 33–128, which is what makes a 39 button
  device possible.

The struct is **not** packed: on x64 `bDevice` is followed by 3 padding bytes
before the first `LONG`. Getting that wrong shifts every axis by one byte, which
is the classic symptom of "vJoy moves but the axes are garbage".
### Why the pad is a blocker, not a follow-up

Binding WinUSB removes the device from DirectInput, so games stop seeing a
joystick. Re-publishing one needs a driver with enough capacity for this device:
39 buttons, 7 axes, hat and ministick.

- **ViGEmBus** (signed, archived 2023) emulates an Xbox 360 pad: ~15 buttons and
  6 axes. Mapping 39 buttons onto it discards 24 of them, which is unusable for a
  HOTAS.
- **vJoy** (signed) exposes 128 buttons, 8 axes and 4 hats — enough for full
  fidelity. Its client protocol is the remaining implementation work.

So the swap is only safe once the vJoy client exists and has been tested against
an installed driver. Do the two together, not sequentially.

Every layer that touches hardware is behind the `Transport` trait, and the panel
and CLI both report `output_available: false` with this explanation rather than
pretending a write succeeded. The unit tests assert the exact `(command, value)`
stream against a recording transport, so the protocol side is ready for a WinUSB
backend that only has to move bytes.
