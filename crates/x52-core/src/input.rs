// SPDX-License-Identifier: BSD-3-Clause
//!
//! Parser for the joystick's input report. Reading the raw report (rather than a
//! kernel-mapped view) keeps the app independent of whatever mapping the OS
//! applies and gives access to the values the firmware actually reports.

use crate::protocol::{Axis, Button, AXIS_COUNT, BUTTON_COUNT};

pub const RAW_REPORT_SIZE: usize = 15;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InputState {
    pub axis: [i32; AXIS_COUNT],
    pub buttons: [bool; BUTTON_COUNT],
    /// 0 = centred, 1..8 = clockwise starting north.
    pub hat: i32,
    /// 0..15
    pub thumb_x: i32,
    /// 0..15
    pub thumb_y: i32,
    /// Last report, for diagnostics.
    pub raw: [u8; RAW_REPORT_SIZE],
    pub device_index: i32,
}

impl Default for InputState {
    fn default() -> Self {
        Self {
            axis: [0; AXIS_COUNT],
            buttons: [false; BUTTON_COUNT],
            hat: 0,
            thumb_x: 0,
            thumb_y: 0,
            raw: [0; RAW_REPORT_SIZE],
            device_index: -1,
        }
    }
}

impl InputState {
    /// Normalised axis value in 0..1, respecting the raw range of each axis.
    pub fn normalized(&self, a: Axis) -> f64 {
        let v = self.axis[a.index()].clamp(0, a.raw_max());
        v as f64 / a.raw_max() as f64
    }

    pub fn button(&self, b: Button) -> bool {
        self.buttons[b.index()]
    }

    /// Set of pressed button indices, for the IPC state snapshot.
    pub fn pressed(&self) -> Vec<usize> {
        (0..BUTTON_COUNT).filter(|i| self.buttons[*i]).collect()
    }

    pub fn button_mask(&self) -> u64 {
        let mut mask = 0u64;
        for (i, down) in self.buttons.iter().enumerate() {
            if *down {
                mask |= 1u64 << i;
            }
        }
        mask
    }
}

/// Parses the 15-byte report. Also accepts a 16-byte buffer with a leading
/// report-ID byte, which is what the Windows HID stack hands to HIDAPI
/// (`InputReportByteLength = 16`, no report IDs in the descriptor).
pub fn parse_report(data: &[u8]) -> Option<InputState> {
    let d: &[u8] = match data.len() {
        RAW_REPORT_SIZE => data,
        n if n == RAW_REPORT_SIZE + 1 && data[0] == 0 => &data[1..],
        n if n > RAW_REPORT_SIZE => &data[1..=RAW_REPORT_SIZE],
        _ => return None,
    };

    let mut out = InputState::default();

    let w0 = u32::from(d[0])
        | (u32::from(d[1]) << 8)
        | (u32::from(d[2]) << 16)
        | (u32::from(d[3]) << 24);

    out.axis[Axis::X.index()] = (w0 & 0x3ff) as i32;
    out.axis[Axis::Y.index()] = ((w0 >> 10) & 0x3ff) as i32;
    // bits 20..21 are padding
    out.axis[Axis::Twist.index()] = ((w0 >> 22) & 0x3ff) as i32;
    out.axis[Axis::Throttle.index()] = d[4] as i32;
    out.axis[Axis::RotaryX.index()] = d[5] as i32;
    out.axis[Axis::RotaryY.index()] = d[6] as i32;
    out.axis[Axis::Slider.index()] = d[7] as i32;

    let mut bits = 0u64;
    for i in 0..5 {
        bits |= (d[8 + i] as u64) << (8 * i);
    }
    for i in 0..BUTTON_COUNT {
        out.buttons[i] = (bits >> i) & 1 != 0;
    }

    out.hat = ((d[13] >> 4) & 0x0f) as i32;
    out.thumb_y = (d[14] & 0x0f) as i32;
    out.thumb_x = ((d[14] >> 4) & 0x0f) as i32;
    out.raw.copy_from_slice(d);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::Button;

    /// A real report captured from the connected unit while at rest.
    const REST: [u8; 16] = [
        0x00, 0x00, 0x02, 0x08, 0x80, 0xA5, 0x22, 0xC2, 0x6D, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00,
        0x88,
    ];

    #[test]
    fn parses_a_sixteen_byte_report_with_report_id() {
        let st = parse_report(&REST).expect("report");
        assert_eq!(st.axis[Axis::X.index()], 512);
        assert_eq!(st.axis[Axis::Y.index()], 512);
        assert_eq!(st.axis[Axis::Twist.index()], 512);
        assert_eq!(st.axis[Axis::Throttle.index()], 0xA5);
        assert_eq!(st.axis[Axis::RotaryX.index()], 0x22);
        assert_eq!(st.axis[Axis::RotaryY.index()], 0xC2);
        assert_eq!(st.axis[Axis::Slider.index()], 0x6D);
        assert_eq!(st.hat, 0);
        assert_eq!((st.thumb_x, st.thumb_y), (8, 8));
        assert!(st.button(Button::Mode1));
        assert!(!st.button(Button::Fire));
        assert_eq!(st.raw[0], 0x00);
    }

    #[test]
    fn parses_the_bare_fifteen_byte_form() {
        let st = parse_report(&REST[1..]).expect("report");
        assert_eq!(st.axis[Axis::X.index()], 512);
    }

    #[test]
    fn rejects_short_reports() {
        assert!(parse_report(&[0u8; 3]).is_none());
        assert!(parse_report(&[]).is_none());
    }

    #[test]
    fn button_bits_are_little_endian_across_five_bytes() {
        let mut d = [0u8; 15];
        d[8] = 0b0000_0010; // button 1 = FIRE
        d[12] = 0b0100_0000; // button 38 = MFD select
        let st = parse_report(&d).expect("report");
        assert!(st.button(Button::Fire));
        assert!(st.button(Button::MfdSelect));
        assert_eq!(st.pressed(), vec![1, 38]);
        assert_eq!(st.button_mask(), (1 << 1) | (1 << 38));
    }

    #[test]
    fn normalisation_uses_per_axis_range() {
        let mut st = InputState::default();
        st.axis[Axis::X.index()] = 1023;
        st.axis[Axis::Throttle.index()] = 255;
        assert!((st.normalized(Axis::X) - 1.0).abs() < 1e-9);
        assert!((st.normalized(Axis::Throttle) - 1.0).abs() < 1e-9);
        st.axis[Axis::X.index()] = 0;
        assert_eq!(st.normalized(Axis::X), 0.0);
    }
}
