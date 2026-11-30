# Installing on Windows 11

The installer is a single `.exe`. It sets up three things and needs no manual
driver work:

1. **The control panel** — a normal desktop app, with a Start menu entry and an
   uninstaller.
2. **The service** — a Windows service that starts automatically at boot and owns
   the hardware, so the MFD, LEDs and button remapping keep working with the
   panel closed.
3. **The WinUSB binding** — the driver swap that makes the MFD and LEDs reachable
   at all. This used to require Zadig; it is now part of the install.

## Why a driver swap is needed

The retail X52 Pro firmware declares one interface with a single 16-byte input
report and **no output or feature reports**. That is why every HID-based approach
fails with `ERROR_INVALID_FUNCTION`: there is nothing to write to. The MFD, LEDs
and clock are driven by a vendor control request (`bmRequestType 0x40`,
`bRequest 0x91`) on endpoint 0, and on Windows the only user-mode route to that
is `winusb.sys`.

Binding WinUSB removes the device from DirectInput, so the service publishes a
vJoy pad (128 buttons, 8 axes, 4 hats) to keep games working. That is why the
service is installed and started *before* the driver is bound, and why uninstall
puts the device back on the stock HID driver.

## What the installer runs

In order, from `crates/x52-gui/installer/hooks.nsh`:

```
x52-service.exe install     register the service (auto-start)
x52-service.exe start       start it now
install-driver.ps1          trust the package, stage it, bind WinUSB
```

Uninstall reverses it: stop the service, remove it, then
`install-driver.ps1 -Rollback` returns the device to `hidusb`.

## Manual equivalents

Everything the installer does can be run by hand from an elevated shell:

```powershell
# service
.\x52-service.exe install
.\x52-service.exe start
.\x52-service.exe status
.\x52-service.exe stop
.\x52-service.exe uninstall

# driver
.\installer\install-driver.ps1            # bind WinUSB
.\installer\install-driver.ps1 -Rollback  # back to the stock HID driver
```

## Toggling the service from the app

**Settings → Windows service** has Install / Start / Stop / Remove. The panel
never runs elevated, so each action launches the service binary through an
elevated child and Windows shows its own consent prompt. Dismissing the prompt
changes nothing.

## The driver package

`installer/driver/` contains what ships:

| File | Purpose |
|---|---|
| `x52pro-winusb.inf` | one model entry for `USB\VID_06A3&PID_0762`, pulling in Microsoft's `winusb.inf` sections |
| `x52pro-winusb.cat` | catalog signed by the project certificate |
| `x52pro.cer` | the certificate, imported into Trusted Root + Trusted Publisher |

Nothing third-party runs in the kernel: `winusb.sys` is Microsoft's own driver.
The catalog only proves the INF is intact and comes from a publisher the machine
trusts.

Rebuild it with `installer\build-driver.ps1` (needs the Windows Driver Kit for
`inf2cat` and the Windows SDK for `signtool`). **This is a build-time dependency
only** — the generated package is committed, so users never need the WDK.

## Auto-update

The updater plugin is wired but inert until a signing key exists. Generate one
and keep the private key in CI secrets, never in the repo:

```powershell
npx @tauri-apps/cli signer generate -w .tauri/x52pro.key
```

Then set `bundle.createUpdaterArtifacts` back to `true` and export
`TAURI_SIGNING_PRIVATE_KEY` (path or contents) plus
`TAURI_SIGNING_PRIVATE_KEY_PASSWORD` when building. Publish the generated
`.sig` files and `latest.json` next to the installer; point
`plugins.updater.endpoints` at it.
