// SPDX-License-Identifier: BSD-3-Clause
//!
//! Device acquisition and the input reader thread.
//!
//! Two backends, chosen at connect time:
//!
//! - **WinUSB** when the device is bound to `winusb.sys`. Gives blocking
//!   interrupt reads *and* the vendor control channel, so the MFD, LEDs and
//!   clock work.
//! - **HIDAPI** otherwise. Input only; the device stays visible to DirectInput,
//!   which is why it is the default.
//!
//! Either way the reader owns the handle and any read error means "unplugged":
//! the daemon keeps serving state and the loop retries every couple of seconds.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use hidapi::HidApi;
use x52_core::input::{parse_report, InputState};
use x52_core::protocol::{PRODUCT_ID, VENDOR_ID};
use x52_core::transport::DeviceInfo;
use x52_core::winusb::WinUsbDevice;

pub enum DeviceMsg {
    /// `Some(handle)` means the device is bound to WinUSB and the vendor
    /// channel is therefore usable.
    Connected(DeviceInfo, Option<Arc<WinUsbDevice>>),
    Disconnected(String),
    Report(InputState),
}

fn hid_info(dev: &hidapi::HidDevice) -> DeviceInfo {
    DeviceInfo {
        path: dev.get_indexed_string(0).ok().flatten().unwrap_or_default(),
        vendor_id: VENDOR_ID,
        product_id: PRODUCT_ID,
        manufacturer: dev
            .get_manufacturer_string()
            .ok()
            .flatten()
            .unwrap_or_else(|| "Logitech".to_string()),
        product: dev
            .get_product_string()
            .ok()
            .flatten()
            .unwrap_or_else(|| "X52 Professional H.O.T.A.S.".to_string()),
        serial: dev
            .get_serial_number_string()
            .ok()
            .flatten()
            .unwrap_or_default(),
        release: 0,
    }
}

/// Spawns the reader. It reconnects on its own until `stop` is set.
pub fn spawn_reader(stop: Arc<AtomicBool>, tx: Sender<DeviceMsg>) -> JoinHandle<()> {
    thread::Builder::new()
        .name("x52-input".into())
        .spawn(move || run_reader(stop, tx))
        .expect("spawn input thread")
}

fn run_reader(stop: Arc<AtomicBool>, tx: Sender<DeviceMsg>) {
    loop {
        if stop.load(Ordering::SeqCst) {
            return;
        }
        if try_winusb(&stop, &tx) {
            continue;
        }
        if try_hidapi(&stop, &tx) {
            continue;
        }
        // Neither backend found the device: back off, but stay responsive to a
        // shutdown request.
        for _ in 0..20 {
            if stop.load(Ordering::SeqCst) {
                return;
            }
            thread::sleep(Duration::from_millis(100));
        }
    }
}

/// Returns true when it handled the device (connected, and later failed).
fn try_winusb(stop: &Arc<AtomicBool>, tx: &Sender<DeviceMsg>) -> bool {
    let Ok(device) = WinUsbDevice::open(VENDOR_ID, PRODUCT_ID) else {
        return false;
    };
    let device = Arc::new(device);
    let info = DeviceInfo {
        path: device.path.clone(),
        vendor_id: VENDOR_ID,
        product_id: PRODUCT_ID,
        manufacturer: "Logitech".to_string(),
        product: "X52 Professional H.O.T.A.S.".to_string(),
        serial: String::new(),
        release: 0,
    };
    if tx
        .send(DeviceMsg::Connected(info, Some(device.clone())))
        .is_err()
    {
        return true;
    }

    let mut buffer = vec![0u8; device.packet_size().max(64)];
    loop {
        match device.read(&mut buffer) {
            Ok(0) => continue,
            Ok(n) => {
                if let Some(state) = parse_report(&buffer[..n]) {
                    if tx.send(DeviceMsg::Report(state)).is_err() {
                        return true;
                    }
                }
            }
            Err(e) => {
                let _ = tx.send(DeviceMsg::Disconnected(e));
                return true;
            }
        }
        if stop.load(Ordering::SeqCst) {
            return true;
        }
    }
}

/// Returns true when it handled the device.
fn try_hidapi(stop: &Arc<AtomicBool>, tx: &Sender<DeviceMsg>) -> bool {
    let Ok(api) = HidApi::new() else {
        return false;
    };
    let Ok(device) = api.open(VENDOR_ID, PRODUCT_ID) else {
        return false;
    };

    if tx
        .send(DeviceMsg::Connected(hid_info(&device), None))
        .is_err()
    {
        return true;
    }

    let mut buffer = [0u8; 64];
    loop {
        if stop.load(Ordering::SeqCst) {
            return true;
        }
        match device.read_timeout(&mut buffer, 25) {
            Ok(0) => continue,
            Ok(n) => {
                if let Some(state) = parse_report(&buffer[..n]) {
                    if tx.send(DeviceMsg::Report(state)).is_err() {
                        return true;
                    }
                }
            }
            Err(e) => {
                let _ = tx.send(DeviceMsg::Disconnected(e.to_string()));
                return true;
            }
        }
    }
}
