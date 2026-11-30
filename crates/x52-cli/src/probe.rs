// SPDX-License-Identifier: BSD-3-Clause
//!
//! x52probe - raw hardware diagnostics, bypassing the service.
//!
//! The Linux tool could exercise every output feature because libusb can issue
//! the vendor control transfer. On Windows only the input side is reachable
//! through HIDAPI, so the output subcommands explain what is missing instead of
//! pretending to work; `caps` prints the evidence.

use std::io::Write;
use std::time::{Duration, Instant};

use x52_core::input::parse_report;
use x52_core::ipc;
use x52_core::protocol::{Axis, Button, BUTTON_COUNT, PRODUCT_ID, VENDOR_ID};
use x52_core::transport::{enumerate, DeviceError, Transport};

fn usage() {
    println!(
        "\
x52probe - raw X52 Pro diagnostics

Usage: x52probe <command>

  info                 enumerate the device and its HID collections
  caps                 show the report capabilities and the write-channel probe
  listen [seconds]     dump parsed input reports (default 5)
  text <l1> <l2> <l3>  write the MFD (needs the WinUSB backend)
  led <name> <colour>  set one LED (needs the WinUSB backend)
  clock                program the clock (needs the WinUSB backend)
  selftest             exercise every output feature (needs the WinUSB backend)
  raw <cmd> <value>    send a raw vendor command (hex)
  status               query the running service over the pipe"
    );
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = args.first().cloned().unwrap_or_else(|| "info".to_string());
    let code = match cmd.as_str() {
        "info" => info(),
        "caps" => caps(),
        "listen" => listen(args.get(1).and_then(|s| s.parse().ok()).unwrap_or(5)),
        "status" => status(),
        "raw" => raw(&args[1..]),
        "text" | "led" | "clock" | "selftest" => needs_backend(&cmd),
        "help" | "--help" | "-h" => {
            usage();
            0
        }
        other => {
            eprintln!("x52probe: unknown command '{other}'\n");
            usage();
            2
        }
    };
    std::process::exit(code);
}

fn info() -> i32 {
    match enumerate(VENDOR_ID, PRODUCT_ID) {
        Ok(list) if list.is_empty() => {
            println!("no X52 Pro found ({VENDOR_ID:04x}:{PRODUCT_ID:04x})");
            1
        }
        Ok(list) => {
            for (i, d) in list.iter().enumerate() {
                println!("collection {i}");
                println!("  vendor      : {:04x}", d.vendor_id);
                println!("  product     : {:04x}", d.product_id);
                println!("  manufacturer: {}", d.manufacturer);
                println!("  product     : {}", d.product);
                println!(
                    "  serial      : {}",
                    if d.serial.is_empty() { "-" } else { &d.serial }
                );
                println!("  path        : {}", d.path);
                println!("  firmware    : {:04x}", d.release);
            }
            0
        }
        Err(e) => {
            eprintln!("x52probe: {e}");
            1
        }
    }
}

/// The single most useful command on Windows: it shows exactly what the HID
/// stack exposes, which is why the MFD cannot be driven through HIDAPI.
fn caps() -> i32 {
    println!("X52 Pro report capabilities\n");
    match enumerate(VENDOR_ID, PRODUCT_ID) {
        Ok(list) if list.is_empty() => {
            // Expected once WinUSB is bound: the HID collection disappears with
            // hidusb. Keep going, because the USB node and the driver binding are
            // exactly what hardware mode has to report.
            println!("0 HID collection(s) - expected while WinUSB is bound");
        }
        Ok(list) => {
            println!("{} HID collection(s) found", list.len());
            for d in &list {
                println!("  {}", d.path);
            }
        }
        Err(e) => {
            eprintln!("enumerate failed: {e}");
            return 1;
        }
    }

    let api = match hidapi::HidApi::new() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("hidapi init failed: {e}");
            return 1;
        }
    };
    let mut wrote_anything = false;
    if let Ok(dev) = api.open(VENDOR_ID, PRODUCT_ID) {
        // A 16 byte input report is what this firmware declares; there is no
        // output or feature report to target, so every write path fails.
        let probe: [u8; 5] = [0x00, 0xb2, 0x00, 0xff, 0x00];
        match dev.send_feature_report(&probe) {
            Ok(_) => wrote_anything = true,
            Err(e) => println!("send_feature_report: not supported ({e})"),
        }
        match dev.write(&probe) {
            Ok(_) => wrote_anything = true,
            Err(e) => println!("write: not supported ({e})"),
        }
    }

    println!(
        "\nwrite channel: {}",
        if wrote_anything {
            "AVAILABLE"
        } else {
            "unavailable (HIDAPI mode)"
        }
    );

    // Which driver is bound decides whether the vendor channel is reachable at
    // all, so report it explicitly instead of inferring from the write errors.
    match x52_core::winusb::enumerate_usb_devices(VENDOR_ID, PRODUCT_ID) {
        devices if devices.is_empty() => println!("usb device nodes : none"),
        devices => {
            println!("usb device nodes : {}", devices.len());
            for d in &devices {
                println!("  {}", d.path);
            }
        }
    }
    match x52_core::winusb::is_winusb_bound(VENDOR_ID, PRODUCT_ID) {
        Ok(true) => println!("driver binding   : WinUSB (vendor channel reachable)"),
        Ok(false) => println!("driver binding   : hidusb (vendor channel unreachable)"),
        Err(e) => println!("driver binding   : {e}"),
    }

    if !wrote_anything {
        println!(
            "The retail X52 Pro descriptor declares only a 16 byte input report\n\
             (OutputReportByteLength = 0, FeatureReportByteLength = 0). The LEDs,\n\
             MFD and clock need the vendor control transfer, which requires the\n\
             WinUSB backend: see docs/HARDWARE-MODE.md."
        );
    }
    0
}

fn listen(seconds: u64) -> i32 {
    let api = match hidapi::HidApi::new() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("hidapi init failed: {e}");
            return 1;
        }
    };
    let dev = match api.open(VENDOR_ID, PRODUCT_ID) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("cannot open the device: {e}");
            return 1;
        }
    };

    println!("Listening for {seconds} s (Ctrl-C to stop)");
    let start = Instant::now();
    let mut buf = [0u8; 64];
    let mut frames = 0u64;
    let mut last_buttons = [false; BUTTON_COUNT];
    let mut last_print = Instant::now() - Duration::from_secs(1);

    while start.elapsed() < Duration::from_secs(seconds) {
        match dev.read_timeout(&mut buf, 50) {
            Ok(0) => continue,
            Ok(n) => {
                let Some(state) = parse_report(&buf[..n]) else {
                    continue;
                };
                frames += 1;
                let changed = state.buttons != last_buttons;
                last_buttons = state.buttons;
                if changed || last_print.elapsed() > Duration::from_millis(250) {
                    last_print = Instant::now();
                    let pressed: Vec<&str> = state
                        .buttons
                        .iter()
                        .enumerate()
                        .filter(|(_, d)| **d)
                        .map(|(i, _)| Button::ALL[i].name())
                        .collect();
                    println!(
                        "x={:4} y={:4} twist={:4} thr={:3} rx={:3} ry={:3} slider={:3} hat={} thumb={},{} buttons=[{}]",
                        state.axis[Axis::X.index()],
                        state.axis[Axis::Y.index()],
                        state.axis[Axis::Twist.index()],
                        state.axis[Axis::Throttle.index()],
                        state.axis[Axis::RotaryX.index()],
                        state.axis[Axis::RotaryY.index()],
                        state.axis[Axis::Slider.index()],
                        state.hat,
                        state.thumb_x,
                        state.thumb_y,
                        pressed.join(",")
                    );
                }
            }
            Err(e) => {
                eprintln!("read failed: {e}");
                return 1;
            }
        }
    }
    println!(
        "{frames} frames in {:.1} s ({:.1} Hz)",
        start.elapsed().as_secs_f64(),
        frames as f64 / start.elapsed().as_secs_f64().max(0.001)
    );
    print!("raw report: ");
    for b in last_report(&buf) {
        print!("{b:02x} ");
    }
    println!();
    0
}

fn last_report(buf: &[u8]) -> &[u8] {
    &buf[..16.min(buf.len())]
}

fn status() -> i32 {
    match ipc::Client::connect_default() {
        Ok(mut client) => match client.request("get_state", serde_json::Value::Null) {
            Ok(v) => {
                println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
                0
            }
            Err(e) => {
                eprintln!("x52probe: {e}");
                1
            }
        },
        Err(e) => {
            eprintln!("x52probe: {e}");
            1
        }
    }
}

fn raw(rest: &[String]) -> i32 {
    if rest.len() < 2 {
        eprintln!("x52probe: raw needs <cmd-hex> <value-hex>");
        return 2;
    }
    let command = u16::from_str_radix(rest[0].trim_start_matches("0x"), 16).unwrap_or(0);
    let value = u16::from_str_radix(rest[1].trim_start_matches("0x"), 16).unwrap_or(0);

    let transport = match hidapi::HidApi::new() {
        Ok(_) => x52_core::transport::HidTransport::open(VENDOR_ID, PRODUCT_ID),
        Err(e) => {
            eprintln!("hidapi init failed: {e}");
            return 1;
        }
    };
    match transport {
        Ok(mut t) => match t.send(command, value) {
            Ok(()) => {
                println!("sent cmd={command:04x} value={value:04x}");
                let _ = std::io::stdout().flush();
                0
            }
            Err(DeviceError::NotSupported) => {
                println!(
                    "cmd={command:04x} value={value:04x} not sent: {}",
                    DeviceError::NotSupported
                );
                println!("{}", backend_hint());
                2
            }
            Err(e) => {
                eprintln!("send failed: {e}");
                1
            }
        },
        Err((e, msg)) => {
            eprintln!("cannot open the device: {e} ({msg})");
            1
        }
    }
}

fn backend_hint() -> &'static str {
    "The vendor control channel needs the WinUSB backend (docs/HARDWARE-MODE.md)."
}

fn needs_backend(cmd: &str) -> i32 {
    println!("'{cmd}' writes to the MFD/LED/clock channel, which HIDAPI cannot reach.");
    println!("{}", backend_hint());
    println!("Run `x52probe caps` for the evidence.");
    2
}
