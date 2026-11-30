// SPDX-License-Identifier: BSD-3-Clause
//!
//! vJoy client: publishes a full-fidelity virtual joystick.
//!
//! Binding WinUSB to the X52 Pro removes it from DirectInput, so games stop
//! seeing a controller. This module re-publishes one with enough capacity for the
//! device: 39 buttons, 7 axes and the hat. ViGEmBus was rejected because it
//! emulates an Xbox 360 pad and would discard 24 of those buttons.
//!
//! Protocol taken from the upstream headers (`inc/public.h`, `SDK/src`), not
//! guessed:
//!
//! ```text
//! GUID_DEVINTERFACE_VJOY = {781EF630-72B2-11D2-B852-00C04FAD5101}
//! LOAD_POSITIONS = CTL_CODE(0x22, 0x910, METHOD_BUFFERED, FILE_WRITE_ACCESS)
//!                = 0x0022A440
//! GET_POSITIONS  = CTL_CODE(0x22, 0x920, METHOD_BUFFERED, FILE_READ_ACCESS)
//!                = 0x00226480
//! ```
//!
//! `JOYSTICK_POSITION_V2` is **not** packed: on x64 `bDevice` is followed by
//! three padding bytes before the first `LONG`. Getting that wrong shifts every
//! axis by one byte.

#![allow(non_snake_case, clippy::upper_case_acronyms)]

use std::ffi::c_void;

type BOOL = i32;
type DWORD = u32;
type HANDLE = *mut c_void;
type LPCWSTR = *const u16;

const GENERIC_READ: DWORD = 0x8000_0000;
const GENERIC_WRITE: DWORD = 0x4000_0000;
const FILE_SHARE_READ: DWORD = 0x01;
const FILE_SHARE_WRITE: DWORD = 0x02;
const OPEN_EXISTING: DWORD = 3;
const INVALID_HANDLE_VALUE: HANDLE = -1isize as HANDLE;

const LOAD_POSITIONS: DWORD = 0x0022_A440;
const GET_POSITIONS: DWORD = 0x0022_6480;

/// {781EF630-72B2-11D2-B852-00C04FAD5101}
const GUID_DEVINTERFACE_VJOY: crate::winusb::GUID = crate::winusb::GUID {
    data1: 0x781E_F630,
    data2: 0x72B2,
    data3: 0x11D2,
    data4: [0xB8, 0x52, 0x00, 0xC0, 0x4F, 0xAD, 0x51, 0x01],
};

#[link(name = "kernel32")]
extern "system" {
    fn CreateFileW(
        file_name: LPCWSTR,
        desired_access: DWORD,
        share_mode: DWORD,
        security_attributes: *mut c_void,
        creation_disposition: DWORD,
        flags_and_attributes: DWORD,
        template_file: HANDLE,
    ) -> HANDLE;
    fn CloseHandle(object: HANDLE) -> BOOL;
    fn DeviceIoControl(
        device: HANDLE,
        io_control_code: DWORD,
        in_buffer: *mut c_void,
        in_buffer_size: DWORD,
        out_buffer: *mut c_void,
        out_buffer_size: DWORD,
        bytes_returned: *mut DWORD,
        overlapped: *mut c_void,
    ) -> BOOL;
    fn GetLastError() -> DWORD;
}

/// `JOYSTICK_POSITION_V2`, byte-compatible with the driver's view.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct JoystickPosition {
    /// 1-based device index.
    pub b_device: u8,
    pub _pad: [u8; 3],
    pub w_throttle: i32,
    pub w_rudder: i32,
    pub w_aileron: i32,
    pub w_axis_x: i32,
    pub w_axis_y: i32,
    pub w_axis_z: i32,
    pub w_axis_x_rot: i32,
    pub w_axis_y_rot: i32,
    pub w_axis_z_rot: i32,
    pub w_slider: i32,
    pub w_dial: i32,
    pub w_wheel: i32,
    pub w_axis_vx: i32,
    pub w_axis_vy: i32,
    pub w_axis_vz: i32,
    pub w_axis_vbrx: i32,
    pub w_axis_vbry: i32,
    pub w_axis_vbrz: i32,
    pub l_buttons: i32,
    pub b_hats: u32,
    pub b_hats_ex1: u32,
    pub b_hats_ex2: u32,
    pub b_hats_ex3: u32,
    pub l_buttons_ex1: i32,
    pub l_buttons_ex2: i32,
    pub l_buttons_ex3: i32,
}

impl JoystickPosition {
    pub fn set_button(&mut self, index: usize) {
        match index {
            0..=31 => self.l_buttons |= 1 << index,
            32..=63 => self.l_buttons_ex1 |= 1 << (index - 32),
            64..=95 => self.l_buttons_ex2 |= 1 << (index - 64),
            96..=127 => self.l_buttons_ex3 |= 1 << (index - 96),
            _ => {}
        }
    }

    pub fn clear_button(&mut self, index: usize) {
        match index {
            0..=31 => self.l_buttons &= !(1 << index),
            32..=63 => self.l_buttons_ex1 &= !(1 << (index - 32)),
            64..=95 => self.l_buttons_ex2 &= !(1 << (index - 64)),
            96..=127 => self.l_buttons_ex3 &= !(1 << (index - 96)),
            _ => {}
        }
    }
}

/// The vJoy device this process drives.
pub struct VJoy {
    handle: HANDLE,
    pub device_id: u8,
    pub path: String,
}

// SAFETY: the handle is owned exclusively and only used through &self calls that
// are serialised by the caller.
unsafe impl Send for VJoy {}
unsafe impl Sync for VJoy {}

impl VJoy {
    /// Opens device `device_id` (1-based). The driver must be installed and the
    /// device enabled in vJoyConf.
    pub fn open(device_id: u8) -> Result<Self, String> {
        let paths = crate::winusb::enumerate_interfaces(&GUID_DEVINTERFACE_VJOY);
        if paths.is_empty() {
            return Err("vJoy is not installed (no device interface found)".to_string());
        }
        let mut last = String::new();
        for path in paths {
            let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
            unsafe {
                let handle = CreateFileW(
                    wide.as_ptr(),
                    GENERIC_READ | GENERIC_WRITE,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    std::ptr::null_mut(),
                    OPEN_EXISTING,
                    0,
                    std::ptr::null_mut(),
                );
                if handle == INVALID_HANDLE_VALUE || handle.is_null() {
                    last = format!("cannot open {path} ({})", GetLastError());
                    continue;
                }
                return Ok(Self {
                    handle,
                    device_id,
                    path,
                });
            }
        }
        Err(last)
    }

    pub fn update(&self, position: &JoystickPosition) -> Result<(), String> {
        let mut bytes: DWORD = 0;
        let size = std::mem::size_of::<JoystickPosition>() as DWORD;
        let ok = unsafe {
            DeviceIoControl(
                self.handle,
                LOAD_POSITIONS,
                position as *const JoystickPosition as *mut c_void,
                size,
                std::ptr::null_mut(),
                0,
                &mut bytes,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(format!("LOAD_POSITIONS failed ({})", unsafe {
                GetLastError()
            }));
        }
        Ok(())
    }

    /// Reads the driver's view of the device back. Used by `x52probe pad` to
    /// prove the write path works without needing a game.
    pub fn read(&self) -> Result<JoystickPosition, String> {
        let mut position = JoystickPosition::default();
        let mut bytes: DWORD = 0;
        let size = std::mem::size_of::<JoystickPosition>() as DWORD;
        let ok = unsafe {
            DeviceIoControl(
                self.handle,
                GET_POSITIONS,
                std::ptr::null_mut(),
                0,
                &mut position as *mut JoystickPosition as *mut c_void,
                size,
                &mut bytes,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(format!("GET_POSITIONS failed ({})", unsafe {
                GetLastError()
            }));
        }
        Ok(position)
    }
}

impl Drop for VJoy {
    fn drop(&mut self) {
        unsafe {
            if !self.handle.is_null() && self.handle != INVALID_HANDLE_VALUE {
                CloseHandle(self.handle);
                self.handle = std::ptr::null_mut();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn struct_matches_the_driver_layout() {
        // bDevice + 3 padding bytes, then 18 LONGs, lButtons, four DWORD hats and
        // the three extended button masks. Every member is 4-byte aligned, so the
        // struct needs no tail padding and measures exactly 108 bytes.
        assert_eq!(std::mem::size_of::<JoystickPosition>(), 108);
        assert_eq!(std::mem::offset_of!(JoystickPosition, w_throttle), 4);
        assert_eq!(std::mem::offset_of!(JoystickPosition, l_buttons), 76);
        assert_eq!(std::mem::offset_of!(JoystickPosition, b_hats), 80);
        assert_eq!(std::mem::offset_of!(JoystickPosition, l_buttons_ex1), 96);
    }

    #[test]
    fn buttons_map_across_the_four_masks() {
        let mut p = JoystickPosition::default();
        p.set_button(0);
        p.set_button(31);
        p.set_button(32);
        p.set_button(38);
        assert_eq!(p.l_buttons, 1u32.wrapping_shl(0) as i32 | (1i32 << 31));
        assert_eq!(p.l_buttons_ex1, 1 | (1 << 6));
        p.clear_button(32);
        assert_eq!(p.l_buttons_ex1, 1 << 6);
    }
}
