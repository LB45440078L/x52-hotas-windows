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
  nsExec::nsExec "$1\x52-service.exe" "install"
  Pop $0
  DetailPrint "Service install returned $0"

  nsExec::nsExec "$1\x52-service.exe" "start"
  Pop $0
  DetailPrint "Service start returned $0"

  ${If} ${FileExists} "$2\install-driver.ps1"
    DetailPrint "Binding the X52 Pro to WinUSB (this enables the MFD and LEDs)..."
    nsExec::nsExec "powershell.exe" "-NoProfile -ExecutionPolicy Bypass -File $\"$2\install-driver.ps1$\""
    Pop $0
    DetailPrint "Driver binding returned $0"
  ${Else}
    DetailPrint "Driver package not found - the MFD and LEDs stay dark until it is installed."
  ${EndIf}

  ; The service needs a moment before the panel's first connection succeeds.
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
  nsExec::nsExec "$1\x52-service.exe" "stop"
  Pop $0
  nsExec::nsExec "$1\x52-service.exe" "uninstall"
  Pop $0

  ; Put the device back on the stock HID driver so uninstalling leaves the
  ; joystick usable in games, exactly as it was before installing.
  StrCpy $2 "$INSTDIR\driver"
  ${IfNot} ${FileExists} "$2\install-driver.ps1"
    StrCpy $2 "$INSTDIR\resources\driver"
  ${EndIf}
  ${If} ${FileExists} "$2\install-driver.ps1"
    DetailPrint "Returning the device to the stock HID driver..."
    nsExec::nsExec "powershell.exe" "-NoProfile -ExecutionPolicy Bypass -File $\"$2\install-driver.ps1$\" -Rollback"
    Pop $0
  ${EndIf}
!macroend
