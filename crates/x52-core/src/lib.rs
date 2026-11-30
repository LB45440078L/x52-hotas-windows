// SPDX-License-Identifier: BSD-3-Clause
//!
//! Shared model for the X52 Pro on Windows: protocol tables, the profile
//! format, the mode engine, diagnostics and the service IPC contract.
//!
//! Nothing here talks to the hardware except through [`transport::Transport`],
//! so the whole crate is unit-testable without a device.

pub mod clock;
pub mod diagnostics;
pub mod engine;
pub mod input;
pub mod ipc;
pub mod keymap;
pub mod leds;
pub mod mfd;
pub mod paths;
pub mod profile;
pub mod protocol;
pub mod rules;
pub mod settings;
pub mod telemetry;
pub mod transport;

#[cfg(windows)]
pub mod vjoy;
#[cfg(windows)]
pub mod winusb;

pub use clock::Clock;
pub use engine::{Engine, OutputSink};
pub use input::{parse_report, InputState};
pub use leds::Leds;
pub use mfd::Mfd;
pub use profile::{Action, ActionType, AxisConfig, MfdPage, Profile, Settings};
pub use protocol::{Axis, Button, Led, LedColor};
pub use transport::{DeviceError, DeviceInfo, Transport};

/// Firmware release reported by the unit this was developed against.
pub const TESTED_FIRMWARE: u16 = 0x2000;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
