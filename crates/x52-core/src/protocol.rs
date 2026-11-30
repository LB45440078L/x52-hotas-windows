// SPDX-License-Identifier: BSD-3-Clause
//!
//! X52 Pro protocol tables: command indices, LED wiring, button and axis
//! numbering.
//!
//! Everything that drives the throttle MFD (the green LCD), the LEDs, the shift
//! indicator and the on-board clocks is implemented with vendor control
//! requests:
//!
//! ```text
//! bmRequestType = 0x40 (Host->Device, Vendor, Device)
//! bRequest      = 0x91
//! wValue        = data
//! wIndex        = command
//! wLength       = 0
//! ```

pub const VENDOR_ID: u16 = 0x06a3;
pub const PRODUCT_ID: u16 = 0x0762;

pub const CONTROL_REQUEST_TYPE: u8 = 0x40;
pub const CONTROL_REQUEST: u8 = 0x91;
pub const CONTROL_TIMEOUT_MS: u32 = 5000;
pub const CONTROL_RETRIES: u32 = 3;

/// Delay inserted after every successful transfer. Newer Logitech firmware
/// silently drops back-to-back MFD appends, so the character stream needs a
/// small gap to be accepted.
pub const WRITE_DELAY_US: u64 = 2_000;

pub const MFD_LINE_WIDTH: usize = 16;
pub const MFD_LINE_COUNT: usize = 3;

pub mod cmd {
    /// MFD line write: value holds two characters, little endian.
    pub const MFD_LINE1: u16 = 0xd1;
    pub const MFD_LINE2: u16 = 0xd2;
    pub const MFD_LINE3: u16 = 0xd4;
    /// OR'ed into the line index to clear it.
    pub const MFD_CLEAR_MASK: u16 = 0x08;

    pub const MFD_BRIGHTNESS: u16 = 0xb1;
    pub const LED_BRIGHTNESS: u16 = 0xb2;

    /// LED on/off: value = (led_id << 8) | on
    pub const LED: u16 = 0xb8;

    /// Clock 1 (base): value = (h24 << 15) | (hour << 8) | minute
    pub const CLOCK1: u16 = 0xc0;
    /// Clocks 2 and 3 are offsets from clock 1 in minutes:
    ///   value = (h24 << 15) | (negative << 10) | (offset & 0x3ff)
    pub const CLOCK2_OFFSET: u16 = 0xc1;
    pub const CLOCK3_OFFSET: u16 = 0xc2;

    pub const DATE_DAY_MONTH: u16 = 0xc4;
    pub const DATE_YEAR: u16 = 0xc8;

    /// Shift indicator on the MFD.
    pub const SHIFT_INDICATOR: u16 = 0xfd;
    /// Throttle + POV blink indicator.
    pub const BLINK_INDICATOR: u16 = 0xb4;
}

/// MFD line base command per line index (0..2).
pub const MFD_LINE_BASE: [u16; MFD_LINE_COUNT] = [cmd::MFD_LINE1, cmd::MFD_LINE2, cmd::MFD_LINE3];

pub const INDICATOR_ON: u16 = 0x51;
pub const INDICATOR_OFF: u16 = 0x50;

// ---------------------------------------------------------------------------
// LEDs
// ---------------------------------------------------------------------------

/// The eight bicolour LEDs are physically two LEDs (red + green) addressed
/// independently; amber is red + green at once.
pub mod led_id {
    pub const FIRE: u8 = 1;
    pub const A_RED: u8 = 2;
    pub const A_GREEN: u8 = 3;
    pub const B_RED: u8 = 4;
    pub const B_GREEN: u8 = 5;
    pub const D_RED: u8 = 6;
    pub const D_GREEN: u8 = 7;
    pub const E_RED: u8 = 8;
    pub const E_GREEN: u8 = 9;
    pub const T1_RED: u8 = 10;
    pub const T1_GREEN: u8 = 11;
    pub const T2_RED: u8 = 12;
    pub const T2_GREEN: u8 = 13;
    pub const T3_RED: u8 = 14;
    pub const T3_GREEN: u8 = 15;
    pub const POV_RED: u8 = 16;
    pub const POV_GREEN: u8 = 17;
    pub const I_RED: u8 = 18;
    pub const I_GREEN: u8 = 19;
    pub const THROTTLE: u8 = 20;

    /// Highest physical LED index, usable as an array bound.
    pub const COUNT: usize = 21;
}

/// Logical (user facing) LEDs.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
#[repr(u8)]
pub enum Led {
    Fire = 0,
    A,
    B,
    D,
    E,
    T1,
    T2,
    T3,
    Pov,
    Clutch,
    Throttle,
}

impl Led {
    pub const COUNT: usize = 11;
    pub const ALL: [Led; Self::COUNT] = [
        Led::Fire,
        Led::A,
        Led::B,
        Led::D,
        Led::E,
        Led::T1,
        Led::T2,
        Led::T3,
        Led::Pov,
        Led::Clutch,
        Led::Throttle,
    ];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn from_index(i: usize) -> Option<Led> {
        Self::ALL.get(i).copied()
    }

    /// Stable identifier used by profiles and the IPC API.
    pub fn name(self) -> &'static str {
        const NAMES: [&str; Led::COUNT] = [
            "fire", "a", "b", "d", "e", "t1", "t2", "t3", "pov", "clutch", "throttle",
        ];
        NAMES[self.index()]
    }

    pub fn from_name(name: &str) -> Option<Led> {
        const NAMES: [&str; Led::COUNT] = [
            "fire", "a", "b", "d", "e", "t1", "t2", "t3", "pov", "clutch", "throttle",
        ];
        if let Some(i) = NAMES.iter().position(|n| n.eq_ignore_ascii_case(name)) {
            return Some(Led::ALL[i]);
        }
        // A couple of friendly aliases used by the vendor software.
        if name.eq_ignore_ascii_case("i") {
            return Some(Led::Clutch);
        }
        if name.eq_ignore_ascii_case("trigger") {
            return Some(Led::Fire);
        }
        None
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
#[repr(u8)]
pub enum LedColor {
    #[serde(rename = "off")]
    Off = 0,
    #[serde(rename = "red")]
    Red = 1,
    #[serde(rename = "amber")]
    Amber = 2,
    #[serde(rename = "green")]
    Green = 3,
}

impl LedColor {
    pub fn name(self) -> &'static str {
        match self {
            LedColor::Off => "off",
            LedColor::Red => "red",
            LedColor::Amber => "amber",
            LedColor::Green => "green",
        }
    }

    pub fn from_name(name: &str) -> Option<LedColor> {
        if name.eq_ignore_ascii_case("off") || name.eq_ignore_ascii_case("none") {
            Some(LedColor::Off)
        } else if name.eq_ignore_ascii_case("red") {
            Some(LedColor::Red)
        } else if name.eq_ignore_ascii_case("amber")
            || name.eq_ignore_ascii_case("yellow")
            || name.eq_ignore_ascii_case("orange")
        {
            Some(LedColor::Amber)
        } else if name.eq_ignore_ascii_case("green") {
            Some(LedColor::Green)
        } else {
            None
        }
    }
}

pub struct LedWiring {
    pub red: u8,
    pub green: u8,
    pub bicolour: bool,
}

/// Physical wiring of a logical LED.
pub fn led_wiring(led: Led) -> LedWiring {
    use led_id::*;
    let (red, green, bicolour) = match led {
        Led::Fire => (FIRE, FIRE, false),
        Led::A => (A_RED, A_GREEN, true),
        Led::B => (B_RED, B_GREEN, true),
        Led::D => (D_RED, D_GREEN, true),
        Led::E => (E_RED, E_GREEN, true),
        Led::T1 => (T1_RED, T1_GREEN, true),
        Led::T2 => (T2_RED, T2_GREEN, true),
        Led::T3 => (T3_RED, T3_GREEN, true),
        Led::Pov => (POV_RED, POV_GREEN, true),
        Led::Clutch => (I_RED, I_GREEN, true),
        Led::Throttle => (THROTTLE, THROTTLE, false),
    };
    LedWiring {
        red,
        green,
        bicolour,
    }
}

// ---------------------------------------------------------------------------
// Buttons and axes
// ---------------------------------------------------------------------------

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
#[repr(u8)]
pub enum Button {
    TriggerPrimary = 0,
    Fire,
    A,
    B,
    C,
    Shift,
    D,
    E,
    T1Up,
    T1Down,
    T2Up,
    T2Down,
    T3Up,
    T3Down,
    TriggerSecondary,
    MousePrimary,
    MouseWheelDown,
    MouseWheelUp,
    MouseSecondary,
    StickHatUp,
    StickHatRight,
    StickHatDown,
    StickHatLeft,
    ThrottleHatUp,
    ThrottleHatRight,
    ThrottleHatDown,
    ThrottleHatLeft,
    Mode1,
    Mode2,
    Mode3,
    Clutch,
    Function,
    StartStop,
    Reset,
    PageUp,
    PageDown,
    Up,
    Down,
    MfdSelect,
}

pub const BUTTON_COUNT: usize = 39;

impl Button {
    pub const ALL: [Button; BUTTON_COUNT] = [
        Button::TriggerPrimary,
        Button::Fire,
        Button::A,
        Button::B,
        Button::C,
        Button::Shift,
        Button::D,
        Button::E,
        Button::T1Up,
        Button::T1Down,
        Button::T2Up,
        Button::T2Down,
        Button::T3Up,
        Button::T3Down,
        Button::TriggerSecondary,
        Button::MousePrimary,
        Button::MouseWheelDown,
        Button::MouseWheelUp,
        Button::MouseSecondary,
        Button::StickHatUp,
        Button::StickHatRight,
        Button::StickHatDown,
        Button::StickHatLeft,
        Button::ThrottleHatUp,
        Button::ThrottleHatRight,
        Button::ThrottleHatDown,
        Button::ThrottleHatLeft,
        Button::Mode1,
        Button::Mode2,
        Button::Mode3,
        Button::Clutch,
        Button::Function,
        Button::StartStop,
        Button::Reset,
        Button::PageUp,
        Button::PageDown,
        Button::Up,
        Button::Down,
        Button::MfdSelect,
    ];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn name(self) -> &'static str {
        const NAMES: [&str; BUTTON_COUNT] = [
            "trigger",
            "fire",
            "a",
            "b",
            "c",
            "shift",
            "d",
            "e",
            "t1-up",
            "t1-down",
            "t2-up",
            "t2-down",
            "t3-up",
            "t3-down",
            "secondary-trigger",
            "mouse-primary",
            "wheel-down",
            "wheel-up",
            "mouse-secondary",
            "hat-up",
            "hat-right",
            "hat-down",
            "hat-left",
            "throttle-hat-up",
            "throttle-hat-right",
            "throttle-hat-down",
            "throttle-hat-left",
            "mode-1",
            "mode-2",
            "mode-3",
            "clutch",
            "function",
            "start-stop",
            "reset",
            "page-up",
            "page-down",
            "up",
            "down",
            "mfd-select",
        ];
        NAMES[self.index()]
    }

    pub fn from_name(name: &str) -> Option<Button> {
        Button::ALL
            .iter()
            .copied()
            .find(|b| b.name().eq_ignore_ascii_case(name))
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
#[repr(u8)]
pub enum Axis {
    X = 0,
    Y,
    Twist,
    Throttle,
    RotaryX,
    RotaryY,
    Slider,
}

pub const AXIS_COUNT: usize = 7;

impl Axis {
    pub const ALL: [Axis; AXIS_COUNT] = [
        Axis::X,
        Axis::Y,
        Axis::Twist,
        Axis::Throttle,
        Axis::RotaryX,
        Axis::RotaryY,
        Axis::Slider,
    ];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn name(self) -> &'static str {
        const NAMES: [&str; AXIS_COUNT] = [
            "x", "y", "twist", "throttle", "rotary-x", "rotary-y", "slider",
        ];
        NAMES[self.index()]
    }

    pub fn from_name(name: &str) -> Option<Axis> {
        Axis::ALL
            .iter()
            .copied()
            .find(|a| a.name().eq_ignore_ascii_case(name))
    }

    /// Raw maximum reported by the firmware for this axis.
    pub fn raw_max(self) -> i32 {
        match self {
            Axis::X | Axis::Y | Axis::Twist => 1023,
            _ => 255,
        }
    }

    /// Axes that return to the middle when released. Only these have a
    /// meaningful "rest position" to correct.
    pub fn is_centred(self) -> bool {
        matches!(self, Axis::X | Axis::Y | Axis::Twist)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn led_names_round_trip() {
        for led in Led::ALL {
            assert_eq!(Led::from_name(led.name()), Some(led));
        }
        assert_eq!(Led::from_name("FIRE"), Some(Led::Fire));
        assert_eq!(Led::from_name("i"), Some(Led::Clutch));
        assert_eq!(Led::from_name("trigger"), Some(Led::Fire));
        assert_eq!(Led::from_name("nope"), None);
    }

    #[test]
    fn led_wiring_matches_protocol() {
        let w = led_wiring(Led::A);
        assert_eq!((w.red, w.green), (2, 3));
        assert!(w.bicolour);
        let w = led_wiring(Led::T3);
        assert_eq!((w.red, w.green), (14, 15));
        let w = led_wiring(Led::Throttle);
        assert_eq!((w.red, w.green, w.bicolour), (20, 20, false));
        let w = led_wiring(Led::Clutch);
        assert_eq!((w.red, w.green), (18, 19));
    }

    #[test]
    fn button_table_is_complete_and_unique() {
        assert_eq!(Button::ALL.len(), BUTTON_COUNT);
        assert_eq!(Button::MfdSelect.index(), 38);
        let mut names: Vec<_> = Button::ALL.iter().map(|b| b.name()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), BUTTON_COUNT);
        for b in Button::ALL {
            assert_eq!(Button::from_name(b.name()), Some(b));
        }
    }

    #[test]
    fn axis_names_and_ranges() {
        assert_eq!(Axis::X.name(), "x");
        assert_eq!(Axis::RotaryY.name(), "rotary-y");
        assert_eq!(Axis::X.raw_max(), 1023);
        assert_eq!(Axis::Slider.raw_max(), 255);
        assert!(Axis::Twist.is_centred());
        assert!(!Axis::Throttle.is_centred());
    }

    #[test]
    fn led_colors() {
        assert_eq!(LedColor::from_name("yellow"), Some(LedColor::Amber));
        assert_eq!(LedColor::from_name("NONE"), Some(LedColor::Off));
        assert_eq!(LedColor::Amber.name(), "amber");
    }
}
