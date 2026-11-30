# Third-party components

X52 Pro Control is BSD-3-Clause (see [LICENSE](../LICENSE)). It redistributes one
third-party component, unchanged, for the reason described below.

---

## vJoy 2.2.2.0

| | |
|---|---|
| **Component** | vJoy — "Virtual Joystick", Windows kernel driver plus installer |
| **Version bundled** | 2.2.2.0 |
| **File shipped** | `installer/vendor/vjoy-2.2.2.0-setup.exe` (11 482 272 bytes) |
| **Licence** | MIT |
| **Copyright** | Copyright (c) 2017 Shaul Eizikovich |
| **Upstream** | https://github.com/shauleiz/vJoy |
| **Maintained fork** | https://github.com/jshafer817/vJoy |
| **Downloaded from** | https://sourceforge.net/projects/vjoystick/files/latest/download |
| **Signature** | Authenticode **Valid**, signer *On-site Dental Systems (Justin Shafer)* |

### Why it is here

The MFD, LEDs and clock are only reachable through a vendor control transfer on
endpoint 0, which on Windows requires the device to be bound to WinUSB. Binding
WinUSB removes the X52 Pro from DirectInput, so games would stop seeing a
joystick entirely.

vJoy supplies the replacement: a virtual device with enough capacity for this
stick (128 buttons, 8 axes, 4 hats). Our service feeds it from the real hardware.
Without vJoy, the display works but the joystick disappears from games — which is
why the installer refuses to bind WinUSB unless vJoy is present.

### How it is used

The installer runs the vendor's own setup silently:

```
vjoy-2.2.2.0-setup.exe /VERYSILENT /SUPPRESSMSGBOXES /NORESTART
```

This happens **only if `%WINDIR%\System32\drivers\vjoy.sys` is absent** — an
existing vJoy installation is never overwritten, and no vJoy files are modified,
repackaged or linked against. Nothing of vJoy is compiled into this project; it
is a separate driver installed by its own installer.

### Disclaimer

vJoy is an independent project and is not affiliated with, endorsed by, or
supported by X52 Pro Control or its contributors. Problems with vJoy itself —
driver signing on unusual Windows builds, device-limit configuration, or anything
in the vJoy control panel — belong with the vJoy maintainers, not here. This
project only calls its published installer and feeds the device it creates.

The bundled binary is redistributed unmodified under the MIT terms below, which
require the copyright notice to travel with it.

### Licence text

```
MIT License

Copyright (c) 2017 Shaul Eizikovich

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

---

## Build-time and runtime dependencies (not redistributed)

These are dependencies fetched by the package manager, not shipped in the
installer, so their licences apply to the build and to the resulting binaries
where the linker requires it:

- `hidapi` (MIT), `serde`/`serde_json` (MIT/Apache-2.0), `chrono` (MIT/Apache-2.0)
- `tauri` and `tauri-plugin-updater` (MIT/Apache-2.0), WebView2 runtime
  (Microsoft, distributed by Windows)
- `winusb.sys` — Microsoft's own driver, referenced by our INF rather than
  redistributed

`installer/driver/x52pro-winusb.inf` contains only a model entry for this device
and pulls in Microsoft's `winusb.inf` sections. No third-party code runs in the
kernel as a result of this project.