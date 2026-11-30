// SPDX-License-Identifier: BSD-3-Clause
//!
//! Input injection for the user session.
//!
//! The service cannot do this itself: it runs in Session 0, where `SendInput`
//! has no interactive desktop. The panel is the session agent, so the engine's
//! events arrive here as data and are replayed with `SendInput`.

use x52_core::ipc::ActionEvent;

#[cfg(windows)]
mod win {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYBD_EVENT_FLAGS,
        KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
        MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP,
        MOUSEEVENTF_WHEEL, MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, MOUSEINPUT,
    };

    fn send(input: INPUT) {
        // SAFETY: `input` is fully initialised and its size matches the ABI
        // SendInput expects; the call copies it before returning.
        unsafe {
            SendInput(1, &input, std::mem::size_of::<INPUT>() as i32);
        }
    }

    pub fn key(vk: u16, pressed: bool) {
        let mut flags: KEYBD_EVENT_FLAGS = 0;
        if !pressed {
            flags |= KEYEVENTF_KEYUP;
        }
        if x52_core::keymap::is_extended(vk) {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        send(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        });
    }

    fn mouse_input(flags: u32, data: u32) {
        send(INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx: 0,
                    dy: 0,
                    mouseData: data,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        });
    }

    pub fn mouse(button: u8, pressed: bool) {
        const XBUTTON1: u32 = 0x0001;
        const XBUTTON2: u32 = 0x0002;
        match button {
            0 => mouse_input(
                if pressed {
                    MOUSEEVENTF_LEFTDOWN
                } else {
                    MOUSEEVENTF_LEFTUP
                },
                0,
            ),
            1 => mouse_input(
                if pressed {
                    MOUSEEVENTF_RIGHTDOWN
                } else {
                    MOUSEEVENTF_RIGHTUP
                },
                0,
            ),
            2 => mouse_input(
                if pressed {
                    MOUSEEVENTF_MIDDLEDOWN
                } else {
                    MOUSEEVENTF_MIDDLEUP
                },
                0,
            ),
            3 => mouse_input(
                if pressed {
                    MOUSEEVENTF_XDOWN
                } else {
                    MOUSEEVENTF_XUP
                },
                XBUTTON1,
            ),
            4 => mouse_input(
                if pressed {
                    MOUSEEVENTF_XDOWN
                } else {
                    MOUSEEVENTF_XUP
                },
                XBUTTON2,
            ),
            _ => {}
        }
    }

    pub fn wheel(delta: i32) {
        // One notch is 120 units; a wheel action in a profile is one notch.
        let amount = (delta as i64 * 120) as i64;
        mouse_input(MOUSEEVENTF_WHEEL, amount as u32);
    }
}

#[cfg(not(windows))]
mod win {
    pub fn key(_vk: u16, _pressed: bool) {}
    pub fn mouse(_button: u8, _pressed: bool) {}
    pub fn wheel(_delta: i32) {}
}

/// Replays one engine event in the interactive session.
pub fn execute(event: &ActionEvent) {
    match event {
        ActionEvent::Key { vk, pressed } => win::key(*vk, *pressed),
        ActionEvent::Mouse { button, pressed } => win::mouse(*button, *pressed),
        ActionEvent::Wheel { delta } => win::wheel(*delta),
        ActionEvent::Exec { command } => exec(command),
        // Pad events only happen in hardware mode with a virtual pad, which this
        // build does not create; ignore them rather than pretend.
        ActionEvent::Axis { .. }
        | ActionEvent::PadButton { .. }
        | ActionEvent::Hat { .. }
        | ActionEvent::Thumb { .. } => {}
    }
}

fn exec(command: &str) {
    log::info!("exec: {command}");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = std::process::Command::new("cmd")
            .args(["/C", command])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
    }
    #[cfg(not(windows))]
    {
        let _ = std::process::Command::new("sh")
            .args(["-c", command])
            .spawn();
    }
}

/// Human readable summary used by the debug view.
pub fn describe(event: &ActionEvent) -> String {
    match event {
        ActionEvent::Key { vk, pressed } => {
            format!("key {} {}", vk, if *pressed { "down" } else { "up" })
        }
        ActionEvent::Mouse { button, pressed } => {
            format!("mouse {} {}", button, if *pressed { "down" } else { "up" })
        }
        ActionEvent::Wheel { delta } => format!("wheel {delta}"),
        ActionEvent::Exec { command } => format!("exec {command}"),
        other => serde_json::to_string(other).unwrap_or_default(),
    }
}
