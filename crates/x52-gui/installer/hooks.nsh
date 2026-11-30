; SPDX-License-Identifier: BSD-3-Clause
;
; NSIS hooks for the X52 Pro Control installer.
;
; Tauri copies the files; these macros do the things a file copy cannot:
; register the service, start it, and bind the device to WinUSB.
;
; Order matters. The service is installed and started *before* the driver is
; bound, because binding WinUSB takes the device out of DirectInput and the
; service's virtual pad is what replaces it. Doing it the other way round leaves
; a window where games see no joystick at all.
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

  DetailPrint "Registering the X52 Pro service..."
  ExecWait '"$1\x52-service.exe" install' $0
  DetailPrint "Service install returned $0"

  ExecWait '"$1\x52-service.exe" start' $0
  DetailPrint "Service start returned $0"

  ${If} ${FileExists} "$2\install-driver.ps1"
    DetailPrint "Binding the X52 Pro to WinUSB (this enables the MFD and LEDs)..."
    ExecWait '"$WINDIR\Sysnative\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -ExecutionPolicy Bypass -File "$2\install-driver.ps1"' $0
    DetailPrint "Driver binding returned $0"

    ; WinUSB takes the device out of DirectInput, so the vJoy pad is what keeps a
    ; controller visible to games. If vJoy is missing the service disables the pad
    ; and games see nothing - so say so loudly instead of failing quietly.
    ${IfNot} ${FileExists} "$WINDIR\System32\drivers\vjoy.sys"
      MessageBox MB_ICONEXCLAMATION|MB_OK \
        "The X52 Pro was switched to WinUSB, which enables the MFD and LEDs, but vJoy is not installed.$\r$\n$\r$\nWinUSB removes the device from DirectInput, so until vJoy is installed games will not see a joystick.$\r$\n$\r$\nInstall vJoy 2.2.2.0 from https://sourceforge.net/projects/vjoystick/ and reboot, or run installer\install-driver.ps1 -Rollback to put the joystick back on the standard driver."
    ${EndIf}
  ${Else}
    DetailPrint "Driver package not found - the MFD and LEDs stay dark until it is installed."
  ${EndIf}

  ; Give the service a moment before the panel's first connection attempt.
  Sleep 1500
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  FileOpen $9 "$TEMP\x52-hooks.log" a
  FileWrite $9 "preuninstall: start, INSTDIR=$INSTDIR$\r$\n"
  FileClose $9

  StrCpy $1 "$INSTDIR"
  ${IfNot} ${FileExists} "$1\x52-service.exe"
    ${If} ${FileExists} "$INSTDIR\resources\x52-service.exe"
      StrCpy $1 "$INSTDIR\resources"
    ${EndIf}
  ${EndIf}

  DetailPrint "Stopping the X52 Pro service..."
  ExecWait '"$1\x52-service.exe" stop' $0
  FileOpen $9 "$TEMP\x52-hooks.log" a
  FileWrite $9 "preuninstall: stop returned $0$\r$\n"
  FileClose $9

  ; A running service holds its own binary open, and NSIS deletes files only
  ; after this hook returns - so the delete silently fails and the uninstall
  ; leaves a dead service behind. Give it time to stop, then force the process.
  Sleep 2500
  ExecWait '"$SYSDIR\taskkill.exe" /F /IM x52-service.exe' $0
  Sleep 1000

  ExecWait '"$1\x52-service.exe" uninstall' $0
  FileOpen $9 "$TEMP\x52-hooks.log" a
  FileWrite $9 "preuninstall: uninstall returned $0$\r$\n"
  FileClose $9

  ; Belt and braces: if the service record survived, remove it directly.
  ExecWait '"$SYSDIR\sc.exe" delete x52pro-service' $0
  FileOpen $9 "$TEMP\x52-hooks.log" a
  FileWrite $9 "preuninstall: sc delete returned $0$\r$\n"
  FileClose $9

  ; Put the device back on the stock HID driver so uninstalling leaves the
  ; joystick usable in games, exactly as it was before installing.
  StrCpy $2 "$INSTDIR\driver"
  ${IfNot} ${FileExists} "$2\install-driver.ps1"
    StrCpy $2 "$INSTDIR\resources\driver"
  ${EndIf}
  ${If} ${FileExists} "$2\install-driver.ps1"
    DetailPrint "Returning the device to the stock HID driver..."
    ExecWait '"$WINDIR\Sysnative\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -ExecutionPolicy Bypass -File "$2\install-driver.ps1" -Rollback' $0
    FileOpen $9 "$TEMP\x52-hooks.log" a
    FileWrite $9 "preuninstall: rollback returned $0$\r$\n"
    FileClose $9

    ; If the script failed, do the minimum by hand so uninstalling can never
    ; leave the joystick bound to WinUSB with no service publishing a pad.
    ${If} $0 != 0
      ExecWait '"$SYSDIR\pnputil.exe" /delete-driver x52pro-winusb.inf /uninstall /force' $0
      ExecWait '"$SYSDIR\pnputil.exe" /scan-devices' $0
    ${EndIf}
  ${Else}
    FileOpen $9 "$TEMP\x52-hooks.log" a
    FileWrite $9 "preuninstall: driver package missing, device may stay on WinUSB$\r$\n"
    FileClose $9
  ${EndIf}
!macroend
