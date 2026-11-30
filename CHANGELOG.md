# Changelog

All notable changes are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and this project uses
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.1.0] — first public release

A Windows port of [x52-hotas-linux](https://github.com/LB45440078L/x52-hotas-linux).
The MFD, LEDs and hardware clock work on Windows 11, which they previously could
not, and the joystick keeps working in games.

### Added

- **MFD control** — three lines of 16 characters, the 256-glyph character set,
  brightness, clock with two offsets, 12/24 hour mode, date and stopwatch.
- **LED control** — every button LED with red/green/amber, brightness, blink and
  the shift indicator.
- **Profiles** — JSON profiles compatible with the Linux schema, three modes with
  a shift layer, LED rules, autosave.
- **Button remapping** — any button to a key, mouse button or wheel, per mode and
  shift layer, replayed with `SendInput` from the panel's session.
- **Windows service** — owns the hardware in Session 0 and starts at boot.
- **Virtual pad** — publishes a 128-button, 8-axis, 4-hat vJoy device so games
  keep a controller once WinUSB takes the device out of DirectInput. vJoy 2.2.2.0
  is bundled unmodified (MIT, © 2017 Shaul Eizikovich) and installed automatically;
  see [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).
- **Unattended driver install** — the WinUSB binding is part of the installer,
  with a signed driver package and a working rollback on uninstall.
- **Control panel** — Tauri app with a circular stick preview, 50 Hz axis bars,
  a live button readout showing which button number is pressed, profiles, LEDs,
  telemetry and diagnostics.
- **CLI** — `x52ctl` and `x52probe` for scripting and debugging.
- **Installer** — NSIS `.exe` that sets up the panel, the service and the driver
  in one step; uninstall restores the stock HID driver.
- **Auto-update** — signed update artifacts and a manifest generator.

### Known limitations

- The ministick's Y axis has no free axis on the default vJoy device, so only its
  X half reaches games.
- War Thunder telemetry is implemented but has not been exercised against the game.
- The installer is signed with a project certificate, so SmartScreen still warns.
- The update endpoint must be pointed at the release host before updates work.
