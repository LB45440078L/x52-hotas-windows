# SPDX-License-Identifier: BSD-3-Clause
#
# Drives Zadig without touching the mouse.
#
# Zadig is a plain Win32 app, so its menus, combo box and buttons are reachable
# through window messages: the menu item is posted as WM_COMMAND, the device is
# selected with CB_SETCURSEL and the install button is pressed with BM_CLICK.
# That is far more reliable than synthesising clicks against a window whose
# reported bounds do not agree with its screenshot.
#
#   .\zadig-drive.ps1            # inspect: print menu ids, combo items, buttons
#   .\zadig-drive.ps1 -Act       # select the X52 and press the install button
#
param(
    [int]$ProcessId = 23156,
    [switch]$Act,
    [string]$Match = 'X52'
)

$ErrorActionPreference = 'Stop'

Add-Type @'
using System;
using System.Text;
using System.Runtime.InteropServices;

public class W32 {
    public delegate bool EnumProc(IntPtr h, IntPtr l);

    [DllImport("user32.dll")] public static extern IntPtr GetMenu(IntPtr h);
    [DllImport("user32.dll")] public static extern IntPtr GetSubMenu(IntPtr m, int pos);
    [DllImport("user32.dll")] public static extern int GetMenuItemCount(IntPtr m);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    public static extern int GetMenuStringW(IntPtr m, uint item, StringBuilder s, int max, uint flags);
    [DllImport("user32.dll")] public static extern uint GetMenuItemID(IntPtr m, int pos);
    [DllImport("user32.dll")] public static extern uint GetMenuState(IntPtr m, uint id, uint flags);
    [DllImport("user32.dll")] public static extern int GetDlgCtrlID(IntPtr h);
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint msg, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] public static extern IntPtr SendMessage(IntPtr h, uint msg, IntPtr w, IntPtr l);
    [DllImport("user32.dll", CharSet = CharSet.Unicode, EntryPoint = "SendMessageW")]
    public static extern IntPtr SendMessageStr(IntPtr h, uint msg, IntPtr w, StringBuilder l);
    [DllImport("user32.dll")] public static extern bool EnumChildWindows(IntPtr h, EnumProc cb, IntPtr l);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    public static extern int GetWindowTextW(IntPtr h, StringBuilder s, int max);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    public static extern int GetClassNameW(IntPtr h, StringBuilder s, int max);
}
'@

$MF_BYPOSITION = 0x400
$WM_COMMAND = 0x0111
$CB_GETCOUNT = 0x0146
$CB_GETLBTEXT = 0x0148
$CB_SETCURSEL = 0x014E
$BM_CLICK = 0x00F5

$proc = Get-Process -Id $ProcessId
$hwnd = $proc.MainWindowHandle
if ($hwnd -eq [IntPtr]::Zero) { throw "no main window for pid $ProcessId" }

function Menu-Text([IntPtr]$m, [int]$pos) {
    $sb = New-Object System.Text.StringBuilder 256
    [void][W32]::GetMenuStringW($m, [uint32]$pos, $sb, 256, $MF_BYPOSITION)
    return $sb.ToString().Replace('&', '')
}

# --- find the Options submenu and the "List All Devices" item ----------------
$menu = [W32]::GetMenu($hwnd)
if ($menu -eq [IntPtr]::Zero) { throw 'GetMenu returned null (not a menu window)' }

$optionsIndex = -1
for ($i = 0; $i -lt [W32]::GetMenuItemCount($menu); $i++) {
    $t = Menu-Text $menu $i
    Write-Output ("menu[$i] = '$t'")
    if ($t -eq 'Options') { $optionsIndex = $i }
}
if ($optionsIndex -lt 0) { throw 'Options menu not found' }

$sub = [W32]::GetSubMenu($menu, $optionsIndex)
$listId = $null
for ($i = 0; $i -lt [W32]::GetMenuItemCount($sub); $i++) {
    $t = Menu-Text $sub $i
    $id = [W32]::GetMenuItemID($sub, $i)
    Write-Output ("  options[$i] id=$id '$t'")
    if ($t -match 'List All Devices') { $listId = $id }
}
if ($null -eq $listId) { throw 'List All Devices item not found' }

$MF_CHECKED = 0x8
$state = [W32]::GetMenuState($sub, [uint32]$listId, 0)
if (($state -band $MF_CHECKED) -ne 0) {
    Write-Output 'List All Devices already enabled'
} else {
    Write-Output "posting WM_COMMAND id=$listId to enable List All Devices"
    [void][W32]::PostMessage($hwnd, $WM_COMMAND, [IntPtr]$listId, [IntPtr]::Zero)
}
Start-Sleep -Seconds 3

# --- enumerate the combo box and the buttons ---------------------------------
$combos = New-Object System.Collections.ArrayList
$buttons = New-Object System.Collections.ArrayList
$callback = [W32+EnumProc]{
    param($h, $l)
    $cls = New-Object System.Text.StringBuilder 128
    [void][W32]::GetClassNameW($h, $cls, 128)
    $txt = New-Object System.Text.StringBuilder 256
    [void][W32]::GetWindowTextW($h, $txt, 256)
    switch ($cls.ToString()) {
        'ComboBox' { [void]$combos.Add([pscustomobject]@{ Handle = $h; Text = $txt.ToString() }) }
        'Button'   { [void]$buttons.Add([pscustomobject]@{ Handle = $h; Text = $txt.ToString() }) }
    }
    return $true
}
[void][W32]::EnumChildWindows($hwnd, $callback, [IntPtr]::Zero)

foreach ($c in $combos) {
    $count = [int][W32]::SendMessage($c.Handle, $CB_GETCOUNT, [IntPtr]::Zero, [IntPtr]::Zero)
    Write-Output "combo '$($c.Text)' items=$count"
    for ($i = 0; $i -lt $count; $i++) {
        $len = [int][W32]::SendMessage($c.Handle, 0x0149, [IntPtr]$i, [IntPtr]::Zero)  # CB_GETLBTEXTLEN
        $sb = New-Object System.Text.StringBuilder ([Math]::Max($len + 2, 4))
        [void][W32]::SendMessageStr($c.Handle, $CB_GETLBTEXT, [IntPtr]$i, $sb)
        Write-Output "   [$i] $sb"
    }
}
foreach ($b in $buttons) { if ($b.Text) { Write-Output "button '$($b.Text)'" } }

if (-not $Act) {
    Write-Output ''
    Write-Output 'inspection only - re-run with -Act to select the device and install'
    exit 0
}

# --- select the device and press the install button --------------------------
$target = $combos | Where-Object {
    [int][W32]::SendMessage($_.Handle, $CB_GETCOUNT, [IntPtr]::Zero, [IntPtr]::Zero) -gt 0
} | Select-Object -First 1
if (-not $target) {
    Write-Output "no combo lists a device matching '$Match'; devices not enumerated"
    exit 1
}
$count = [int][W32]::SendMessage($target.Handle, $CB_GETCOUNT, [IntPtr]::Zero, [IntPtr]::Zero)
$chosen = -1
for ($i = 0; $i -lt $count; $i++) {
    $len = [int][W32]::SendMessage($target.Handle, 0x0149, [IntPtr]$i, [IntPtr]::Zero)
    $sb = New-Object System.Text.StringBuilder ([Math]::Max($len + 2, 4))
    [void][W32]::SendMessageStr($target.Handle, $CB_GETLBTEXT, [IntPtr]$i, $sb)
    if ($sb.ToString() -match $Match) { $chosen = $i; break }
}
if ($chosen -lt 0) { Write-Output "no combo item matches '$Match'"; exit 1 }

Write-Output "selecting combo item $chosen"
[void][W32]::SendMessage($target.Handle, $CB_SETCURSEL, [IntPtr]$chosen, [IntPtr]::Zero)

# A bare CB_SETCURSEL changes the combo but not the app's idea of the selection,
# so Zadig would still install onto whatever was selected before. That is how the
# Bluetooth radio got re-bound on the first attempt. Send the real CBN_SELCHANGE
# with the combo's control id so the app actually updates.
$ctrlId = [W32]::GetDlgCtrlID($target.Handle)
$CBN_SELCHANGE = 1
$wp = [IntPtr](($CBN_SELCHANGE -shl 16) -bor ($ctrlId -band 0xFFFF))
[void][W32]::SendMessage($hwnd, $WM_COMMAND, $wp, $target.Handle)
Start-Sleep -Seconds 2

# Guard: confirm the combo really sits on the chosen item. The USB ID text fields
# are not readable across processes, so verify the control state instead, and run
# with the other candidate devices disabled so a wrong pick cannot rebind them.
$current = [int][W32]::SendMessage($target.Handle, 0x0147, [IntPtr]::Zero, [IntPtr]::Zero)  # CB_GETCURSEL
Write-Output "combo selection is now $current (wanted $chosen)"
if ($current -ne $chosen) {
    Write-Output 'ABORT: combo did not take the selection - refusing to press Replace Driver'
    exit 1
}

$install = $buttons | Where-Object { $_.Text -match 'Replace Driver|Install Driver|Install WCID' } | Select-Object -First 1
if (-not $install) { Write-Output 'install button not found'; exit 1 }
Write-Output "pressing '$($install.Text)'"
[void][W32]::PostMessage($install.Handle, $BM_CLICK, [IntPtr]::Zero, [IntPtr]::Zero)
Write-Output 'click posted'
