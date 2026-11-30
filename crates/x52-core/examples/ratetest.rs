// SPDX-License-Identifier: BSD-3-Clause
//!
//! Measures the interrupt-IN report rate through WinUSB. The HIDAPI path was
//! measured at ~47 Hz on this device; hardware mode must not be slower.
//!
//! Run with: cargo run -p x52-core --example ratetest

use std::time::{Duration, Instant};

use x52_core::winusb::WinUsbDevice;

fn main() {
    let dev = match WinUsbDevice::open(0x06A3, 0x0762) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("open failed: {e}");
            std::process::exit(1);
        }
    };
    println!("open: OK, packet size {}", dev.packet_size());

    let mut buffer = vec![0u8; 64];
    let window = Duration::from_secs(3);

    // Warm up so the first blocking read is not counted.
    let _ = dev.read(&mut buffer);

    let start = Instant::now();
    let mut count = 0u64;
    let mut errors = 0u64;
    let mut last_len = 0usize;
    while start.elapsed() < window {
        match dev.read(&mut buffer) {
            Ok(0) => {}
            Ok(n) => {
                count += 1;
                last_len = n;
            }
            Err(e) => {
                if errors == 0 {
                    println!("first error: {e}");
                }
                errors += 1;
                if errors > 5 {
                    break;
                }
            }
        }
    }
    let secs = start.elapsed().as_secs_f64();
    println!(
        "{} reports in {:.2} s = {:.1} Hz (last length {}, errors {})",
        count,
        secs,
        count as f64 / secs,
        last_len,
        errors
    );
}
