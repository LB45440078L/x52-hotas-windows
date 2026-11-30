# Feature checklist (ported from x52-hotas-linux)

Inventory of every capability in the Linux reference, with the Windows
implementation target. Status legend: `[x]` done and tested, `[~]` done and
verified live, `[ ]` outstanding.

Source of truth: `LB45440078L/x52-hotas-linux` @ `c3a282a`.

## 1. Protocol and transport

| Item | Linux reference | Windows target | Status |
| --- | --- | --- | --- |
| VID/PID | `06a3:0762` | same | [x] |
| Vendor command | control `0x40/0x91`, `wIndex`=cmd, `wValue`=data | WinUSB control transfer (`hardware` mode) | [x] |
| Pacing | 2 ms after each transfer | same | [x] |
| Retries / timeout | 3 / 5000 ms | same | [x] |
| MFD clear | `line_base \| 0x08` | same | [x] |
| MFD append | 8 × LE char pairs, 16 columns | same | [x] |
| MFD brightness | `0xb1` | same | [x] |
| LED brightness | `0xb2` | same | [x] |
| LED on/off | `0xb8`, `(id<<8)\|on` | same | [x] |
| Shift indicator | `0xfd`, `0x51`/`0x50` | same | [x] |
| Blink indicator | `0xb4`, `0x51`/`0x50` | same | [x] |
| Clock 1 | `0xc0`, h24<<15 \| hour<<8 \| minute | same | [x] |
| Clock 2/3 | `0xc1`/`0xc2`, offsets, 10-bit + sign + day fold | same | [x] |
| Date | `0xc4` month<<8\|day, `0xc8` year | same | [x] |
| Input report | 15 bytes, 39 buttons, hat, 4-bit ministick | same | [x] |

## 2. Device models

- [x] `Mfd` — 3×16 framebuffer, per-line dirty tracking, ASCII folding, truncate/pad
- [x] `Leds` — 11 logical LEDs, red/green wiring, amber = both, dirty tracking
- [x] `Clock` — base clock, two offset clocks, 12/24 h, date, system sync
- [x] `InputState` — normalisation per axis range, equality
- [x] `DriftMonitor` — mean/stddev/min/max/jitter/centre offset

## 3. Profiles

- [x] Schema 1, reject newer, JSON round-trip
- [x] Settings: brightness, page, clock 24 h/date/offsets, grab, mode indicators,
      pinky shift, clutch shift, clock label, custom text, telemetry source/lines
- [x] Modes 1–3: name, LED theme, MFD lines, buttons, shift_buttons
- [x] Axes: center/deadzone/saturation/curve/invert + `shape_axis`
- [x] Telemetry rules (`when`, `led`, `color`, `enabled`)
- [x] Action types: none, passthrough, key, mouse, wheel, macro, mode, mfd_page,
      exec, button
- [x] Shorthand actions (`"key:space"`, `"none"`, `"passthrough"`)
- [x] Validation, clamping, default/example profiles
- [x] Profile directory listing, name sanitising
- [ ] Import/export through the GUI and CLI

## 4. Engine

- [x] Hardware mode buttons, shift layer, clutch-as-shift
- [x] Passthrough fallback from shift layer to base layer
- [x] Hardwired MFD select / function / start-stop / reset unless bound
- [x] Macros: chords, tap/down/up, typed text, delays, scheduling, stuck-key release
- [x] Stopwatch: start/stop/reset/elapsed, `MM:SS.cc`
- [x] MFD rendering: clock, stopwatch, status, custom, profile, telemetry
- [x] Axis shaping, inversion, hat, ministick → second hat
- [x] Per-mode LED theme resolution

## 5. Rules and telemetry

- [x] Expression language: `||`/`or`, `&&`/`and`, `!`/`not`, comparisons, `+ - * /`,
      parentheses, unary minus, NaN semantics, error reporting
- [x] Rule evaluation, last matching rule wins
- [x] War Thunder HTTP source (`/state`, `/indicators`), 200 ms polling
- [x] Telemetry template formatter with `{value:spec}` and `--` fallback
- [x] Forced-LED reversion to the mode theme when a rule stops matching

## 6. Daemon / service

- [x] Device open, hot-plug reconnect (2 s backoff)
- [x] MFD refresh 2 Hz, clock re-program 5 s, state push 5 Hz, input frame 250 Hz cap
- [x] Session restore (profile, mode, page)
- [x] Autosave with quiet-period debounce
- [x] Link test (20 transfers, latency, frame rate)
- [x] Diagnostics checks (device, input endpoint, sink, rest position, stuck buttons)
- [x] Full IPC command set (24 commands)
- [x] State snapshot + compact input frame + action events
- [ ] Named-pipe server with user-session ACL
- [ ] Windows Service wrapper (Session 0), install/uninstall/autostart
- [ ] GUI presence detection for action dispatch

## 7. Clients

- [x] CLI: status, text, page, bright, clock, stopwatch, led, shift, mode, test,
      drift, settings, link, telemetry, profile (list/load/save/show/new/delete/
      export/import), watch, raw, reconnect, json
- [x] Probe: info, text, led, clock, listen, selftest, raw
- [x] GUI pages: Overview, Display, LEDs, Buttons, Test, Profiles, Telemetry,
      Settings
- [ ] System tray, start minimised, single instance
- [ ] NSIS installer, updater
- [ ] Keyboard/mouse/wheel injection in the user session (SendInput)

## 8. Deliberate platform differences

| Linux | Windows | Reason |
| --- | --- | --- |
| `uinput` virtual joystick | none in user-mode; ViGEmBus optional in hardware mode | requires a kernel driver |
| `evdev` grab for double-input suppression | not possible with `hidusb` bound | no filter driver; documented |
| `~/.config/x52pro` | `%ProgramData%\X52Pro` | shared between service and user session |
| unix socket | named pipe `\\.\pipe\x52pro-service` | Windows IPC |
| systemd user unit | Windows Service + startup shortcut | platform service model |
