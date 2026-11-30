<p align="center">
  <img src="installer/icon-source.png" width="120" alt="X52 Pro Control">
</p>

<h1 align="center">X52 Pro Control for Windows</h1>

<p align="center">
  Gives the Logitech/Saitek X52 Pro its MFD, LEDs and hardware clock back on
  Windows 11 — plus profiles, three modes with a shift layer, and button
  remapping to keys and mouse.
</p>

<p align="center">
  <a href="../../actions/workflows/ci.yml"><img src="../../actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="../../releases/latest"><img src="https://img.shields.io/github/v/release/LB45440078L/x52-hotas-windows?display_name=tag" alt="Latest release"></a>
  <img src="https://img.shields.io/badge/licence-BSD--3--Clause-blue" alt="BSD-3-Clause">
  <img src="https://img.shields.io/badge/platform-Windows%2011%20x64-0078D6" alt="Windows 11 x64">
  <img src="https://img.shields.io/badge/Rust%20%2B%20Tauri%20v2-000000" alt="Rust + Tauri v2">
  <a href="THIRD-PARTY-NOTICES.md"><img src="https://img.shields.io/badge/bundles-vJoy%20(MIT)-green" alt="Bundles vJoy"></a>
</p>

<p align="center">
  <img src="docs/images/overview.jpg" width="880"
       alt="The control panel: circular stick gimbal, MFD mirror, mode selector and live axis bars">
</p>

---

## Why this exists

The retail X52 Pro firmware declares a single HID interface with one 16-byte
input report and **no output or feature reports**. Every HID-based approach
therefore fails with `ERROR_INVALID_FUNCTION`: there is nothing to write to. The
MFD, LEDs and clock are driven by a vendor control request
(`bmRequestType 0x40`, `bRequest 0x91`) on endpoint 0, and on Windows the only
user-mode route to that is `winusb.sys`.

Binding WinUSB removes the device from DirectInput, so this project also
publishes a full-fidelity virtual pad (128 buttons, 8 axes, 4 hats) through vJoy.
Games keep a controller; you get your display back.

This is a Windows port of [x52-hotas-linux](https://github.com/LB45440078L/x52-hotas-linux).
See [docs/FEATURE-PARITY.md](docs/FEATURE-PARITY.md) for the capability-by-capability
comparison.

## What you get

| | |
|---|---|
| **MFD** | Three lines, 16 characters, the 256-glyph character set, brightness |
| **LEDs** | Every button LED with red / green / amber, brightness, blink, shift indicator |
| **Clocks** | Clock 1 plus two offsets, 12/24 h, date, stopwatch |
| **Profiles** | JSON profiles, three modes, shift layer, LED rules, autosave |
| **Remapping** | Any button to a key, mouse button or wheel, per mode and shift layer |
| **Live feedback** | 50 Hz axis bars, circular gimbal, hat and ministick, button readout |
| **Diagnostics** | Health check, axis drift and jitter, USB link latency |
| **Architecture** | A Windows service that owns the hardware, a panel that talks to it |

## Install

Download `X52 Pro Control_x.y.z_x64-setup.exe` from
[Releases](../../releases) and run it. It installs four things in one step:

1. the control panel, with desktop and Start menu shortcuts;
2. a Windows service that starts at boot and owns the hardware;
3. **vJoy**, the virtual joystick that keeps games seeing a controller once
   WinUSB takes the device out of DirectInput (bundled unmodified, MIT — see
   [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md));
4. the WinUSB binding — **no driver installation, no Zadig, nothing manual**.

vJoy is installed first on purpose. If it cannot be installed the WinUSB binding
is skipped, leaving the joystick working in games with the MFD dark — a lit
display is not worth losing the stick for. An existing vJoy installation is never
overwritten, and uninstalling leaves it in place.

Uninstalling removes the service and returns the joystick to the stock HID
driver, so games see it again exactly as before.

Full detail, including manual commands and rollback: [docs/INSTALL.md](docs/INSTALL.md).

## Build from source

Prerequisites: Rust with the MSVC toolchain, Node (for the Tauri CLI), and
Visual Studio Build Tools with the Windows 11 SDK.

```powershell
git clone https://github.com/<owner>/x52-hotas-windows.git
cd x52-hotas-windows

cargo test --workspace          # 104 tests
npx @tauri-apps/cli build       # panel + service + NSIS installer
```

The installer lands in `target\release\bundle\nsis\`.

To rebuild the signed WinUSB driver package you additionally need the Windows
Driver Kit (`winget install Microsoft.WindowsWDK.10.0.22621`); the generated
package is committed, so this is only needed when the INF changes:

```powershell
.\installer\build-driver.ps1
```

## Architecture

```
x52-gui (Tauri / WebView2)  ── named pipe ──▶  x52-service (Session 0)
   panel, tray, updater                          owns WinUSB + the vendor channel
                                                 publishes the vJoy pad
                                                 replays remapped input? no —
                                                 the panel does, via SendInput
```

The split is not optional: a service in Session 0 cannot inject input into the
user's desktop, so it emits actions over IPC and the panel replays them with
`SendInput`. The service never touches the interactive session; the panel never
touches the driver.

## Repository layout

```
crates/x52-core      protocol, profile model, engine, rules, diagnostics, WinUSB, vJoy
crates/x52-service   daemon, named-pipe IPC, Windows service host
crates/x52-gui       Tauri panel + web frontend + NSIS hooks
crates/x52-cli       x52ctl and x52probe
installer/           driver package, build and signing scripts
docs/                install, hardware mode, feature parity
profiles/            default and demo profiles
```

## Screenshots

**Overview** — circular stick gimbal with twist arc, a live mirror of the MFD, the
mode selector, and every axis at 50 Hz.

<p align="center">
  <img src="docs/images/overview.jpg" width="880" alt="Overview: gimbal, MFD mirror, mode, axes">
</p>

**Test** — live input including hat, ministick and a button readout that names the
button number being pressed, alongside a health check that runs on open.

<p align="center">
  <img src="docs/images/test-page.jpg" width="880" alt="Test page: live input, button readout and diagnostics">
</p>

## Known limitations

- The ministick's Y axis has no free axis on the default vJoy device (`Wheel` is
  disabled), so only its X half reaches games. The panel shows both.
- War Thunder telemetry is implemented but has not been exercised against the game.
- The installer is signed with a project certificate, so SmartScreen still warns.
  A CA-issued certificate is required for a clean prompt.
- Auto-update is wired and signed, but the endpoint must be pointed at wherever
  releases are hosted.

## Licence

BSD-3-Clause, matching the Linux reference. See [LICENSE](LICENSE).
