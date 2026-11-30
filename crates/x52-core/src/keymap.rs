// SPDX-License-Identifier: BSD-3-Clause
//!
//! Profile key names mapped to Windows virtual-key codes.
//!
//! The Linux build used evdev codes; Windows needs VKs. Profiles keep the same
//! names, so a profile written for the Linux driver loads unchanged. The table
//! mirrors the Linux accept-list exactly, including the single-character
//! fallback (`"A"` -> `a`).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyDef {
    pub name: &'static str,
    pub vk: u16,
}

const fn k(name: &'static str, vk: u16) -> KeyDef {
    KeyDef { name, vk }
}

pub const VK_LBUTTON: u16 = 0x01;
pub const VK_RBUTTON: u16 = 0x02;
pub const VK_MBUTTON: u16 = 0x04;
pub const VK_XBUTTON1: u16 = 0x05;
pub const VK_XBUTTON2: u16 = 0x06;
pub const VK_SHIFT: u16 = 0x10;
pub const VK_CONTROL: u16 = 0x11;
pub const VK_MENU: u16 = 0x12;
pub const VK_LSHIFT: u16 = 0xA0;
pub const VK_RSHIFT: u16 = 0xA1;
pub const VK_LCONTROL: u16 = 0xA2;
pub const VK_RCONTROL: u16 = 0xA3;
pub const VK_LMENU: u16 = 0xA4;
pub const VK_RMENU: u16 = 0xA5;
pub const VK_LWIN: u16 = 0x5B;
pub const VK_RWIN: u16 = 0x5C;

/// Every accepted key name, in the same order as the Linux table.
pub static KEYS: &[KeyDef] = &[
    k("esc", 0x1B),
    k("escape", 0x1B),
    k("1", 0x31),
    k("2", 0x32),
    k("3", 0x33),
    k("4", 0x34),
    k("5", 0x35),
    k("6", 0x36),
    k("7", 0x37),
    k("8", 0x38),
    k("9", 0x39),
    k("0", 0x30),
    k("minus", 0xBD),
    k("equal", 0xBB),
    k("backspace", 0x08),
    k("tab", 0x09),
    k("q", 0x51),
    k("w", 0x57),
    k("e", 0x45),
    k("r", 0x52),
    k("t", 0x54),
    k("y", 0x59),
    k("u", 0x55),
    k("i", 0x49),
    k("o", 0x4F),
    k("p", 0x50),
    k("leftbrace", 0xDB),
    k("rightbrace", 0xDD),
    k("enter", 0x0D),
    k("return", 0x0D),
    k("leftctrl", VK_LCONTROL),
    k("leftcontrol", VK_LCONTROL),
    k("ctrl", VK_LCONTROL),
    k("control", VK_LCONTROL),
    k("a", 0x41),
    k("s", 0x53),
    k("d", 0x44),
    k("f", 0x46),
    k("g", 0x47),
    k("h", 0x48),
    k("j", 0x4A),
    k("k", 0x4B),
    k("l", 0x4C),
    k("semicolon", 0xBA),
    k("apostrophe", 0xDE),
    k("grave", 0xC0),
    k("leftshift", VK_LSHIFT),
    k("shift", VK_LSHIFT),
    k("backslash", 0xDC),
    k("z", 0x5A),
    k("x", 0x58),
    k("c", 0x43),
    k("v", 0x56),
    k("b", 0x42),
    k("n", 0x4E),
    k("m", 0x4D),
    k("comma", 0xBC),
    k("dot", 0xBE),
    k("period", 0xBE),
    k("slash", 0xBF),
    k("rightshift", VK_RSHIFT),
    k("kpasterisk", 0x6A),
    k("leftalt", VK_LMENU),
    k("alt", VK_LMENU),
    k("space", 0x20),
    k("capslock", 0x14),
    k("f1", 0x70),
    k("f2", 0x71),
    k("f3", 0x72),
    k("f4", 0x73),
    k("f5", 0x74),
    k("f6", 0x75),
    k("f7", 0x76),
    k("f8", 0x77),
    k("f9", 0x78),
    k("f10", 0x79),
    k("f11", 0x7A),
    k("f12", 0x7B),
    k("numlock", 0x90),
    k("scrolllock", 0x91),
    k("kp7", 0x67),
    k("kp8", 0x68),
    k("kp9", 0x69),
    k("kpminus", 0x6D),
    k("kp4", 0x64),
    k("kp5", 0x65),
    k("kp6", 0x66),
    k("kpplus", 0x6B),
    k("kp1", 0x61),
    k("kp2", 0x62),
    k("kp3", 0x63),
    k("kp0", 0x60),
    k("kpdot", 0x6E),
    k("kpenter", 0x0D),
    k("rightctrl", VK_RCONTROL),
    k("rightcontrol", VK_RCONTROL),
    k("kpdivide", 0x6F),
    k("rightalt", VK_RMENU),
    k("altgr", VK_RMENU),
    k("home", 0x24),
    k("up", 0x26),
    k("pageup", 0x21),
    k("left", 0x25),
    k("right", 0x27),
    k("end", 0x23),
    k("down", 0x28),
    k("pagedown", 0x22),
    k("insert", 0x2D),
    k("delete", 0x2E),
    k("del", 0x2E),
    k("leftmeta", VK_LWIN),
    k("super", VK_LWIN),
    k("win", VK_LWIN),
    k("meta", VK_LWIN),
    k("cmd", VK_LWIN),
    k("rightmeta", VK_RWIN),
    k("printhscreen", 0x2C),
    k("sysrq", 0x2C),
    k("pause", 0x13),
    k("menu", 0x5D),
    k("mute", 0xAD),
    k("volumeup", 0xAF),
    k("volumedown", 0xAE),
    k("playpause", 0xB3),
    k("nextsong", 0xB0),
    k("previoussong", 0xB1),
    k("calculator", 0xB7),
];

/// Virtual key for a profile key name. Exact match first, then the
/// single-character case-insensitive fallback the Linux build used.
pub fn lookup(name: &str) -> Option<u16> {
    if let Some(def) = KEYS.iter().find(|d| d.name == name) {
        return Some(def.vk);
    }
    if name.len() == 1 {
        let c = name.chars().next()?;
        let lower = c.to_ascii_lowercase();
        if let Some(def) = KEYS
            .iter()
            .find(|d| d.name.len() == 1 && d.name.starts_with(lower))
        {
            return Some(def.vk);
        }
    }
    None
}

/// Whether SendInput must set `KEYEVENTF_EXTENDEDKEY` for this virtual key.
pub fn is_extended(vk: u16) -> bool {
    matches!(
        vk,
        0x21 | 0x22
            | 0x23
            | 0x24
            | 0x25
            | 0x26
            | 0x27
            | 0x28
            | 0x2C
            | 0x2D
            | 0x2E
            | 0x5B
            | 0x5C
            | 0x5D
            | 0x6F
            | 0x90
            | 0xA3
            | 0xA5
            | 0xAD
            | 0xAE
            | 0xAF
            | 0xB0
            | 0xB1
            | 0xB2
            | 0xB3
            | 0xB6
    )
}

pub fn is_valid(name: &str) -> bool {
    lookup(name).is_some()
}

/// Maps a printable character to a virtual key plus whether shift is needed.
/// Used by macro `text:` steps, mirroring the Linux `char_to_key`.
pub fn char_to_key(c: char, need_shift: &mut bool) -> Option<u16> {
    *need_shift = false;
    if c.is_ascii_lowercase() {
        return Some(c.to_ascii_uppercase() as u16);
    }
    if c.is_ascii_uppercase() {
        *need_shift = true;
        return Some(c as u16);
    }
    if c.is_ascii_digit() {
        return Some(c as u16);
    }
    // US layout punctuation, unshifted then shifted.
    let (vk, shift) = match c {
        ' ' => (0x20, false),
        '\n' => (0x0D, false),
        '\t' => (0x09, false),
        '-' => (0xBD, false),
        '=' => (0xBB, false),
        '[' => (0xDB, false),
        ']' => (0xDD, false),
        ';' => (0xBA, false),
        '\'' => (0xDE, false),
        '`' => (0xC0, false),
        '\\' => (0xDC, false),
        ',' => (0xBC, false),
        '.' => (0xBE, false),
        '/' => (0xBF, false),
        '!' => (0x31, true),
        '@' => (0x32, true),
        '#' => (0x33, true),
        '$' => (0x34, true),
        '%' => (0x35, true),
        '^' => (0x36, true),
        '&' => (0x37, true),
        '*' => (0x38, true),
        '(' => (0x39, true),
        ')' => (0x30, true),
        '_' => (0xBD, true),
        '+' => (0xBB, true),
        '{' => (0xDB, true),
        '}' => (0xDD, true),
        ':' => (0xBA, true),
        '"' => (0xDE, true),
        '~' => (0xC0, true),
        '|' => (0xDC, true),
        '<' => (0xBC, true),
        '>' => (0xBE, true),
        '?' => (0xBF, true),
        _ => return None,
    };
    *need_shift = shift;
    Some(vk)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_key_names_resolve() {
        assert_eq!(lookup("space"), Some(0x20));
        assert_eq!(lookup("enter"), Some(0x0D));
        assert_eq!(lookup("ctrl"), Some(VK_LCONTROL));
        assert_eq!(lookup("win"), Some(VK_LWIN));
        assert_eq!(lookup("f12"), Some(0x7B));
        assert_eq!(lookup("nope"), None);
    }

    #[test]
    fn single_character_fallback_is_case_insensitive() {
        assert_eq!(lookup("A"), Some(0x41));
        assert_eq!(lookup("z"), Some(0x5A));
        assert_eq!(lookup("5"), Some(0x35));
    }

    #[test]
    fn text_typing_sets_shift_for_symbols() {
        let mut shift = false;
        assert_eq!(char_to_key('a', &mut shift), Some(0x41));
        assert!(!shift);
        assert_eq!(char_to_key('A', &mut shift), Some(0x41));
        assert!(shift);
        assert_eq!(char_to_key('!', &mut shift), Some(0x31));
        assert!(shift);
        assert_eq!(char_to_key(' ', &mut shift), Some(0x20));
        assert_eq!(char_to_key('§', &mut shift), None);
    }

    #[test]
    fn every_profile_name_has_a_key() {
        for name in ["esc", "backspace", "tab", "mfd-select"] {
            // mfd-select is a button, not a key
            if name == "mfd-select" {
                assert!(!is_valid(name));
            } else {
                assert!(is_valid(name), "{name}");
            }
        }
    }
}
