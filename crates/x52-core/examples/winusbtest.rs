// SPDX-License-Identifier: BSD-3-Clause
//!
//! Reports exactly why the WinUSB channel does or does not open. The service and
//! `x52probe caps` both reduce this to a boolean, which is not enough when the
//! device is bound to WinUSB but the handle still fails.
//!
//! Run with: cargo run -p x52-core --example winusbtest

fn main() {
    let nodes = x52_core::winusb::enumerate_usb_devices(0x06A3, 0x0762);
    println!("usb nodes: {}", nodes.len());
    for node in &nodes {
        println!("  {}", node.path);
    }

    match x52_core::winusb::is_winusb_bound(0x06A3, 0x0762) {
        Ok(true) => println!("is_winusb_bound: true"),
        Ok(false) => println!("is_winusb_bound: false"),
        Err(e) => println!("is_winusb_bound: error {e}"),
    }

    match x52_core::winusb::WinUsbDevice::open(0x06A3, 0x0762) {
        Ok(dev) => {
            println!("open: OK {}", dev.path);
            match dev.control(0xB1, 128) {
                Ok(()) => println!("control 0xb1 (MFD brightness) = OK"),
                Err(e) => println!("control failed: {e:?}"),
            }
        }
        Err(e) => println!("open: FAILED {e}"),
    }
}
