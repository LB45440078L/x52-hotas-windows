// SPDX-License-Identifier: BSD-3-Clause
//!
//! Device acquisition and the input reader thread.
//!
//! The reader owns the HID handle. It polls with a short timeout so the stop
//! flag is honoured promptly, and treats any read error as "unplugged": the
//! daemon keeps serving state and retries every couple of seconds.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use hidapi::HidApi;
use x52_core::input::{parse_report, InputState};
use x52_core::protocol::{PRODUCT_ID, VENDOR_ID};
use x52_core::transport::DeviceInfo;

pub enum DeviceMsg {
    Connected(DeviceInfo),
    Disconnected(String),
    Report(InputState),
}

fn describe(dev: &hidapi::HidDevice) -> DeviceInfo {
    DeviceInfo {
        path: dev
            .get_indexed_string(0)
            .ok()
            .flatten()
            .unwrap_or_default(),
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
        serial: dev.get_serial_number_string().ok().flatten().unwrap_or_default(),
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
    let api = match HidApi::new() {
        Ok(api) => api,
        Err(e) => {
            let _ = tx.send(DeviceMsg::Disconnected(format!("hidapi init failed: {e}")));
            return;
        }
    };

    while !stop.load(Ordering::SeqCst) {
        let device = match api.open(VENDOR_ID, PRODUCT_ID) {
            Ok(d) => d,
            Err(e) => {
                let _ = tx.send(DeviceMsg::Disconnected(format!("{e}")));
                // Match the Linux daemon's 2 s reconnect backoff, but stay
                // responsive to shutdown.
                for _ in 0..20 {
                    if stop.load(Ordering::SeqCst) {
                        return;
                    }
                    thread::sleep(Duration::from_millis(100));
                }
                continue;
            }
        };

        let info = describe(&device);
        if tx.send(DeviceMsg::Connected(info)).is_err() {
            return;
        }

        let mut buf = [0u8; 64];
        loop {
            if stop.load(Ordering::SeqCst) {
                return;
            }
            match device.read_timeout(&mut buf, 25) {
                Ok(0) => continue,
                Ok(n) => {
                    if let Some(state) = parse_report(&buf[..n]) {
                        if tx.send(DeviceMsg::Report(state)).is_err() {
                            return;
                        }
                    }
                }
                Err(e) => {
                    let _ = tx.send(DeviceMsg::Disconnected(e.to_string()));
                    break;
                }
            }
        }
    }
}
