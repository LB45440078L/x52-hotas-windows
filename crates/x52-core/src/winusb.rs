// SPDX-License-Identifier: BSD-3-Clause
//!
//! Raw USB access to the X52 Pro through WinUSB.
//!
//! The retail firmware declares only a 16 byte input report, so HIDAPI can read
//! the stick but cannot reach the vendor control channel that drives the MFD,
//! the LEDs and the clock. WinUSB can issue those control transfers from user
//! mode, but only while it is bound to the device instead of `hidusb`.
//!
//! Nothing here is used unless the device is actually bound to WinUSB; every
//! entry point fails with a clear "not bound" error otherwise, which is what the
//! probe and the service report.

#![allow(non_snake_case, non_camel_case_types, clippy::upper_case_acronyms)]

use std::ffi::c_void;

type BOOL = i32;
type DWORD = u32;
type HANDLE = *mut c_void;
type LPCWSTR = *const u16;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct GUID {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

/// {A5DCBF10-6530-11D2-901F-00C04FB951ED}
const GUID_DEVINTERFACE_USB_DEVICE: GUID = GUID {
    data1: 0xA5DCBF10,
    data2: 0x6530,
    data3: 0x11D2,
    data4: [0x90, 0x1F, 0x00, 0xC0, 0x4F, 0xB9, 0x51, 0xED],
};

const DIGCF_PRESENT: DWORD = 0x02;
const DIGCF_DEVICEINTERFACE: DWORD = 0x10;

const GENERIC_READ: DWORD = 0x8000_0000;
const GENERIC_WRITE: DWORD = 0x4000_0000;
const FILE_SHARE_READ: DWORD = 0x01;
const FILE_SHARE_WRITE: DWORD = 0x02;
const OPEN_EXISTING: DWORD = 3;
/// WinUSB requires the device handle to be opened for overlapped I/O.
const FILE_FLAG_OVERLAPPED: DWORD = 0x4000_0000;
const INVALID_HANDLE_VALUE: HANDLE = -1isize as HANDLE;

#[repr(C)]
struct SP_DEVICE_INTERFACE_DATA {
    cb_size: DWORD,
    interface_class_guid: GUID,
    flags: DWORD,
    reserved: usize,
}

#[repr(C, packed)]
struct WINUSB_SETUP_PACKET {
    request_type: u8,
    request: u8,
    value: u16,
    index: u16,
    length: u16,
}

#[repr(C)]
struct USB_INTERFACE_DESCRIPTOR {
    b_length: u8,
    b_descriptor_type: u8,
    b_interface_number: u8,
    b_alternate_setting: u8,
    b_num_endpoints: u8,
    b_interface_class: u8,
    b_interface_sub_class: u8,
    b_interface_protocol: u8,
    i_interface: u8,
}

#[repr(C)]
struct WINUSB_PIPE_INFORMATION {
    pipe_type: u32,
    pipe_id: u8,
    maximum_packet_size: u16,
    interval: u8,
}

#[link(name = "setupapi")]
extern "system" {
    fn SetupDiGetClassDevsW(
        class_guid: *const GUID,
        enumerator: LPCWSTR,
        parent: HANDLE,
        flags: DWORD,
    ) -> HANDLE;
    fn SetupDiEnumDeviceInterfaces(
        dev_info: HANDLE,
        dev_info_data: *mut c_void,
        interface_class_guid: *const GUID,
        member_index: DWORD,
        device_interface_data: *mut SP_DEVICE_INTERFACE_DATA,
    ) -> BOOL;
    fn SetupDiGetDeviceInterfaceDetailW(
        dev_info: HANDLE,
        device_interface_data: *mut SP_DEVICE_INTERFACE_DATA,
        device_interface_detail_data: *mut c_void,
        detail_size: DWORD,
        required_size: *mut DWORD,
        device_info_data: *mut c_void,
    ) -> BOOL;
    fn SetupDiDestroyDeviceInfoList(dev_info: HANDLE) -> BOOL;
}

#[link(name = "winusb")]
extern "system" {
    fn WinUsb_Initialize(device_handle: HANDLE, interface_handle: *mut HANDLE) -> BOOL;
    fn WinUsb_Free(interface_handle: HANDLE) -> BOOL;
    fn WinUsb_QueryInterfaceSettings(
        interface_handle: HANDLE,
        alternate_interface_number: u8,
        usb_alt_interface_descriptor: *mut USB_INTERFACE_DESCRIPTOR,
    ) -> BOOL;
    fn WinUsb_QueryPipe(
        interface_handle: HANDLE,
        alternate_interface_number: u8,
        pipe_index: u8,
        pipe_information: *mut WINUSB_PIPE_INFORMATION,
    ) -> BOOL;
    fn WinUsb_ControlTransfer(
        interface_handle: HANDLE,
        setup_packet: WINUSB_SETUP_PACKET,
        buffer: *mut u8,
        length: DWORD,
        length_transferred: *mut DWORD,
        overlapped: *mut c_void,
    ) -> BOOL;
    fn WinUsb_ReadPipe(
        interface_handle: HANDLE,
        pipe_id: u8,
        buffer: *mut u8,
        length: DWORD,
        length_transferred: *mut DWORD,
        overlapped: *mut c_void,
    ) -> BOOL;
    fn WinUsb_SetPipePolicy(
        interface_handle: HANDLE,
        pipe_id: u8,
        policy_type: DWORD,
        value_length: DWORD,
        value: *const c_void,
    ) -> BOOL;
}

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
    fn GetLastError() -> DWORD;
    fn CreateEventW(
        attributes: *mut c_void,
        manual_reset: BOOL,
        initial_state: BOOL,
        name: LPCWSTR,
    ) -> HANDLE;
    fn GetOverlappedResult(
        file: HANDLE,
        overlapped: *mut Overlapped,
        transferred: *mut DWORD,
        wait: BOOL,
    ) -> BOOL;
}

/// `OVERLAPPED`, needed because the WinUSB handle is opened for overlapped I/O.
#[repr(C)]
pub struct Overlapped {
    internal: usize,
    internal_high: usize,
    offset: DWORD,
    offset_high: DWORD,
    h_event: HANDLE,
}

const ERROR_IO_PENDING: DWORD = 997;
const ERROR_OPERATION_ABORTED: DWORD = 995;
const ERROR_TIMEOUT: DWORD = 1460;
/// What PIPE_TRANSFER_TIMEOUT actually returns. The X52 sends nothing while the
/// stick is still, so this is the normal idle case, not a failure.
const ERROR_SEMAPHORE_TIMEOUT: DWORD = 121;
/// How long a blocked read waits before giving up, so the reader thread can see
/// a shutdown request or a pulled cable instead of hanging forever.
const PIPE_TRANSFER_TIMEOUT: DWORD = 0x03;
const READ_TIMEOUT_MS: DWORD = 250;

const RAW_IO_AVAILABLE: DWORD = 0x01;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Enumerates the device interface paths for a given interface class GUID.
pub fn enumerate_interfaces(class: &GUID) -> Vec<String> {
    let mut out = Vec::new();
    unsafe {
        let set = SetupDiGetClassDevsW(
            class,
            std::ptr::null(),
            std::ptr::null_mut(),
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        );
        if set.is_null() || set == INVALID_HANDLE_VALUE {
            return out;
        }

        let mut index: DWORD = 0;
        loop {
            let mut data = SP_DEVICE_INTERFACE_DATA {
                cb_size: std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as DWORD,
                interface_class_guid: GUID {
                    data1: 0,
                    data2: 0,
                    data3: 0,
                    data4: [0; 8],
                },
                flags: 0,
                reserved: 0,
            };
            if SetupDiEnumDeviceInterfaces(set, std::ptr::null_mut(), class, index, &mut data) == 0
            {
                break;
            }
            index += 1;

            let mut required: DWORD = 0;
            SetupDiGetDeviceInterfaceDetailW(
                set,
                &mut data,
                std::ptr::null_mut(),
                0,
                &mut required,
                std::ptr::null_mut(),
            );
            if required == 0 {
                continue;
            }

            let mut buffer = vec![0u8; required as usize];
            // cbSize of SP_DEVICE_INTERFACE_DETAIL_DATA_W is 8 on x64 (DWORD +
            // padded WCHAR[1]); the Windows samples hard-code the size.
            let cb: DWORD = if cfg!(target_pointer_width = "64") {
                8
            } else {
                6
            };
            std::ptr::copy_nonoverlapping(
                &cb as *const DWORD as *const u8,
                buffer.as_mut_ptr(),
                std::mem::size_of::<DWORD>(),
            );
            if SetupDiGetDeviceInterfaceDetailW(
                set,
                &mut data,
                buffer.as_mut_ptr() as *mut c_void,
                required,
                &mut required,
                std::ptr::null_mut(),
            ) == 0
            {
                continue;
            }

            let path_ptr = buffer.as_ptr().add(4) as *const u16;
            let mut len = 0usize;
            while *path_ptr.add(len) != 0 {
                len += 1;
            }
            out.push(String::from_utf16_lossy(std::slice::from_raw_parts(
                path_ptr, len,
            )));
        }
        SetupDiDestroyDeviceInfoList(set);
    }
    out
}

/// One USB device node whose instance id contains the given VID/PID.
pub struct UsbDevice {
    pub path: String,
    pub instance_id: String,
}

/// Enumerates USB device interfaces and keeps those matching `VID_xxxx&PID_yyyy`.
pub fn enumerate_usb_devices(vid: u16, pid: u16) -> Vec<UsbDevice> {
    let mut out = Vec::new();
    let needle = format!("VID_{vid:04X}&PID_{pid:04X}");
    unsafe {
        let set = SetupDiGetClassDevsW(
            &GUID_DEVINTERFACE_USB_DEVICE,
            std::ptr::null(),
            std::ptr::null_mut(),
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        );
        if set.is_null() || set == INVALID_HANDLE_VALUE {
            return out;
        }

        let mut index: DWORD = 0;
        loop {
            let mut data = SP_DEVICE_INTERFACE_DATA {
                cb_size: std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as DWORD,
                interface_class_guid: GUID {
                    data1: 0,
                    data2: 0,
                    data3: 0,
                    data4: [0; 8],
                },
                flags: 0,
                reserved: 0,
            };
            let ok = SetupDiEnumDeviceInterfaces(
                set,
                std::ptr::null_mut(),
                &GUID_DEVINTERFACE_USB_DEVICE,
                index,
                &mut data,
            );
            if ok == 0 {
                break;
            }
            index += 1;

            let mut required: DWORD = 0;
            SetupDiGetDeviceInterfaceDetailW(
                set,
                &mut data,
                std::ptr::null_mut(),
                0,
                &mut required,
                std::ptr::null_mut(),
            );
            if required == 0 {
                continue;
            }

            let mut buffer = vec![0u8; required as usize];
            // cbSize of SP_DEVICE_INTERFACE_DETAIL_DATA_W is 8 on x64 (DWORD +
            // padded WCHAR[1]); the Windows samples hard-code the size.
            let cb: DWORD = if cfg!(target_pointer_width = "64") {
                8
            } else {
                6
            };
            std::ptr::copy_nonoverlapping(
                &cb as *const DWORD as *const u8,
                buffer.as_mut_ptr(),
                std::mem::size_of::<DWORD>(),
            );
            if SetupDiGetDeviceInterfaceDetailW(
                set,
                &mut data,
                buffer.as_mut_ptr() as *mut c_void,
                required,
                &mut required,
                std::ptr::null_mut(),
            ) == 0
            {
                continue;
            }

            // DevicePath starts right after the DWORD.
            let path_ptr = buffer.as_ptr().add(4) as *const u16;
            let mut len = 0usize;
            while *path_ptr.add(len) != 0 {
                len += 1;
            }
            let path = String::from_utf16_lossy(std::slice::from_raw_parts(path_ptr, len));

            // Match on the device instance id embedded in the interface path.
            if path.to_uppercase().contains(&needle) {
                out.push(UsbDevice {
                    instance_id: path.clone(),
                    path,
                });
            }
        }
        SetupDiDestroyDeviceInfoList(set);
    }
    out
}

/// Whether the device with this VID/PID is currently bound to WinUSB. Returns
/// `Ok(false)` when it is bound to something else (normally `hidusb`).
pub fn is_winusb_bound(vid: u16, pid: u16) -> Result<bool, String> {
    let devices = enumerate_usb_devices(vid, pid);
    if devices.is_empty() {
        return Err("device not present".to_string());
    }
    for device in devices {
        match WinUsbDevice::open_path(&device.path) {
            Ok(_dev) => return Ok(true),
            Err(_) => continue,
        }
    }
    Ok(false)
}

/// A WinUSB handle with the vendor control channel and the interrupt IN pipe
/// resolved.
pub struct WinUsbDevice {
    file: HANDLE,
    winusb: HANDLE,
    pipe_in: u8,
    packet_size: u16,
    pub path: String,
}

// SAFETY: the handles are owned exclusively by this struct and are only used
// through `&self` methods that the WinUSB API documents as thread safe.
unsafe impl Send for WinUsbDevice {}
unsafe impl Sync for WinUsbDevice {}

impl WinUsbDevice {
    pub fn open(vid: u16, pid: u16) -> Result<Self, String> {
        let devices = enumerate_usb_devices(vid, pid);
        if devices.is_empty() {
            return Err("no USB device node for this VID/PID".to_string());
        }
        let mut last = String::new();
        for device in devices {
            match Self::open_path(&device.path) {
                Ok(d) => return Ok(d),
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    fn open_path(path: &str) -> Result<Self, String> {
        let wide_path = wide(path);
        unsafe {
            let file = CreateFileW(
                wide_path.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                std::ptr::null_mut(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                std::ptr::null_mut(),
            );
            if file == INVALID_HANDLE_VALUE || file.is_null() {
                return Err(format!(
                    "cannot open the device node ({}): it is not bound to WinUSB",
                    GetLastError()
                ));
            }

            let mut winusb: HANDLE = std::ptr::null_mut();
            if WinUsb_Initialize(file, &mut winusb) == 0 {
                CloseHandle(file);
                return Err(format!(
                    "WinUsb_Initialize failed ({}): the device is bound to hidusb",
                    GetLastError()
                ));
            }

            let mut descriptor = USB_INTERFACE_DESCRIPTOR {
                b_length: 0,
                b_descriptor_type: 0,
                b_interface_number: 0,
                b_alternate_setting: 0,
                b_num_endpoints: 0,
                b_interface_class: 0,
                b_interface_sub_class: 0,
                b_interface_protocol: 0,
                i_interface: 0,
            };
            if WinUsb_QueryInterfaceSettings(winusb, 0, &mut descriptor) == 0 {
                WinUsb_Free(winusb);
                CloseHandle(file);
                return Err("WinUsb_QueryInterfaceSettings failed".to_string());
            }

            let mut pipe_in = 0u8;
            let mut packet_size = 16u16;
            for i in 0..descriptor.b_num_endpoints {
                let mut info = WINUSB_PIPE_INFORMATION {
                    pipe_type: 0,
                    pipe_id: 0,
                    maximum_packet_size: 0,
                    interval: 0,
                };
                if WinUsb_QueryPipe(winusb, 0, i, &mut info) == 0 {
                    continue;
                }
                // USBD_PIPE_TYPE: Control = 0, Isochronous = 1, Bulk = 2,
                // Interrupt = 3. Bit 7 of PipeId marks device-to-host.
                if info.pipe_type == 3 && info.pipe_id & 0x80 != 0 {
                    pipe_in = info.pipe_id;
                    packet_size = info.maximum_packet_size.max(16);
                }
            }
            if pipe_in == 0 {
                WinUsb_Free(winusb);
                CloseHandle(file);
                return Err("no interrupt IN pipe on the interface".to_string());
            }

            // Never wait for a full buffer: return each report as it arrives.
            let raw_io: u8 = 1;
            WinUsb_SetPipePolicy(
                winusb,
                pipe_in,
                RAW_IO_AVAILABLE,
                std::mem::size_of::<u8>() as DWORD,
                &raw_io as *const u8 as *const c_void,
            );

            // Bound the blocking read so the reader thread can observe a
            // shutdown request or a pulled cable.
            let timeout: DWORD = READ_TIMEOUT_MS;
            WinUsb_SetPipePolicy(
                winusb,
                pipe_in,
                PIPE_TRANSFER_TIMEOUT,
                std::mem::size_of::<DWORD>() as DWORD,
                &timeout as *const DWORD as *const c_void,
            );

            Ok(Self {
                file,
                winusb,
                pipe_in,
                packet_size,
                path: path.to_string(),
            })
        }
    }

    /// Issues one vendor control request (`0x40`, `0x91`).
    pub fn control(&self, command: u16, value: u16) -> Result<(), String> {
        let packet = WINUSB_SETUP_PACKET {
            request_type: 0x40,
            request: 0x91,
            value,
            index: command,
            length: 0,
        };
        let mut transferred: DWORD = 0;
        let ok = unsafe {
            WinUsb_ControlTransfer(
                self.winusb,
                packet,
                std::ptr::null_mut(),
                0,
                &mut transferred,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(format!("control transfer failed ({})", unsafe {
                GetLastError()
            }));
        }
        Ok(())
    }

    /// Blocking read of one input report. Returns the number of bytes.
    pub fn read(&self, buffer: &mut [u8]) -> Result<usize, String> {
        unsafe {
            // The handle is overlapped, so every read needs its own OVERLAPPED
            // and event. Passing NULL made each call block for seconds and
            // delivered ~0.3 Hz instead of the device's ~47 Hz.
            let event = CreateEventW(std::ptr::null_mut(), 1, 0, std::ptr::null());
            if event.is_null() {
                return Err("CreateEvent failed".to_string());
            }
            let mut overlapped: Overlapped = std::mem::zeroed();
            overlapped.h_event = event;

            let mut read: DWORD = 0;
            let ok = WinUsb_ReadPipe(
                self.winusb,
                self.pipe_in,
                buffer.as_mut_ptr(),
                buffer.len() as DWORD,
                &mut read,
                &mut overlapped as *mut Overlapped as *mut c_void,
            );

            let result = if ok != 0 {
                Ok(read as usize)
            } else {
                let err = GetLastError();
                if err == ERROR_IO_PENDING {
                    if GetOverlappedResult(self.winusb, &mut overlapped, &mut read, 1) != 0 {
                        Ok(read as usize)
                    } else {
                        let e = GetLastError();
                        // An idle pipe or a shutdown is not a failure.
                        if e == ERROR_TIMEOUT
                            || e == ERROR_OPERATION_ABORTED
                            || e == ERROR_SEMAPHORE_TIMEOUT
                        {
                            Ok(0)
                        } else {
                            Err(format!("read pipe failed ({e})"))
                        }
                    }
                } else if err == ERROR_TIMEOUT
                    || err == ERROR_OPERATION_ABORTED
                    || err == ERROR_SEMAPHORE_TIMEOUT
                {
                    Ok(0)
                } else {
                    Err(format!("read pipe failed ({err})"))
                }
            };

            CloseHandle(event);
            result
        }
    }

    pub fn packet_size(&self) -> usize {
        self.packet_size as usize
    }
}

impl Drop for WinUsbDevice {
    fn drop(&mut self) {
        // close() is idempotent enough for our use: the handles are only freed
        // once because Drop is the single owner path.
        unsafe {
            if !self.winusb.is_null() {
                WinUsb_Free(self.winusb);
                self.winusb = std::ptr::null_mut();
            }
            if !self.file.is_null() && self.file != INVALID_HANDLE_VALUE {
                CloseHandle(self.file);
                self.file = std::ptr::null_mut();
            }
        }
    }
}
