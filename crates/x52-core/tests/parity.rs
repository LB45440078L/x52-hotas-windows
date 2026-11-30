// SPDX-License-Identifier: BSD-3-Clause
//!
//! Cross-compatibility with the Linux reference implementation.
//!
//! `fixtures/linux/` holds the profiles shipped by `x52-hotas-linux` verbatim.
//! They must load, validate, survive a save/load round trip unchanged in
//! meaning, and serialise deterministically.

use std::path::{Path, PathBuf};

use x52_core::profile::{ActionType, MfdPage, Profile};
use x52_core::protocol::{Axis, Button, Led, LedColor};

fn fixture_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/linux")
}

fn repo_profiles() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../profiles")
}

#[test]
fn linux_default_profile_loads() {
    let p = Profile::load(&fixture_dir().join("Default.json")).expect("load Default.json");
    assert_eq!(p.name, "Default");
    assert_eq!(p.settings.led_brightness, 128);
    assert_eq!(p.settings.mfd_brightness, 128);
    assert_eq!(p.settings.mfd_page, MfdPage::Status);
    assert!(p.settings.clock_24h);
    assert!(p.settings.grab_device);
    assert_eq!(p.settings.custom_text[0], "X52 PRO");
    // Default is passthrough everywhere.
    for mode in &p.modes {
        for b in &mode.buttons {
            assert_eq!(b.kind, ActionType::Passthrough);
        }
    }
}

#[test]
fn linux_demo_profile_loads_every_feature() {
    let p = Profile::load(&fixture_dir().join("Demo.json")).expect("load Demo.json");
    assert_eq!(p.name, "Demo");
    assert_eq!(p.modes.len(), 3);
    assert_eq!(p.modes[0].name, "Navigation");
    assert_eq!(p.modes[1].name, "Combat");
    assert_eq!(p.modes[2].name, "Docking");

    // LED themes.
    assert!(p.modes[0].has_leds);
    assert_eq!(p.modes[0].leds[Led::Fire.index()], LedColor::Amber);
    assert_eq!(p.modes[1].leds[Led::Fire.index()], LedColor::Red);
    assert_eq!(p.modes[2].leds[Led::T1.index()], LedColor::Amber);

    // Per-mode MFD text.
    assert!(p.modes[0].has_mfd);
    assert_eq!(p.modes[0].mfd_lines[0], "NAVIGATION");
    assert_eq!(p.modes[1].mfd_lines[0], "COMBAT");

    // Macro on FIRE in mode 2.
    let fire = &p.modes[1].buttons[Button::Fire.index()];
    assert_eq!(fire.kind, ActionType::Macro);
    assert_eq!(
        fire.macro_steps,
        vec!["text:hello world", "delay:60", "enter"]
    );

    // MFD page switch on MFD SELECT in mode 1.
    let select = &p.modes[0].buttons[Button::MfdSelect.index()];
    assert_eq!(select.kind, ActionType::MfdPage);
    assert_eq!(select.page, MfdPage::Clock);
}

#[test]
fn linux_profiles_round_trip_without_losing_meaning() {
    for name in ["Default.json", "Demo.json"] {
        let path = fixture_dir().join(name);
        let original = Profile::load(&path).expect("load");
        let text = original.to_json_string(2);
        let reparsed = Profile::from_json_string(&text).expect("reparse");
        assert_eq!(
            reparsed.to_json_string(2),
            text,
            "{name} is not stable across a save/load round trip"
        );
        assert_eq!(reparsed.name, original.name);
        assert_eq!(reparsed.modes.len(), original.modes.len());
        for (a, b) in reparsed.modes.iter().zip(original.modes.iter()) {
            assert_eq!(a.name, b.name);
            assert_eq!(a.has_leds, b.has_leds);
            assert_eq!(a.has_mfd, b.has_mfd);
            assert_eq!(a.mfd_lines, b.mfd_lines);
            assert_eq!(a.leds, b.leds);
        }
    }
}

#[test]
fn language_specific_strings_are_preserved_not_rewritten() {
    // A Linux profile says "LINUX DRIVER"; loading and saving must not change
    // it, or switching between the two builds would mutate user profiles.
    let p = Profile::load(&fixture_dir().join("Default.json")).expect("load");
    assert_eq!(p.settings.custom_text[1], "LINUX DRIVER");
    let text = p.to_json_string(2);
    assert!(text.contains("LINUX DRIVER"));
}

#[test]
fn shipped_profiles_match_the_built_in_defaults() {
    for (file, builtin) in [
        ("Default.json", Profile::make_default()),
        ("Demo.json", Profile::make_example()),
    ] {
        let path = repo_profiles().join(file);
        let shipped = Profile::load(&path).unwrap_or_else(|e| panic!("{file}: {e}"));
        assert_eq!(
            shipped.to_json_string(0),
            builtin.to_json_string(0),
            "{file} has drifted from the built-in profile"
        );
    }
}

#[test]
fn axes_and_rules_survive_the_round_trip() {
    let text = r#"{
        "schema": 1,
        "name": "Rules",
        "axes": {"x": {"center": 0.02, "deadzone": 0.05, "saturation": 0.95, "curve": 1.4, "invert": true}},
        "telemetry_rules": [
            {"name": "gear up", "when": "gear < 0.05", "led": "t3", "color": "red", "enabled": true},
            {"when": "g > 7", "led": "fire", "color": "amber"}
        ]
    }"#;
    let p = Profile::from_json_string(text).expect("parse");
    assert_eq!(p.rules.len(), 2);
    assert_eq!(p.rules[0].led, Led::T3);
    assert_eq!(p.rules[0].color, LedColor::Red);
    assert_eq!(p.rules[1].name, "");
    let x = &p.axes[Axis::X.index()];
    assert!(x.invert);
    assert!((x.curve - 1.4).abs() < 1e-9);

    let back = Profile::from_json_string(&p.to_json_string(2)).expect("reparse");
    assert_eq!(back.rules, p.rules);
    assert_eq!(back.axes[Axis::X.index()], p.axes[Axis::X.index()]);
}
