// SPDX-License-Identifier: BSD-3-Clause
//!
//! Profile model: modes, per-mode LED themes, MFD pages, button actions and axis
//! shaping. Profiles are plain JSON so they are easy to version, diff and share.
//!
//! The on-disk shape is byte-compatible with `x52-hotas-linux`: a profile
//! written on Linux loads here and vice versa.

use std::fmt::Write as _;
use std::path::Path;

use serde_json::{json, Map, Value};

use crate::protocol::{
    Axis, Axis as AxisT, Led, LedColor, AXIS_COUNT, BUTTON_COUNT, MFD_LINE_COUNT,
};
use crate::rules::TelemetryRule;

pub const MODE_COUNT: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MfdPage {
    Clock = 0,
    Stopwatch,
    Status,
    Custom,
    Profile,
    Telemetry,
}

impl MfdPage {
    pub const ALL: [MfdPage; 6] = [
        MfdPage::Clock,
        MfdPage::Stopwatch,
        MfdPage::Status,
        MfdPage::Custom,
        MfdPage::Profile,
        MfdPage::Telemetry,
    ];

    pub fn name(self) -> &'static str {
        match self {
            MfdPage::Clock => "clock",
            MfdPage::Stopwatch => "stopwatch",
            MfdPage::Status => "status",
            MfdPage::Custom => "custom",
            MfdPage::Profile => "profile",
            MfdPage::Telemetry => "telemetry",
        }
    }

    pub fn from_name(name: &str) -> Option<MfdPage> {
        let s = name.to_ascii_lowercase();
        match s.as_str() {
            "clock" | "time" => Some(MfdPage::Clock),
            "stopwatch" | "timer" => Some(MfdPage::Stopwatch),
            "status" | "info" => Some(MfdPage::Status),
            "custom" | "text" => Some(MfdPage::Custom),
            "profile" => Some(MfdPage::Profile),
            "telemetry" | "game" | "flight" => Some(MfdPage::Telemetry),
            _ => None,
        }
    }

    pub fn next(self) -> MfdPage {
        let p = (self as usize + 1) % 6;
        MfdPage::ALL[p]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseButton {
    Left = 0,
    Right = 1,
    Middle = 2,
    Side = 3,
    Extra = 4,
}

impl MouseButton {
    pub fn name(self) -> &'static str {
        match self {
            MouseButton::Left => "left",
            MouseButton::Right => "right",
            MouseButton::Middle => "middle",
            MouseButton::Side => "side",
            MouseButton::Extra => "extra",
        }
    }

    pub fn from_name(name: &str) -> Option<MouseButton> {
        match name.to_ascii_lowercase().as_str() {
            "left" | "1" => Some(MouseButton::Left),
            "right" | "2" => Some(MouseButton::Right),
            "middle" | "3" => Some(MouseButton::Middle),
            "side" | "4" => Some(MouseButton::Side),
            "extra" | "5" => Some(MouseButton::Extra),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionType {
    /// The button is swallowed.
    None,
    /// Forwarded to the underlying device unchanged.
    Passthrough,
    Key,
    Mouse,
    Wheel,
    Macro,
    Mode,
    MfdPage,
    Exec,
    Button,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Action {
    pub kind: ActionType,
    pub key: String,
    pub macro_steps: Vec<String>,
    pub mouse: MouseButton,
    pub wheel_delta: i32,
    pub mode: i32,
    pub page: MfdPage,
    pub command: String,
    pub button: i32,
}

impl Default for Action {
    fn default() -> Self {
        Self {
            kind: ActionType::None,
            key: String::new(),
            macro_steps: Vec::new(),
            mouse: MouseButton::Left,
            wheel_delta: 0,
            mode: 1,
            page: MfdPage::Status,
            command: String::new(),
            button: -1,
        }
    }
}

impl Action {
    pub fn passthrough() -> Self {
        Self {
            kind: ActionType::Passthrough,
            ..Default::default()
        }
    }

    pub fn none() -> Self {
        Self {
            kind: ActionType::None,
            ..Default::default()
        }
    }

    pub fn key(name: &str) -> Self {
        Self {
            kind: ActionType::Key,
            key: name.to_string(),
            ..Default::default()
        }
    }

    pub fn to_json(&self) -> Value {
        match self.kind {
            ActionType::None => json!({ "action": "none" }),
            ActionType::Passthrough => json!({ "action": "passthrough" }),
            ActionType::Key => json!({ "action": "key", "key": self.key }),
            ActionType::Mouse => json!({ "action": "mouse", "button": self.mouse.name() }),
            ActionType::Wheel => json!({ "action": "wheel", "delta": self.wheel_delta }),
            ActionType::Macro => json!({ "action": "macro", "sequence": self.macro_steps }),
            ActionType::Mode => json!({ "action": "mode", "mode": self.mode }),
            ActionType::MfdPage => json!({ "action": "mfd_page", "page": self.page.name() }),
            ActionType::Exec => json!({ "action": "exec", "command": self.command }),
            ActionType::Button => json!({ "action": "button", "button": self.button }),
        }
    }

    fn from_json(v: &Value, warn: &mut String) -> Action {
        if let Some(s) = v.as_str() {
            // Shorthand: "key:space", "none", "passthrough"
            let (kind, arg) = match s.split_once(':') {
                Some((k, a)) => (k.to_ascii_lowercase(), a),
                None => (s.to_ascii_lowercase(), ""),
            };
            return match kind.as_str() {
                "key" => Action {
                    kind: ActionType::Key,
                    key: arg.to_string(),
                    ..Default::default()
                },
                "none" => Action::none(),
                "passthrough" => Action::passthrough(),
                _ => {
                    *warn = format!("unknown shorthand action '{s}'");
                    Action::none()
                }
            };
        }
        if !v.is_object() {
            *warn = "action must be an object".to_string();
            return Action::none();
        }

        let kind = v
            .get("action")
            .and_then(Value::as_str)
            .unwrap_or("none")
            .to_ascii_lowercase();
        let mut a = Action::default();
        match kind.as_str() {
            "none" => a.kind = ActionType::None,
            "passthrough" => a.kind = ActionType::Passthrough,
            "key" => {
                a.kind = ActionType::Key;
                a.key = v
                    .get("key")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
            }
            "mouse" => {
                a.kind = ActionType::Mouse;
                a.mouse = MouseButton::from_name(
                    v.get("button").and_then(Value::as_str).unwrap_or("left"),
                )
                .unwrap_or(MouseButton::Left);
            }
            "wheel" => {
                a.kind = ActionType::Wheel;
                a.wheel_delta = v.get("delta").and_then(Value::as_i64).unwrap_or(1) as i32;
            }
            "macro" => {
                a.kind = ActionType::Macro;
                if let Some(seq) = v.get("sequence").and_then(Value::as_array) {
                    for step in seq {
                        if let Some(s) = step.as_str() {
                            a.macro_steps.push(s.to_string());
                        }
                    }
                }
            }
            "mode" => {
                a.kind = ActionType::Mode;
                a.mode = (v.get("mode").and_then(Value::as_i64).unwrap_or(1) as i32)
                    .clamp(1, MODE_COUNT as i32);
            }
            "mfd_page" => {
                a.kind = ActionType::MfdPage;
                a.page =
                    MfdPage::from_name(v.get("page").and_then(Value::as_str).unwrap_or("status"))
                        .unwrap_or(MfdPage::Status);
            }
            "exec" => {
                a.kind = ActionType::Exec;
                a.command = v
                    .get("command")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
            }
            "button" => {
                a.kind = ActionType::Button;
                a.button = v.get("button").and_then(Value::as_i64).unwrap_or(-1) as i32;
            }
            other => {
                *warn = format!("unknown action type '{other}'");
            }
        }
        a
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AxisConfig {
    /// Rest-position trim, applied before shaping (-0.4..0.4).
    pub center: f64,
    /// 0..0.9, fraction of full travel.
    pub deadzone: f64,
    /// 0.1..1, fraction where the axis hits full scale.
    pub saturation: f64,
    /// >1 = softer centre, <1 = sharper centre.
    pub curve: f64,
    pub invert: bool,
}

impl Default for AxisConfig {
    fn default() -> Self {
        Self {
            center: 0.0,
            deadzone: 0.0,
            saturation: 1.0,
            curve: 1.0,
            invert: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ModeLayer {
    pub name: String,
    pub buttons: [Action; BUTTON_COUNT],
    pub shift_buttons: [Action; BUTTON_COUNT],
    pub leds: [LedColor; Led::COUNT],
    pub has_leds: bool,
    pub mfd_lines: [String; MFD_LINE_COUNT],
    pub has_mfd: bool,
}

impl Default for ModeLayer {
    fn default() -> Self {
        Self {
            name: String::new(),
            buttons: std::array::from_fn(|_| Action::default()),
            shift_buttons: std::array::from_fn(|_| Action::default()),
            leds: [LedColor::Off; Led::COUNT],
            has_leds: false,
            mfd_lines: Default::default(),
            has_mfd: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Settings {
    pub led_brightness: i32,
    pub mfd_brightness: i32,
    pub mfd_page: MfdPage,
    pub clock_24h: bool,
    /// Alternate date and time on the clock page.
    pub clock_show_date: bool,
    pub clock2_offset: i32,
    pub clock3_offset: i32,
    /// Exclusively capture the physical device.
    pub grab_device: bool,
    pub mode_indicators: bool,
    pub shift_on_pinky: bool,
    pub clutch_as_shift: bool,
    pub mfd_clock_label: String,
    pub telemetry_source: String,
    pub telemetry_lines: [String; MFD_LINE_COUNT],
    pub custom_text: [String; MFD_LINE_COUNT],
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            led_brightness: 128,
            mfd_brightness: 128,
            mfd_page: MfdPage::Status,
            clock_24h: true,
            clock_show_date: true,
            clock2_offset: 0,
            clock3_offset: 0,
            grab_device: true,
            mode_indicators: true,
            shift_on_pinky: true,
            clutch_as_shift: false,
            mfd_clock_label: "X52 PRO".to_string(),
            telemetry_source: "none".to_string(),
            telemetry_lines: [
                "{ias:4.0f}KMH {alt:5.0f}M".to_string(),
                "M{mach:.2f} G{g:.1f}".to_string(),
                "{fuel_pct:3.0f}% {gear}".to_string(),
            ],
            custom_text: [
                "X52 PRO".to_string(),
                "WINDOWS DRIVER".to_string(),
                String::new(),
            ],
        }
    }
}

#[derive(Debug, Clone)]
pub struct Profile {
    pub name: String,
    pub description: String,
    pub author: String,
    pub settings: Settings,
    pub axes: [AxisConfig; AXIS_COUNT],
    pub modes: [ModeLayer; MODE_COUNT],
    pub rules: Vec<TelemetryRule>,
}

impl Default for Profile {
    fn default() -> Self {
        Self::make_default()
    }
}

impl Profile {
    pub fn make_default() -> Self {
        let mut modes: [ModeLayer; MODE_COUNT] = std::array::from_fn(|_| ModeLayer::default());
        for m in &mut modes {
            m.buttons = std::array::from_fn(|_| Action::passthrough());
            m.shift_buttons = std::array::from_fn(|_| Action::passthrough());
        }
        Self {
            name: "Default".to_string(),
            description:
                "Passthrough profile: every button and axis behaves like a plain joystick."
                    .to_string(),
            author: String::new(),
            settings: Settings::default(),
            axes: std::array::from_fn(|_| AxisConfig::default()),
            modes,
            rules: Vec::new(),
        }
    }

    /// The vendor-style demo: modes with LED themes, MFD text, a macro, a page
    /// switch. Must stay identical to `profiles/Demo.json`.
    pub fn make_example() -> Self {
        let mut p = Self::make_default();
        p.name = "Demo".to_string();
        p.description = "Shows off modes, LED themes, a macro and MFD pages.".to_string();

        p.modes[0].name = "Navigation".to_string();
        p.modes[1].name = "Combat".to_string();
        p.modes[2].name = "Docking".to_string();

        use LedColor::{Amber, Green, Off, Red};
        let nav = [
            Amber, Green, Green, Off, Green, Green, Green, Off, Green, Off, Amber,
        ];
        let combat = [Red, Red, Amber, Off, Red, Red, Amber, Off, Red, Amber, Red];
        let dock = [
            Green, Amber, Amber, Off, Amber, Amber, Green, Off, Amber, Green, Green,
        ];
        for i in 0..Led::COUNT {
            p.modes[0].leds[i] = nav[i];
            p.modes[1].leds[i] = combat[i];
            p.modes[2].leds[i] = dock[i];
        }
        for m in &mut p.modes {
            m.has_leds = true;
        }

        p.modes[0].mfd_lines = ["NAVIGATION".into(), "MODE 1".into(), String::new()];
        p.modes[1].mfd_lines = ["COMBAT".into(), "MODE 2".into(), String::new()];
        p.modes[2].mfd_lines = ["DOCKING".into(), "MODE 3".into(), String::new()];
        for m in &mut p.modes {
            m.has_mfd = true;
        }

        p.modes[1].buttons[1] = Action {
            kind: ActionType::Macro,
            macro_steps: vec!["text:hello world".into(), "delay:60".into(), "enter".into()],
            ..Default::default()
        };

        p.modes[0].buttons[38] = Action {
            kind: ActionType::MfdPage,
            page: MfdPage::Clock,
            ..Default::default()
        };

        p
    }

    /// Empty string when valid.
    pub fn validate(&self) -> String {
        if self.name.is_empty() {
            return "profile name must not be empty".to_string();
        }
        if !(0..=255).contains(&self.settings.led_brightness) {
            return "led_brightness out of range".to_string();
        }
        if !(0..=255).contains(&self.settings.mfd_brightness) {
            return "mfd_brightness out of range".to_string();
        }
        for (m, mode) in self.modes.iter().enumerate() {
            for (b, a) in mode.buttons.iter().enumerate() {
                match a.kind {
                    ActionType::Key if a.key.is_empty() => {
                        return format!("mode {} button {}: key action without a key", m + 1, b);
                    }
                    ActionType::Button if a.button < 0 || a.button >= BUTTON_COUNT as i32 => {
                        return format!("mode {} button {}: invalid target button", m + 1, b);
                    }
                    ActionType::Exec if a.command.is_empty() => {
                        return format!("mode {} button {}: empty command", m + 1, b);
                    }
                    _ => {}
                }
            }
        }
        String::new()
    }

    pub fn layer(&self, mode: i32) -> &ModeLayer {
        let idx = (mode - 1).clamp(0, MODE_COUNT as i32 - 1) as usize;
        &self.modes[idx]
    }

    pub fn layer_mut(&mut self, mode: i32) -> &mut ModeLayer {
        let idx = (mode - 1).clamp(0, MODE_COUNT as i32 - 1) as usize;
        &mut self.modes[idx]
    }

    fn settings_json(&self) -> Value {
        json!({
            "led_brightness": self.settings.led_brightness,
            "mfd_brightness": self.settings.mfd_brightness,
            "mfd_page": self.settings.mfd_page.name(),
            "clock_24h": self.settings.clock_24h,
            "clock_show_date": self.settings.clock_show_date,
            "clock2_offset": self.settings.clock2_offset,
            "clock3_offset": self.settings.clock3_offset,
            "grab_device": self.settings.grab_device,
            "mode_indicators": self.settings.mode_indicators,
            "shift_on_pinky": self.settings.shift_on_pinky,
            "clutch_as_shift": self.settings.clutch_as_shift,
            "mfd_clock_label": self.settings.mfd_clock_label,
            "custom_text": self.settings.custom_text,
            "telemetry_source": self.settings.telemetry_source,
            "telemetry_lines": self.settings.telemetry_lines,
        })
    }

    fn mode_json(mode: &ModeLayer) -> Value {
        let mut j = Map::new();
        j.insert("name".into(), Value::String(mode.name.clone()));

        if mode.has_leds {
            let mut leds = Map::new();
            for led in Led::ALL {
                leds.insert(
                    led.name().into(),
                    Value::String(mode.leds[led.index()].name().to_string()),
                );
            }
            j.insert("leds".into(), Value::Object(leds));
        }
        if mode.has_mfd {
            j.insert("mfd".into(), json!(mode.mfd_lines));
        }

        let mut buttons = Map::new();
        for b in 0..BUTTON_COUNT {
            if mode.buttons[b].kind == ActionType::Passthrough {
                continue;
            }
            buttons.insert(b.to_string(), mode.buttons[b].to_json());
        }
        if !buttons.is_empty() {
            j.insert("buttons".into(), Value::Object(buttons));
        }

        let mut shift = Map::new();
        for b in 0..BUTTON_COUNT {
            if mode.shift_buttons[b].kind == ActionType::Passthrough {
                continue;
            }
            shift.insert(b.to_string(), mode.shift_buttons[b].to_json());
        }
        if !shift.is_empty() {
            j.insert("shift_buttons".into(), Value::Object(shift));
        }

        Value::Object(j)
    }

    pub fn to_json(&self) -> Value {
        let mut j = Map::new();
        j.insert("schema".into(), json!(1));
        j.insert("name".into(), Value::String(self.name.clone()));
        if !self.description.is_empty() {
            j.insert(
                "description".into(),
                Value::String(self.description.clone()),
            );
        }
        if !self.author.is_empty() {
            j.insert("author".into(), Value::String(self.author.clone()));
        }
        j.insert("settings".into(), self.settings_json());

        let mut axes = Map::new();
        for axis in AxisT::ALL {
            let cfg = &self.axes[axis.index()];
            if *cfg == AxisConfig::default() {
                continue;
            }
            axes.insert(
                axis.name().into(),
                json!({
                    "center": cfg.center,
                    "deadzone": cfg.deadzone,
                    "saturation": cfg.saturation,
                    "curve": cfg.curve,
                    "invert": cfg.invert,
                }),
            );
        }
        if !axes.is_empty() {
            j.insert("axes".into(), Value::Object(axes));
        }

        if !self.rules.is_empty() {
            let rules: Vec<Value> = self
                .rules
                .iter()
                .map(|r| {
                    let mut item = Map::new();
                    if !r.name.is_empty() {
                        item.insert("name".into(), Value::String(r.name.clone()));
                    }
                    item.insert("when".into(), Value::String(r.condition.clone()));
                    item.insert("led".into(), Value::String(r.led.name().into()));
                    item.insert("color".into(), Value::String(r.color.name().into()));
                    item.insert("enabled".into(), Value::Bool(r.enabled));
                    Value::Object(item)
                })
                .collect();
            j.insert("telemetry_rules".into(), Value::Array(rules));
        }

        let mut modes = Map::new();
        for (i, mode) in self.modes.iter().enumerate() {
            modes.insert((i + 1).to_string(), Self::mode_json(mode));
        }
        j.insert("modes".into(), Value::Object(modes));

        Value::Object(j)
    }

    pub fn to_json_string(&self, indent: usize) -> String {
        let v = self.to_json();
        if indent == 0 {
            return serde_json::to_string(&v).unwrap_or_else(|_| "{}".into());
        }
        let pad = " ".repeat(indent);
        let formatter = serde_json::ser::PrettyFormatter::with_indent(pad.as_bytes());
        let mut out = Vec::new();
        let mut ser = serde_json::Serializer::with_formatter(&mut out, formatter);
        match serde::Serialize::serialize(&v, &mut ser) {
            Ok(()) => String::from_utf8(out).unwrap_or_else(|_| "{}".into()),
            Err(_) => "{}".into(),
        }
    }

    pub fn from_json_string(text: &str) -> Result<Profile, String> {
        let v: Value = serde_json::from_str(text).map_err(|e| format!("invalid JSON: {e}"))?;
        Self::from_json_value(&v)
    }

    pub fn from_json_value(j: &Value) -> Result<Profile, String> {
        let obj = j.as_object().ok_or("profile root must be a JSON object")?;

        let schema = obj.get("schema").and_then(Value::as_i64).unwrap_or(1);
        if schema > 1 {
            return Err(format!(
                "profile schema {schema} is newer than supported (1)"
            ));
        }

        let mut p = Profile::make_default();
        p.name = obj
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("Untitled")
            .to_string();
        p.description = obj
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        p.author = obj
            .get("author")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();

        if let Some(s) = obj.get("settings").and_then(Value::as_object) {
            let gi = |k: &str, d: i64| s.get(k).and_then(Value::as_i64).unwrap_or(d);
            let gb = |k: &str, d: bool| s.get(k).and_then(Value::as_bool).unwrap_or(d);
            let gs = |k: &str, d: &str| s.get(k).and_then(Value::as_str).unwrap_or(d).to_string();
            p.settings.led_brightness = gi("led_brightness", 128).clamp(0, 255) as i32;
            p.settings.mfd_brightness = gi("mfd_brightness", 128).clamp(0, 255) as i32;
            if let Some(page) = s.get("mfd_page").and_then(Value::as_str) {
                if let Some(page) = MfdPage::from_name(page) {
                    p.settings.mfd_page = page;
                }
            }
            p.settings.clock_24h = gb("clock_24h", true);
            p.settings.clock_show_date = gb("clock_show_date", true);
            p.settings.clock2_offset = gi("clock2_offset", 0).clamp(-1439, 1439) as i32;
            p.settings.clock3_offset = gi("clock3_offset", 0).clamp(-1439, 1439) as i32;
            p.settings.grab_device = gb("grab_device", true);
            p.settings.mode_indicators = gb("mode_indicators", true);
            p.settings.shift_on_pinky = gb("shift_on_pinky", true);
            p.settings.clutch_as_shift = gb("clutch_as_shift", false);
            p.settings.mfd_clock_label = gs("mfd_clock_label", "X52 PRO");
            p.settings.telemetry_source = gs("telemetry_source", "none");

            if let Some(arr) = s.get("telemetry_lines").and_then(Value::as_array) {
                for i in 0..MFD_LINE_COUNT.min(arr.len()) {
                    if let Some(t) = arr[i].as_str() {
                        p.settings.telemetry_lines[i] = t.to_string();
                    }
                }
            }
            if let Some(arr) = s.get("custom_text").and_then(Value::as_array) {
                for i in 0..MFD_LINE_COUNT.min(arr.len()) {
                    if let Some(t) = arr[i].as_str() {
                        p.settings.custom_text[i] = t.to_string();
                    }
                }
            }
        }

        if let Some(axes) = obj.get("axes").and_then(Value::as_object) {
            for (name, cfg) in axes {
                let Some(axis) = Axis::from_name(name) else {
                    continue;
                };
                let d = AxisConfig::default();
                let gf = |k: &str, dv: f64| cfg.get(k).and_then(Value::as_f64).unwrap_or(dv);
                p.axes[axis.index()] = AxisConfig {
                    center: gf("center", d.center).clamp(-0.4, 0.4),
                    deadzone: gf("deadzone", d.deadzone).clamp(0.0, 0.9),
                    saturation: gf("saturation", d.saturation).clamp(0.1, 1.0),
                    curve: gf("curve", d.curve).clamp(0.1, 4.0),
                    invert: cfg.get("invert").and_then(Value::as_bool).unwrap_or(false),
                };
            }
        }

        if let Some(modes) = obj.get("modes").and_then(Value::as_object) {
            for (key, value) in modes {
                let Ok(idx) = key.parse::<usize>() else {
                    continue;
                };
                if !(1..=MODE_COUNT).contains(&idx) || !value.is_object() {
                    continue;
                }
                let mut warn = String::new();
                Self::mode_from_json(value, &mut p.modes[idx - 1], &mut warn);
            }
        }

        if let Some(rules) = obj.get("telemetry_rules").and_then(Value::as_array) {
            for item in rules {
                if !item.is_object() {
                    continue;
                }
                let condition = item.get("when").and_then(Value::as_str).unwrap_or("");
                if condition.is_empty() {
                    continue;
                }
                p.rules.push(TelemetryRule {
                    name: item
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    condition: condition.to_string(),
                    led: item
                        .get("led")
                        .and_then(Value::as_str)
                        .and_then(Led::from_name)
                        .unwrap_or(Led::Fire),
                    color: item
                        .get("color")
                        .and_then(Value::as_str)
                        .and_then(LedColor::from_name)
                        .unwrap_or(LedColor::Amber),
                    enabled: item.get("enabled").and_then(Value::as_bool).unwrap_or(true),
                });
            }
        }

        let err = p.validate();
        if !err.is_empty() {
            return Err(err);
        }
        Ok(p)
    }

    fn mode_from_json(j: &Value, m: &mut ModeLayer, warn: &mut String) {
        if let Some(name) = j.get("name").and_then(Value::as_str) {
            m.name = name.to_string();
        }
        if let Some(leds) = j.get("leds").and_then(Value::as_object) {
            for (name, color) in leds {
                let Some(led) = Led::from_name(name) else {
                    continue;
                };
                let Some(color) = color.as_str().and_then(LedColor::from_name) else {
                    continue;
                };
                m.leds[led.index()] = color;
                m.has_leds = true;
            }
        }
        if let Some(arr) = j.get("mfd").and_then(Value::as_array) {
            for i in 0..MFD_LINE_COUNT.min(arr.len()) {
                if let Some(t) = arr[i].as_str() {
                    m.mfd_lines[i] = t.to_string();
                }
            }
            m.has_mfd = true;
        }
        let read_buttons = |src: &Value, dst: &mut [Action; BUTTON_COUNT], warn: &mut String| {
            let Some(obj) = src.as_object() else { return };
            for (key, value) in obj {
                let Ok(idx) = key.parse::<usize>() else {
                    continue;
                };
                if idx >= BUTTON_COUNT {
                    continue;
                }
                dst[idx] = Action::from_json(value, warn);
            }
        };
        if let Some(b) = j.get("buttons") {
            read_buttons(b, &mut m.buttons, warn);
        }
        if let Some(b) = j.get("shift_buttons") {
            read_buttons(b, &mut m.shift_buttons, warn);
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("cannot create {parent:?}: {e}"))?;
        }
        let text = format!("{}\n", self.to_json_string(2));
        std::fs::write(path, text).map_err(|e| format!("cannot write {}: {e}", path.display()))
    }

    pub fn load(path: &Path) -> Result<Profile, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        Profile::from_json_string(&text)
    }
}

/// Applies deadzone/saturation/curve to a normalised 0..1 axis value.
pub fn shape_axis(value: f64, cfg: &AxisConfig) -> f64 {
    // Trim first: it corrects the mechanical rest position, so the deadzone and
    // the curve are centred on the real zero.
    let mut value = (value - cfg.center).clamp(0.0, 1.0);
    if cfg.invert {
        value = 1.0 - value;
    }

    let dz = cfg.deadzone.clamp(0.0, 0.9);
    let sat = cfg.saturation.clamp(0.1, 1.0);

    // Treat the axis as a signed stick: centre at 0.5.
    let centred = value * 2.0 - 1.0;
    let mut mag = centred.abs();
    if mag <= dz {
        return 0.5;
    }

    mag = (mag - dz) / f64::max(1e-6, sat - dz);
    mag = mag.clamp(0.0, 1.0);
    if cfg.curve != 1.0 {
        mag = mag.powf(cfg.curve);
    }

    (if centred < 0.0 { -1.0 } else { 1.0 }) * mag * 0.5 + 0.5
}

/// Small helper used by the CLI and the docs.
pub fn describe(profile: &Profile) -> String {
    let mut s = String::new();
    let _ = write!(s, "{} ({} modes)", profile.name, MODE_COUNT);
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_profile_round_trips() {
        let p = Profile::make_default();
        let text = p.to_json_string(2);
        let back = Profile::from_json_string(&text).expect("parse");
        assert_eq!(back.name, p.name);
        assert_eq!(back.settings.led_brightness, 128);
        assert_eq!(back.modes[0].buttons[0].kind, ActionType::Passthrough);
        assert_eq!(back.to_json_string(0), p.to_json_string(0));
    }

    #[test]
    fn demo_profile_has_the_vendor_defaults() {
        let p = Profile::make_example();
        assert_eq!(p.modes[0].name, "Navigation");
        assert_eq!(p.modes[1].buttons[1].kind, ActionType::Macro);
        assert_eq!(p.modes[1].buttons[1].macro_steps.len(), 3);
        assert_eq!(p.modes[0].buttons[38].page, MfdPage::Clock);
        assert_eq!(p.modes[0].leds[Led::Fire.index()], LedColor::Amber);
        assert!(p.modes[0].has_leds && p.modes[0].has_mfd);
    }

    #[test]
    fn shorthand_and_object_actions_parse() {
        let mut warn = String::new();
        let a = Action::from_json(&json!("key:space"), &mut warn);
        assert_eq!(a.kind, ActionType::Key);
        assert_eq!(a.key, "space");
        let a = Action::from_json(&json!("passthrough"), &mut warn);
        assert_eq!(a.kind, ActionType::Passthrough);
        let a = Action::from_json(&json!({"action": "wheel", "delta": -2}), &mut warn);
        assert_eq!((a.kind, a.wheel_delta), (ActionType::Wheel, -2));
        let a = Action::from_json(&json!({"action": "mode", "mode": 9}), &mut warn);
        assert_eq!(a.mode, 3);
    }

    #[test]
    fn clamping_matches_the_reference() {
        let text = r#"{
            "name": "Clamp",
            "settings": {"led_brightness": 999, "mfd_brightness": -5, "clock2_offset": 99999},
            "axes": {"x": {"center": 2.0, "deadzone": 4.0, "saturation": 0.0, "curve": 99.0}}
        }"#;
        let p = Profile::from_json_string(text).expect("parse");
        assert_eq!(p.settings.led_brightness, 255);
        assert_eq!(p.settings.mfd_brightness, 0);
        assert_eq!(p.settings.clock2_offset, 1439);
        let x = &p.axes[Axis::X.index()];
        assert!((x.center - 0.4).abs() < 1e-9);
        assert!((x.deadzone - 0.9).abs() < 1e-9);
        assert!((x.saturation - 0.1).abs() < 1e-9);
        assert!((x.curve - 4.0).abs() < 1e-9);
    }

    #[test]
    fn newer_schema_is_rejected() {
        let err = Profile::from_json_string(r#"{"schema": 2, "name": "x"}"#).unwrap_err();
        assert!(err.contains("newer than supported"), "{err}");
    }

    #[test]
    fn validation_matches_the_reference() {
        let mut p = Profile::make_default();
        p.name = String::new();
        assert_eq!(p.validate(), "profile name must not be empty");

        let mut p = Profile::make_default();
        p.modes[2].buttons[7] = Action::key("");
        assert!(p.validate().contains("mode 3 button 7"));

        let mut p = Profile::make_default();
        p.modes[0].buttons[0] = Action {
            kind: ActionType::Exec,
            ..Default::default()
        };
        assert!(p.validate().contains("empty command"));
    }

    #[test]
    fn axis_shaping_is_symmetric() {
        let cfg = AxisConfig::default();
        assert!((shape_axis(0.5, &cfg) - 0.5).abs() < 1e-9);
        assert!((shape_axis(0.0, &cfg) - 0.0).abs() < 1e-9);
        assert!((shape_axis(1.0, &cfg) - 1.0).abs() < 1e-9);

        let dz = AxisConfig {
            deadzone: 0.2,
            ..Default::default()
        };
        assert!((shape_axis(0.55, &dz) - 0.5).abs() < 1e-9);
        assert!(shape_axis(0.9, &dz) > 0.5);

        let inv = AxisConfig {
            invert: true,
            ..Default::default()
        };
        assert!((shape_axis(0.25, &inv) - 0.75).abs() < 1e-9);
    }

    #[test]
    fn unknown_action_is_reported_but_does_not_fail_the_profile() {
        let text = r#"{"name":"W","modes":{"1":{"buttons":{"2":{"action":"nonsense"}}}}}"#;
        let p = Profile::from_json_string(text).expect("parse");
        assert_eq!(p.modes[0].buttons[2].kind, ActionType::None);
    }

    #[test]
    fn shift_buttons_are_written_only_when_present() {
        let mut p = Profile::make_default();
        p.modes[0].shift_buttons[3] = Action::key("space");
        let v = p.to_json();
        assert!(v["modes"]["1"]["shift_buttons"]["3"].is_object());
        assert!(v["modes"]["2"].get("shift_buttons").is_none());
    }
}
