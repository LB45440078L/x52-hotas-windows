# Installing on Windows 11

The installer is a single `.exe`. It sets up four things and needs no manual
driver work:

1. **The control panel** — a normal desktop app, with a Start menu entry and an
   uninstaller.
2. **The service** — a Windows service that starts automatically at boot and owns
   the hardware, so the MFD, LEDs and button remapping keep working with the
   panel closed.
3. **vJoy** — the virtual joystick that replaces the device in DirectInput once
   WinUSB is bound. Bundled unmodified under the MIT licence; see
   [THIRD-PARTY-NOTICES.md](../THIRD-PARTY-NOTICES.md).
4. **The WinUSB binding** — the driver swap that makes the MFD and LEDs reachable
   at all. This used to require Zadig; it is now part of the install.

vJoy is installed **before** the binding. If it fails to install, the binding is
skipped and the joystick stays on the stock driver: games keep seeing it, the MFD
stays dark, and the installer says so rather than leaving a silent half-state.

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

The updater is live: `createUpdaterArtifacts` is on, a minisign keypair exists, and
the public key is embedded in `crates/x52-gui/tauri.conf.json`.

**The private key is not in the repository and must never be.** It lives at
`%USERPROFILE%\.tauri\x52pro.key` with its password beside it, and both are copied
to repository secrets so CI can sign. Losing either means you can never sign
another update for installed copies — keep an offline backup.

### Releases are automatic

Push a version tag and CI does the rest:

```powershell
git tag -a v0.1.1 -m "X52 Pro Control v0.1.1"
git push origin v0.1.1
```

`.github/workflows/release.yml` builds, tests, signs, and publishes three assets.
**All three are required** and the updater fails without any one of them:

```
X52 Pro Control_x.y.z_x64-setup.exe       the installer
X52 Pro Control_x.y.z_x64-setup.exe.sig   its minisign signature
latest.json                               the manifest the updater fetches
```

### Building one locally

```powershell
.\installer\build-release.ps1
```

The script reads the key and its password from disk, because passing them as
arguments puts them in shell history.

### Two traps worth knowing

**Asset names.** GitHub rewrites spaces in uploaded asset names to dots, so
`X52 Pro Control_...exe` is published as `X52.Pro.Control_...exe`. A manifest URL
built from the local filename therefore 404s and the updater fails before it
downloads anything. The workflow uploads the installer first, reads the real
`browser_download_url` from the API, and only then writes the manifest.

**Draft and pre-release.** The endpoint is `/releases/latest/download/`, which
resolves only for the newest release when it is neither a draft nor a
pre-release. Marking a release either way silently breaks updates for everyone.

Rotating the key: generate a new pair, replace `pubkey` in the config, and accept
that already-installed copies cannot be updated by the new key.

## Code signing

The driver *catalog* is signed (see above). The installer itself is not, so
SmartScreen will warn on the `.exe` until it is signed with a certificate from a
trusted CA. That is a purchase, not a code change — `installer\sign-installer.ps1`
wraps `signtool` so it is a one-line step once the certificate exists.
