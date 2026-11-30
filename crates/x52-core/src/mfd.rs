// SPDX-License-Identifier: BSD-3-Clause
//!
//! Model of the throttle multi-function display: three 16 character lines,
//! brightness, and a dirty-line mechanism so only what changed is sent.

use crate::protocol::{cmd, MFD_LINE_BASE, MFD_LINE_COUNT, MFD_LINE_WIDTH};
use crate::transport::{DeviceError, Transport};

/// Folds one code point to something the LCD can show. The display is a fixed
/// 5x7 segment cell set: ASCII 0x20..0x5f renders, everything else is folded to
/// a close ASCII equivalent or to '?'.
pub fn fold_codepoint(cp: u32) -> char {
    if cp < 0x80 {
        let mut c = cp as u8;
        if c.is_ascii_lowercase() {
            c = c.to_ascii_uppercase();
        }
        if (0x20..=0x5f).contains(&cp) {
            return c as char;
        }
        match cp {
            0x09 | 0x7f => return ' ',
            _ => {}
        }
        if (0x60..=0x7e).contains(&cp) {
            return c as char;
        }
        return '?';
    }

    // Latin-1 supplement and common typographic characters.
    match cp {
        0x00a0 => return ' ',
        0x00b0 => return 'O', // degree
        0x00b1 => return '+', // plus-minus
        0x00b7 => return '.',
        0x00d7 => return 'x',
        0x00f7 => return '/',
        0x2013 | 0x2014 => return '-',
        0x2018 | 0x2019 => return '\'',
        0x201c | 0x201d => return '"',
        0x2026 => return '.',
        0x20ac => return 'E',
        _ => {}
    }

    // Strip accents from the Latin-1 range.
    if (0x00c0..=0x00c5).contains(&cp) || (0x00e0..=0x00e5).contains(&cp) {
        return 'A';
    }
    if cp == 0x00c7 || cp == 0x00e7 {
        return 'C';
    }
    if (0x00c8..=0x00cb).contains(&cp) || (0x00e8..=0x00eb).contains(&cp) {
        return 'E';
    }
    if (0x00cc..=0x00cf).contains(&cp) || (0x00ec..=0x00ef).contains(&cp) {
        return 'I';
    }
    if cp == 0x00d1 || cp == 0x00f1 {
        return 'N';
    }
    if (0x00d2..=0x00d6).contains(&cp) || (0x00f2..=0x00f6).contains(&cp) {
        return 'O';
    }
    if matches!(cp, 0x00d9..=0x00dc) || matches!(cp, 0x00f9..=0x00fc) {
        return 'U';
    }
    if cp == 0x00dd || cp == 0x00fd || cp == 0x00ff {
        return 'Y';
    }
    if cp == 0x00df {
        return 'S';
    }

    '?'
}

/// Converts arbitrary UTF-8 into exactly `width` displayable characters,
/// truncating and space-padding.
pub fn sanitize(utf8: &str, width: usize) -> String {
    let mut out = String::with_capacity(width);
    for ch in utf8.chars() {
        if out.len() >= width {
            break;
        }
        out.push(fold_codepoint(ch as u32));
    }
    while out.len() < width {
        out.push(' ');
    }
    out
}

pub struct Mfd {
    lines: [[u8; MFD_LINE_WIDTH]; MFD_LINE_COUNT],
    dirty: [bool; MFD_LINE_COUNT],
    brightness: u8,
    brightness_dirty: bool,
}

impl Default for Mfd {
    fn default() -> Self {
        Self::new()
    }
}

impl Mfd {
    pub fn new() -> Self {
        let mut m = Self {
            lines: [[b' '; MFD_LINE_WIDTH]; MFD_LINE_COUNT],
            dirty: [true; MFD_LINE_COUNT],
            brightness: 128,
            brightness_dirty: false,
        };
        m.clear_local();
        m
    }

    fn clear_local(&mut self) {
        for line in &mut self.lines {
            *line = [b' '; MFD_LINE_WIDTH];
        }
        self.dirty = [true; MFD_LINE_COUNT];
    }

    /// Sets a line, padding with spaces and truncating to 16 columns.
    /// Returns true when the visible content changed.
    pub fn set_line(&mut self, line: usize, text: &str) -> bool {
        if line >= MFD_LINE_COUNT {
            return false;
        }
        let s = sanitize(text, MFD_LINE_WIDTH);
        let bytes = s.as_bytes();
        if self.lines[line][..] == *bytes {
            return false;
        }
        self.lines[line].copy_from_slice(bytes);
        self.dirty[line] = true;
        true
    }

    pub fn set_lines(&mut self, l1: &str, l2: &str, l3: &str) -> bool {
        let a = self.set_line(0, l1);
        let b = self.set_line(1, l2);
        let c = self.set_line(2, l3);
        a || b || c
    }

    pub fn line(&self, line: usize) -> &[u8; MFD_LINE_WIDTH] {
        static EMPTY: [u8; MFD_LINE_WIDTH] = [0; MFD_LINE_WIDTH];
        self.lines.get(line).unwrap_or(&EMPTY)
    }

    /// The line with trailing spaces trimmed.
    pub fn line_string(&self, line: usize) -> String {
        if line >= MFD_LINE_COUNT {
            return String::new();
        }
        let s = String::from_utf8_lossy(&self.lines[line]).to_string();
        s.trim_end_matches(' ').to_string()
    }

    /// 0..=255
    pub fn set_brightness(&mut self, value: u8) {
        if self.brightness == value {
            return;
        }
        self.brightness = value;
        self.brightness_dirty = true;
    }

    pub fn brightness(&self) -> u8 {
        self.brightness
    }

    pub fn mark_all_dirty(&mut self) {
        self.dirty = [true; MFD_LINE_COUNT];
        self.brightness_dirty = true;
    }

    pub fn mark_all_clean(&mut self) {
        self.dirty = [false; MFD_LINE_COUNT];
        self.brightness_dirty = false;
    }

    pub fn is_dirty(&self) -> bool {
        self.brightness_dirty || self.dirty.iter().any(|d| *d)
    }

    fn encode_pair(&self, line: usize, index: usize) -> u16 {
        let lo = self.lines[line][index] as u16;
        let hi = self.lines[line][index + 1] as u16;
        lo | (hi << 8)
    }

    /// Pushes pending line/brightness updates to the device.
    pub fn flush(&mut self, dev: &mut dyn Transport) -> Result<(), DeviceError> {
        if !dev.is_open() {
            return Err(DeviceError::Disconnected);
        }

        if self.brightness_dirty {
            dev.send(cmd::MFD_BRIGHTNESS, self.brightness as u16)?;
            self.brightness_dirty = false;
        }

        for l in 0..MFD_LINE_COUNT {
            if !self.dirty[l] {
                continue;
            }
            dev.send(MFD_LINE_BASE[l] | cmd::MFD_CLEAR_MASK, 0)?;
            let mut i = 0;
            while i < MFD_LINE_WIDTH {
                let value = self.encode_pair(l, i);
                dev.send(MFD_LINE_BASE[l], value)?;
                i += 2;
            }
            self.dirty[l] = false;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::RecordingTransport;

    #[test]
    fn folding_matches_reference_behaviour() {
        assert_eq!(fold_codepoint('a' as u32), 'A');
        assert_eq!(fold_codepoint('Z' as u32), 'Z');
        assert_eq!(fold_codepoint('1' as u32), '1');
        assert_eq!(fold_codepoint(0x00e9), 'E'); // é
        assert_eq!(fold_codepoint(0x00b0), 'O'); // °
        assert_eq!(fold_codepoint(0x4e2d), '?'); // 中
        assert_eq!(fold_codepoint(0x09), ' ');
    }

    #[test]
    fn sanitize_pads_and_truncates_to_width() {
        assert_eq!(sanitize("hi", 16), "HI              ");
        assert_eq!(sanitize("0123456789abcdefXYZ", 16), "0123456789ABCDEF");
        assert_eq!(sanitize("", 4), "    ");
    }

    #[test]
    fn line_changes_are_reported_once() {
        let mut m = Mfd::new();
        m.mark_all_clean();
        assert!(!m.is_dirty());
        assert!(m.set_line(0, "hello"));
        assert!(!m.set_line(0, "HELLO")); // folded form is identical
        assert!(m.is_dirty());
    }

    #[test]
    fn flush_emits_clear_then_eight_pairs() {
        let mut m = Mfd::new();
        m.mark_all_clean();
        m.set_line(1, "AB");
        let mut t = RecordingTransport::new();
        m.flush(&mut t).unwrap();
        assert_eq!(t.sent.len(), 9);
        assert_eq!(t.sent[0], (0xd2 | 0x08, 0));
        // "AB" then spaces: first pair is 'A' | 'B'<<8
        assert_eq!(t.sent[1], (0xd2, (b'A' as u16) | ((b'B' as u16) << 8)));
        assert_eq!(t.sent[8], (0xd2, 0x2020));
        assert!(!m.is_dirty());
    }

    #[test]
    fn brightness_is_sent_before_lines() {
        let mut m = Mfd::new();
        m.set_brightness(200);
        let mut t = RecordingTransport::new();
        m.flush(&mut t).unwrap();
        assert_eq!(t.sent[0], (0xb1, 200));
    }
}
