; SPDX-License-Identifier: BSD-3-Clause
;
; NSIS hooks for the X52 Pro Control installer.
;
; Tauri copies the files; these macros do the things a file copy cannot:
; install vJoy, register the service, start it, and bind the device to WinUSB.
;
; Order is not negotiable. Binding WinUSB removes the device from DirectInput, so
; the vJoy virtual pad has to exist *before* the binding happens. If vJoy cannot
; be installed the binding is skipped entirely: a dark MFD with a working
; joystick beats a lit MFD with no joystick in any game.
;
; ExecWait is core NSIS on purpose: Tauri's template only adds the
; nsis_tauri_utils plugin, so nsExec::nsExec does not exist there and calling it
; aborts the whole bundle at link time ("Plugin function not found").

!macro NSIS_HOOK_POSTINSTALL
  ; Resources may land beside the app or under a resources\ directory depending
  ; on the bundler layout, so resolve both rather than assuming one.
  StrCpy $1 "$INSTDIR"
  ${IfNot} ${FileExists} "$1\x52-service.exe"
    ${If} ${FileExists} "$INSTDIR\resources\x52-service.exe"
      StrCpy $1 "$INSTDIR\resources"
    ${EndIf}
  ${EndIf}

  StrCpy $2 "$INSTDIR\driver"
  ${IfNot} ${FileExists} "$2\install-driver.ps1"
    StrCpy $2 "$INSTDIR\resources\driver"
  ${EndIf}

  StrCpy $3 "$INSTDIR\vendor"
  ${IfNot} ${FileExists} "$3\vjoy-2.2.2.0-setup.exe"
    StrCpy $3 "$INSTDIR\resources\vendor"
  ${EndIf}

  DetailPrint "Registering the X52 Pro service..."
  ExecWait '"$1\x52-service.exe" install' $0
  DetailPrint "Service install returned $0"

  ExecWait '"$1\x52-service.exe" start' $0
  DetailPrint "Service start returned $0"

  ; ---- vJoy -----------------------------------------------------------------
  ; Bundled unmodified from the vJoy project (MIT, see THIRD-PARTY-NOTICES.md).
  ;
  ; Detection uses the service key, not the driver file: this installer is 32-bit,
  ; so "$WINDIR\System32" is redirected to SysWOW64, where vjoy.sys does not
  ; exist. A file check therefore reports "not installed" on machines that have
  ; vJoy, re-runs the vendor setup, and that setup hangs waiting on a dialog when
  ; vJoy is already present - which wedges the whole install.
  ReadRegStr $4 HKLM "SYSTEM\CurrentControlSet\Services\vjoy" "ImagePath"

  ${If} $4 == ""
    ${If} ${FileExists} "$3\vjoy-2.2.2.0-setup.exe"
      DetailPrint "Installing vJoy (virtual joystick, MIT licence)..."
      ExecWait '"$3\vjoy-2.2.2.0-setup.exe" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART' $0
      DetailPrint "vJoy installer returned $0"
      Sleep 5000
      ReadRegStr $4 HKLM "SYSTEM\CurrentControlSet\Services\vjoy" "ImagePath"
    ${Else}
      DetailPrint "Bundled vJoy installer missing from $3"
    ${EndIf}
  ${Else}
    DetailPrint "vJoy already installed - leaving it alone"
  ${EndIf}

  ; ---- WinUSB binding, only with a pad in place -----------------------------
  ${If} $4 == ""
    MessageBox MB_ICONEXCLAMATION|MB_OK \
      "vJoy could not be installed, so the X52 Pro was left on the standard HID driver.$\r$\n$\r$\nThe joystick keeps working in games, but the MFD and LEDs stay off.$\r$\n$\r$\nThe vJoy installer is in the app folder under vendor\. Install it, then run driver\install-driver.ps1 to switch the display on."
  ${Else}
    ${If} ${FileExists} "$2\install-driver.ps1"
      DetailPrint "Binding the X52 Pro to WinUSB (this enables the MFD and LEDs)..."
      ExecWait '"$WINDIR\Sysnative\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -ExecutionPolicy Bypass -File "$2\install-driver.ps1"' $0
      DetailPrint "Driver binding returned $0"
    ${Else}
      DetailPrint "Driver package not found - the MFD and LEDs stay dark until it is installed."
    ${EndIf}
  ${EndIf}

  ; Give the service a moment before the panel's first connection attempt.
  Sleep 1500
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  StrCpy $1 "$INSTDIR"
  ${IfNot} ${FileExists} "$1\x52-service.exe"
    ${If} ${FileExists} "$INSTDIR\resources\x52-service.exe"
      StrCpy $1 "$INSTDIR\resources"
    ${EndIf}
  ${EndIf}

  DetailPrint "Stopping the X52 Pro service..."
  ExecWait '"$1\x52-service.exe" stop' $0

  ; A running service holds its own binary open, and NSIS deletes files only
  ; after this hook returns - so the delete silently fails and the uninstall
  ; leaves a dead service behind. Give it time to stop, then force the process.
  Sleep 2500
  ExecWait '"$SYSDIR\taskkill.exe" /F /IM x52-service.exe' $0
  Sleep 1000

  ExecWait '"$1\x52-service.exe" uninstall' $0

  ; Belt and braces: if the service record survived, remove it directly.
  ExecWait '"$SYSDIR\sc.exe" delete x52pro-service' $0

  ; Put the device back on the stock HID driver so uninstalling leaves the
  ; joystick usable in games, exactly as it was before installing.
  StrCpy $2 "$INSTDIR\driver"
  ${IfNot} ${FileExists} "$2\install-driver.ps1"
    StrCpy $2 "$INSTDIR\resources\driver"
  ${EndIf}
  ${If} ${FileExists} "$2\install-driver.ps1"
    DetailPrint "Returning the device to the stock HID driver..."
    ExecWait '"$WINDIR\Sysnative\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -ExecutionPolicy Bypass -File "$2\install-driver.ps1" -Rollback' $0
  ${EndIf}

  ; vJoy is deliberately left installed. It is a general-purpose virtual joystick
  ; the user may rely on for other devices, and removing a kernel driver that
  ; other software may reference is not this uninstaller's call.
!macroend