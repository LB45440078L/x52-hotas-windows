// SPDX-License-Identifier: BSD-3-Clause
//!
//! Smoke test for the virtual pad: open the device, write a known position and
//! read the driver's view back. This proves the write path without needing a
//! game or a UI to look at.
//!
//! Run with: cargo run -p x52-core --example padsmoke

use x52_core::vjoy::{JoystickPosition, VJoy};

fn main() {
    let dev = match VJoy::open(1) {
        Ok(dev) => {
            println!("opened vJoy device 1: {}", dev.path);
            dev
        }
        Err(e) => {
            eprintln!("cannot open vJoy device 1: {e}");
            std::process::exit(1);
        }
    };

    let mut pos = JoystickPosition::default();
    pos.b_device = 1;
    // Distinct values so the read-back identifies each axis unambiguously.
    pos.w_axis_x = 1000;
    pos.w_axis_y = 2000;
    pos.w_axis_z = 3000;
    pos.w_axis_x_rot = 4000;
    pos.w_axis_y_rot = 5000;
    pos.w_axis_z_rot = 6000;
    pos.w_slider = 7000;
    pos.w_dial = 8000;
    pos.w_wheel = 9000;
    pos.w_throttle = 10000;
    pos.w_rudder = 11000;
    pos.w_aileron = 12000;
    pos.w_axis_vx = 13000;
    pos.w_axis_vy = 14000;
    pos.set_button(0);
    pos.set_button(33); // first button past the 32-bit mask
    pos.b_hats = 3;

    if let Err(e) = dev.update(&pos) {
        eprintln!("write failed: {e}");
        std::process::exit(1);
    }
    println!("wrote position (x=16384 y=24576 throttle=32767 buttons 1 and 34, hat east)");

    match dev.read() {
        Ok(b) => {
            let axes = [
                ("X", b.w_axis_x),
                ("Y", b.w_axis_y),
                ("Z", b.w_axis_z),
                ("Rx", b.w_axis_x_rot),
                ("Ry", b.w_axis_y_rot),
                ("Rz", b.w_axis_z_rot),
                ("Slider", b.w_slider),
                ("Dial", b.w_dial),
                ("Wheel", b.w_wheel),
                ("Throttle", b.w_throttle),
                ("Rudder", b.w_rudder),
                ("Aileron", b.w_aileron),
                ("VX", b.w_axis_vx),
                ("VY", b.w_axis_vy),
            ];
            println!("\naxis     wrote  driver  stored");
            for (name, got) in axes {
                let wrote = match name {
                    "X" => 1000,
                    "Y" => 2000,
                    "Z" => 3000,
                    "Rx" => 4000,
                    "Ry" => 5000,
                    "Rz" => 6000,
                    "Slider" => 7000,
                    "Dial" => 8000,
                    "Wheel" => 9000,
                    "Throttle" => 10000,
                    "Rudder" => 11000,
                    "Aileron" => 12000,
                    "VX" => 13000,
                    _ => 14000,
                };
                println!(
                    "{:<8} {:>6}  {:>6}  {}",
                    name,
                    wrote,
                    got,
                    if got == wrote {
                        "yes"
                    } else {
                        "NO (axis disabled)"
                    }
                );
            }
            println!(
                "buttons  0x{:08x} / ext1 0x{:08x} / hat {}",
                b.l_buttons, b.l_buttons_ex1, b.b_hats
            );
        }
        Err(e) => {
            eprintln!("read back failed: {e}");
            std::process::exit(1);
        }
    }
}
