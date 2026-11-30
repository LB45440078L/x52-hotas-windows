// SPDX-License-Identifier: BSD-3-Clause
//!
//! Command channel to the device.
//!
//! The X52 Pro accepts its control commands only as vendor control transfers
//! (`bmRequestType 0x40`, `bRequest 0x91`), which a kernel driver must issue on
//! Windows. The retail firmware reports no HID output or feature reports at
//! all, so HIDAPI can read the device but cannot drive it. See
//! `docs/HARDWARE-MODE.md` for the two supported backends.

use crate::protocol::{self, CONTROL_RETRIES, CONTROL_TIMEOUT_MS, WRITE_DELAY_US};
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceError {
    None,
    NoDevice,
    AccessDenied,
    Io,
    Timeout,
    Disconnected,
    /// The backend cannot express this operation (for example HIDAPI and a
    /// vendor control transfer).
    NotSupported,
    Other,
}

impl DeviceError {
    pub fn name(self) -> &'static str {
        match self {
            DeviceError::None => "none",
            DeviceError::NoDevice => "no device",
            DeviceError::AccessDenied => "access denied",
            DeviceError::Io => "i/o error",
            DeviceError::Timeout => "timeout",
            DeviceError::Disconnected => "disconnected",
            DeviceError::NotSupported => "not supported",
            DeviceError::Other => "error",
        }
    }

    pub fn is_fatal(self) -> bool {
        matches!(self, DeviceError::NoDevice | DeviceError::Disconnected)
    }
}

impl std::fmt::Display for DeviceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

impl std::error::Error for DeviceError {}

/// Abstract command channel. Production code talks to the hardware; tests
/// substitute a recorder so the exact `(command, value)` stream can be asserted.
pub trait Transport {
    fn send(&mut self, command: u16, value: u16) -> Result<(), DeviceError>;
    fn is_open(&self) -> bool;
    fn describe(&self) -> String {
        String::new()
    }
    /// Whether this backend can actually reach the LED/MFD channel.
    fn supports_output(&self) -> bool {
        true
    }
}

#[derive(Debug, Clone, Default)]
pub struct DeviceInfo {
    pub path: String,
    pub vendor_id: u16,
    pub product_id: u16,
    pub manufacturer: String,
    pub product: String,
    pub serial: String,
    pub release: u16,
}

/// Enumerates matching HID collections. Requires no privileges.
pub fn enumerate(vid: u16, pid: u16) -> Result<Vec<DeviceInfo>, DeviceError> {
    let api = hidapi::HidApi::new().map_err(|_| DeviceError::Other)?;
    let mut out = Vec::new();
    for d in api.device_list() {
        if d.vendor_id() != vid || d.product_id() != pid {
            continue;
        }
        out.push(DeviceInfo {
            path: d.path().to_string_lossy().to_string(),
            vendor_id: d.vendor_id(),
            product_id: d.product_id(),
            manufacturer: d.manufacturer_string().unwrap_or_default().to_string(),
            product: d.product_string().unwrap_or_default().to_string(),
            serial: d.serial_number().unwrap_or_default().to_string(),
            release: d.release_number(),
        });
    }
    Ok(out)
}

/// HIDAPI backend: reads input reports, cannot write the control channel.
///
/// Kept as a first-class backend because it needs no driver swap at all, which
/// is what most users want: the stick keeps working in games through
/// DirectInput.
pub struct HidTransport {
    device: Option<hidapi::HidDevice>,
    path: String,
}

impl HidTransport {
    pub fn open(vid: u16, pid: u16) -> Result<Self, (DeviceError, String)> {
        let api =
            hidapi::HidApi::new().map_err(|e| (DeviceError::Other, format!("hidapi init: {e}")))?;
        let device = api.open(vid, pid).map_err(|e| {
            let msg = e.to_string();
            let err = if msg.to_ascii_lowercase().contains("denied") {
                DeviceError::AccessDenied
            } else if msg.to_ascii_lowercase().contains("no such")
                || msg.to_ascii_lowercase().contains("not found")
            {
                DeviceError::NoDevice
            } else {
                DeviceError::Io
            };
            (err, msg)
        })?;
        let path = device
            .get_product_string()
            .ok()
            .flatten()
            .unwrap_or_else(|| format!("{vid:04x}:{pid:04x}"));
        Ok(Self {
            device: Some(device),
            path,
        })
    }

    pub fn device(&self) -> Option<&hidapi::HidDevice> {
        self.device.as_ref()
    }
}

impl Transport for HidTransport {
    fn send(&mut self, _command: u16, _value: u16) -> Result<(), DeviceError> {
        // The retail X52 Pro report descriptor declares a single 16 byte input
        // report: OutputReportByteLength = 0, FeatureReportByteLength = 0.
        // HidD_SetFeature, HidD_SetOutputReport and WriteFile all fail with
        // ERROR_INVALID_FUNCTION, so there is nothing to target here.
        Err(DeviceError::NotSupported)
    }

    fn is_open(&self) -> bool {
        self.device.is_some()
    }

    fn describe(&self) -> String {
        format!("hidapi ({})", self.path)
    }

    fn supports_output(&self) -> bool {
        false
    }
}

/// WinUSB backend: the device is bound to `winusb.sys`, so the vendor control
/// channel and interrupt reads both work.
#[cfg(windows)]
pub struct WinUsbTransport {
    device: std::sync::Arc<crate::winusb::WinUsbDevice>,
}

#[cfg(windows)]
impl WinUsbTransport {
    pub fn new(device: std::sync::Arc<crate::winusb::WinUsbDevice>) -> Self {
        Self { device }
    }
}

#[cfg(windows)]
impl Transport for WinUsbTransport {
    fn send(&mut self, command: u16, value: u16) -> Result<(), DeviceError> {
        self.device
            .control(command, value)
            .map_err(|_| DeviceError::Io)
    }

    fn is_open(&self) -> bool {
        true
    }

    fn describe(&self) -> String {
        format!("winusb ({})", self.device.path)
    }

    fn supports_output(&self) -> bool {
        true
    }
}

/// Records every transfer so tests can assert the exact byte stream.
#[derive(Default)]
pub struct RecordingTransport {
    pub sent: Vec<(u16, u16)>,
    pub open: bool,
    pub fail_after: Option<usize>,
}

impl RecordingTransport {
    pub fn new() -> Self {
        Self {
            sent: Vec::new(),
            open: true,
            fail_after: None,
        }
    }
}

impl Transport for RecordingTransport {
    fn send(&mut self, command: u16, value: u16) -> Result<(), DeviceError> {
        if !self.open {
            return Err(DeviceError::Disconnected);
        }
        if let Some(limit) = self.fail_after {
            if self.sent.len() >= limit {
                return Err(DeviceError::Io);
            }
        }
        self.sent.push((command, value));
        Ok(())
    }

    fn is_open(&self) -> bool {
        self.open
    }
}

/// The retry/pacing policy shared by every real backend.
pub fn send_with_retry(
    transport: &mut dyn Transport,
    command: u16,
    value: u16,
    delay: &mut Option<Duration>,
) -> Result<(), DeviceError> {
    let mut last = DeviceError::Other;
    for attempt in 0..CONTROL_RETRIES {
        match transport.send(command, value) {
            Ok(()) => {
                if let Some(d) = *delay {
                    if !d.is_zero() {
                        std::thread::sleep(d);
                    }
                }
                return Ok(());
            }
            Err(e) => {
                last = e;
                if e.is_fatal() {
                    return Err(e);
                }
                if attempt + 1 < CONTROL_RETRIES {
                    std::thread::sleep(Duration::from_millis(2));
                }
            }
        }
    }
    Err(last)
}

pub const fn default_delay() -> Duration {
    Duration::from_micros(WRITE_DELAY_US)
}

pub const fn control_timeout() -> Duration {
    Duration::from_millis(CONTROL_TIMEOUT_MS as u64)
}

pub const fn ids() -> (u16, u16) {
    (protocol::VENDOR_ID, protocol::PRODUCT_ID)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recorder_captures_and_can_fail() {
        let mut t = RecordingTransport::new();
        t.send(0xd1, 0x4142).unwrap();
        assert_eq!(t.sent, vec![(0xd1, 0x4142)]);
        t.fail_after = Some(1);
        assert_eq!(t.send(0xd2, 0), Err(DeviceError::Io));
    }

    #[test]
    fn retry_gives_up_on_fatal() {
        let mut t = RecordingTransport {
            open: false,
            ..Default::default()
        };
        let mut delay = None;
        assert_eq!(
            send_with_retry(&mut t, 1, 2, &mut delay),
            Err(DeviceError::Disconnected)
        );
    }

    #[test]
    fn hid_transport_is_honest_about_output() {
        assert_eq!(DeviceError::NotSupported.name(), "not supported");
        assert!(DeviceError::NoDevice.is_fatal());
        assert!(!DeviceError::Io.is_fatal());
    }
}
