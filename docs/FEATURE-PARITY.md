# Feature parity: Linux → Windows

Status of every capability in the Linux reference (`x52-hotas-linux`) against the
Windows port. "Verified" means exercised on the attached device, not merely
implemented.

## Core protocol

| Capability | Linux | Windows | Status |
|---|---|---|---|
| Vendor control request `0x40 / 0x91` | libusb, interface left bound | WinUSB control transfer | **verified** |
| LED colour and on/off | `0xb8`, bit/state pairs | same encoding | **verified** |
| LED brightness | `0xb2`, 0–128 | same | **verified** |
| MFD brightness | `0xb1`, 0–128 | same | **verified** |
| MFD text, 3 lines × 16 chars | `0xd1/0xd2/0xd4`, clear `\|0x08` | same | **verified** |
| MFD character set | 256-entry table | ported table | ported |
| Clock 1 (24 h flag, hh, mm) | `0xc0` | same | **verified** |
| Clock 2 / 3 offsets | `0xc1/0xc2` | same | ported |
| Date | `0xc3/c4/c8` | same | **verified** |
| Shift indicator | `0xfd`, on/off | same | **verified** |
| Blink (clutch + POV 1) | `0xb4` | same | ported |
| Input report decode | 15-byte report, 39 buttons, hat, ministick | same bitfield | **verified** |

## Application behaviour

| Capability | Linux | Windows | Status |
|---|---|---|---|
| Profile schema (JSON) | `schema: 1` | byte-compatible | **verified** (fixtures) |
| 3 modes + shift layer | `clutch_as_shift`, `shift_on_pinky` | same | **verified** |
| Button remapping to keys | uinput | `SendInput` from the session agent | ported |
| Mouse buttons / wheel | uinput | `SendInput` | ported |
| LED rules engine | expression language | sandboxed port | ported (102 tests) |
| Hot-plug handling | udev + retry | 2 s reconnect loop | **verified** |
| Autosave on quiet period | 1.2 s | same | ported |
| Axis drift diagnostics | 3 % warn / 8 % fail | same thresholds | **verified** |
| War Thunder telemetry | HTTP `:8111` | same | ported, not exercised |
| Debugging CLI | `x52output`, `x52probe` | `x52ctl`, `x52probe` | **verified** |

## Windows-specific work (no Linux equivalent)

| Item | Why it exists | Status |
|---|---|---|
| Windows service (Session 0) | hardware ownership, start at boot | **verified** |
| Named-pipe IPC + DACL | service ↔ panel across sessions | **verified** |
| Session agent (`SendInput`) | Session 0 has no interactive desktop | **verified** |
| Virtual pad via vJoy | WinUSB removes the device from DirectInput | **verified** |
| WinUSB bind/rollback scripts | MFD/LED reachability, unattended | **verified** |
| NSIS installer + hooks | one-click install of all three parts | **verified** (install and uninstall) |

## Known gaps

- **Ministick Y** has no free vJoy axis on the default device (`Wheel` is
  disabled). Its X half rides on `Dial`; the panel shows both.
- **Telemetry** is implemented but untested — War Thunder is not installed here.
- **Auto-update** is wired but inert until a minisign keypair exists; see
  `docs/INSTALL.md`.
