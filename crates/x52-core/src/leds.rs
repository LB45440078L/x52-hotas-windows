// SPDX-License-Identifier: BSD-3-Clause
//!
//! Logical LED state mapped onto the physical red/green pairs, with dirty
//! tracking so a refresh only sends what changed.

use crate::protocol::{cmd, led_id, led_wiring, Led, LedColor, INDICATOR_OFF, INDICATOR_ON};
use crate::transport::{DeviceError, Transport};

pub struct Leds {
    colors: [LedColor; Led::COUNT],
    physical: [bool; led_id::COUNT],
    physical_dirty: [bool; led_id::COUNT],
    brightness: u8,
    brightness_dirty: bool,
    shift: bool,
    shift_dirty: bool,
    blink: bool,
    blink_dirty: bool,
}

impl Default for Leds {
    fn default() -> Self {
        Self::new()
    }
}

impl Leds {
    pub fn new() -> Self {
        let mut l = Self {
            colors: [LedColor::Off; Led::COUNT],
            physical: [false; led_id::COUNT],
            physical_dirty: [false; led_id::COUNT],
            brightness: 128,
            brightness_dirty: false,
            shift: false,
            shift_dirty: false,
            blink: false,
            blink_dirty: false,
        };
        l.reset();
        l
    }

    pub fn reset(&mut self) {
        self.colors = [LedColor::Off; Led::COUNT];
        self.physical = [false; led_id::COUNT];
        self.physical_dirty = [false; led_id::COUNT];
        self.brightness = 128;
        self.brightness_dirty = false;
        self.shift = false;
        self.shift_dirty = false;
        self.blink = false;
        self.blink_dirty = false;
        self.mark_all_dirty();
    }

    fn apply(&mut self, led: Led, color: LedColor) {
        let w = led_wiring(led);
        let red = w.red as usize;
        let green = w.green as usize;

        if !w.bicolour {
            let on = color != LedColor::Off;
            self.physical[red] = on;
            self.physical_dirty[red] = true;
            return;
        }

        let r = matches!(color, LedColor::Red | LedColor::Amber);
        let g = matches!(color, LedColor::Green | LedColor::Amber);
        self.physical[red] = r;
        self.physical[green] = g;
        self.physical_dirty[red] = true;
        self.physical_dirty[green] = true;
    }

    pub fn set(&mut self, led: Led, color: LedColor) {
        let i = led.index();
        if self.colors[i] == color {
            return;
        }
        self.colors[i] = color;
        self.apply(led, color);
    }

    pub fn get(&self, led: Led) -> LedColor {
        self.colors[led.index()]
    }

    pub fn set_all(&mut self, color: LedColor) {
        for led in Led::ALL {
            self.set(led, color);
        }
    }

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

    pub fn set_shift(&mut self, on: bool) {
        if self.shift == on {
            return;
        }
        self.shift = on;
        self.shift_dirty = true;
    }

    pub fn shift(&self) -> bool {
        self.shift
    }

    pub fn set_blink(&mut self, on: bool) {
        if self.blink == on {
            return;
        }
        self.blink = on;
        self.blink_dirty = true;
    }

    pub fn blink(&self) -> bool {
        self.blink
    }

    pub fn mark_all_dirty(&mut self) {
        self.physical_dirty = [true; led_id::COUNT];
        self.brightness_dirty = true;
        self.shift_dirty = true;
        self.blink_dirty = true;
    }

    pub fn mark_all_clean(&mut self) {
        self.physical_dirty = [false; led_id::COUNT];
        self.brightness_dirty = false;
        self.shift_dirty = false;
        self.blink_dirty = false;
    }

    pub fn is_dirty(&self) -> bool {
        self.brightness_dirty
            || self.shift_dirty
            || self.blink_dirty
            || self.physical_dirty.iter().any(|d| *d)
    }

    pub fn flush(&mut self, dev: &mut dyn Transport) -> Result<(), DeviceError> {
        if !dev.is_open() {
            return Err(DeviceError::Disconnected);
        }

        if self.brightness_dirty {
            dev.send(cmd::LED_BRIGHTNESS, self.brightness as u16)?;
            self.brightness_dirty = false;
        }

        for id in 1..led_id::COUNT {
            if !self.physical_dirty[id] {
                continue;
            }
            let value = ((id as u16) << 8) | u16::from(self.physical[id]);
            dev.send(cmd::LED, value)?;
            self.physical_dirty[id] = false;
        }

        if self.shift_dirty {
            dev.send(
                cmd::SHIFT_INDICATOR,
                if self.shift {
                    INDICATOR_ON
                } else {
                    INDICATOR_OFF
                },
            )?;
            self.shift_dirty = false;
        }

        if self.blink_dirty {
            dev.send(
                cmd::BLINK_INDICATOR,
                if self.blink {
                    INDICATOR_ON
                } else {
                    INDICATOR_OFF
                },
            )?;
            self.blink_dirty = false;
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::RecordingTransport;

    #[test]
    fn amber_lights_both_halves() {
        let mut l = Leds::new();
        l.mark_all_clean();
        l.set(Led::A, LedColor::Amber);
        let mut t = RecordingTransport::new();
        l.flush(&mut t).unwrap();
        assert_eq!(
            t.sent,
            vec![(0xb8, (2u16 << 8) | 1), (0xb8, (3u16 << 8) | 1)]
        );
    }

    #[test]
    fn single_colour_leds_ignore_colour() {
        let mut l = Leds::new();
        l.mark_all_clean();
        l.set(Led::Fire, LedColor::Green);
        let mut t = RecordingTransport::new();
        l.flush(&mut t).unwrap();
        assert_eq!(t.sent, vec![(0xb8, (1u16 << 8) | 1)]);
    }

    #[test]
    fn switching_colour_clears_the_other_half() {
        let mut l = Leds::new();
        l.mark_all_clean();
        l.set(Led::T1, LedColor::Red);
        let mut t = RecordingTransport::new();
        l.flush(&mut t).unwrap();
        l.set(Led::T1, LedColor::Green);
        let mut t2 = RecordingTransport::new();
        l.flush(&mut t2).unwrap();
        assert_eq!(
            t2.sent,
            vec![(0xb8, (10u16 << 8)), (0xb8, (11u16 << 8) | 1)]
        );
    }

    #[test]
    fn indicators_use_the_documented_values() {
        let mut l = Leds::new();
        l.mark_all_clean();
        l.set_shift(true);
        l.set_blink(true);
        let mut t = RecordingTransport::new();
        l.flush(&mut t).unwrap();
        assert_eq!(t.sent, vec![(0xfd, 0x51), (0xb4, 0x51)]);
    }

    #[test]
    fn brightness_precedes_leds() {
        let mut l = Leds::new();
        l.set_brightness(64);
        l.set(Led::B, LedColor::Green);
        let mut t = RecordingTransport::new();
        l.flush(&mut t).unwrap();
        assert_eq!(t.sent[0], (0xb2, 64));
    }
}
