// SPDX-License-Identifier: BSD-3-Clause
//!
//! Mode / profile engine. Pure logic: it consumes input states, resolves the
//! action bound to each button for the active mode and shift layer, and pushes
//! the result to an [`OutputSink`].
//!
//! On Windows the production sink does not inject input itself (the service runs
//! in Session 0, where `SendInput` is a no-op); it serialises the events to the
//! session agent, which performs the injection. Tests use a recorder.

use crate::input::InputState;
use crate::keymap;
use crate::mfd;
use crate::profile::{Action, ActionType, AxisConfig, MfdPage, MouseButton, Profile, MODE_COUNT};
use crate::protocol::{Axis, Button, Led, LedColor, AXIS_COUNT, BUTTON_COUNT, MFD_LINE_COUNT};

pub trait OutputSink {
    fn key(&mut self, vk: u16, pressed: bool);
    fn mouse_button(&mut self, button: MouseButton, pressed: bool);
    fn wheel(&mut self, delta: i32);
    fn axis(&mut self, index: usize, value: i32);
    fn button(&mut self, index: usize, pressed: bool);
    fn hat(&mut self, direction: i32);
    fn thumb(&mut self, _x: i32, _y: i32) {}
    fn sync(&mut self) {}
    fn exec(&mut self, _command: &str) {}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MacroKind {
    Tap,
    Down,
    Up,
    Text,
    Delay,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MacroStep {
    pub kind: MacroKind,
    /// Virtual keys, modifiers first.
    pub keys: Vec<u16>,
    pub text: String,
    pub delay_ms: i32,
}

pub struct Macro;

impl Macro {
    pub fn parse(steps: &[String]) -> Result<Vec<MacroStep>, String> {
        let mut out = Vec::new();
        for raw in steps {
            let step = raw.trim();
            if step.is_empty() {
                continue;
            }
            let (prefix, arg) = match step.split_once(':') {
                Some((p, a)) => (p.to_ascii_lowercase(), a),
                None => (String::new(), ""),
            };

            if prefix == "delay" || prefix == "wait" {
                let ms = arg.trim().parse::<i32>().unwrap_or(0).max(0);
                out.push(MacroStep {
                    kind: MacroKind::Delay,
                    keys: Vec::new(),
                    text: String::new(),
                    delay_ms: ms,
                });
                continue;
            }
            if prefix == "text" {
                out.push(MacroStep {
                    kind: MacroKind::Text,
                    keys: Vec::new(),
                    text: arg.to_string(),
                    delay_ms: 0,
                });
                continue;
            }
            if matches!(prefix.as_str(), "down" | "up" | "key" | "tap") {
                let name = arg.trim();
                let vk = keymap::lookup(name)
                    .ok_or_else(|| format!("unknown key '{name}' in macro step '{step}'"))?;
                let kind = match prefix.as_str() {
                    "down" => MacroKind::Down,
                    "up" => MacroKind::Up,
                    _ => MacroKind::Tap,
                };
                out.push(MacroStep {
                    kind,
                    keys: vec![vk],
                    text: String::new(),
                    delay_ms: 0,
                });
                continue;
            }

            // "ctrl+shift+t" chord
            let mut keys = Vec::new();
            for part in step.split('+') {
                let name = part.trim();
                if name.is_empty() {
                    continue;
                }
                let vk = keymap::lookup(name)
                    .ok_or_else(|| format!("unknown key '{name}' in macro step '{step}'"))?;
                keys.push(vk);
            }
            if keys.is_empty() {
                return Err("empty macro step".to_string());
            }
            out.push(MacroStep {
                kind: MacroKind::Tap,
                keys,
                text: String::new(),
                delay_ms: 0,
            });
        }
        Ok(out)
    }

    /// Expands a step list into key events relative to `now_us`.
    pub fn schedule(steps: &[MacroStep], now_us: u64, out: &mut Vec<(u64, u16, bool)>) {
        let mut t = now_us;
        for step in steps {
            match step.kind {
                MacroKind::Delay => {
                    t += step.delay_ms as u64 * 1000;
                }
                MacroKind::Text => {
                    for c in step.text.chars() {
                        let mut need_shift = false;
                        let Some(vk) = keymap::char_to_key(c, &mut need_shift) else {
                            t += 20_000;
                            continue;
                        };
                        if need_shift {
                            out.push((t, keymap::VK_LSHIFT, true));
                        }
                        out.push((t + 2_000, vk, true));
                        out.push((t + 12_000, vk, false));
                        if need_shift {
                            out.push((t + 14_000, keymap::VK_LSHIFT, false));
                        }
                        t += 22_000;
                    }
                }
                MacroKind::Down => {
                    for vk in &step.keys {
                        out.push((t, *vk, true));
                    }
                }
                MacroKind::Up => {
                    for vk in &step.keys {
                        out.push((t, *vk, false));
                    }
                }
                MacroKind::Tap => {
                    for vk in &step.keys {
                        out.push((t, *vk, true));
                    }
                    for vk in step.keys.iter().rev() {
                        out.push((t + 15_000, *vk, false));
                    }
                    t += 20_000;
                }
            }
        }
    }
}

/// Formats microseconds as `MM:SS.cc`.
pub fn format_stopwatch(us: u64) -> String {
    let cs = us / 10_000;
    let minutes = cs / 6000;
    let seconds = (cs / 100) % 60;
    let hundredths = cs % 100;
    format!("{minutes:02}:{seconds:02}.{hundredths:02}")
}

/// Whether the profile binds this button, which disables the hardwired MFD
/// behaviour.
fn bound(engine: &Engine, b: Button) -> bool {
    let layer = engine.profile.layer(engine.mode);
    let a = if engine.shift {
        &layer.shift_buttons[b.index()]
    } else {
        &layer.buttons[b.index()]
    };
    a.kind != ActionType::Passthrough
}

fn edge(engine: &Engine, cur: &InputState, b: Button) -> i32 {
    let now = cur.buttons[b.index()];
    let before = engine.last_buttons[b.index()];
    if now == before {
        0
    } else if now {
        1
    } else {
        -1
    }
}

pub struct Engine {
    sink: Option<Box<dyn OutputSink>>,
    pub profile: Profile,
    mode: i32,
    shift: bool,
    page: MfdPage,

    scheduled: Vec<(u64, u16, bool)>,
    held_keys: Vec<u16>,

    sw_running: bool,
    sw_started_us: u64,
    sw_accum_us: u64,

    last_buttons: [bool; BUTTON_COUNT],
    last_axis: [i32; AXIS_COUNT],
    last_hat: i32,
    last_thumb_x: i32,
    last_thumb_y: i32,
    now_us: u64,
}

impl Engine {
    pub fn new(sink: Option<Box<dyn OutputSink>>) -> Self {
        Self {
            sink,
            profile: Profile::make_default(),
            mode: 1,
            shift: false,
            page: MfdPage::Status,
            scheduled: Vec::new(),
            held_keys: Vec::new(),
            sw_running: false,
            sw_started_us: 0,
            sw_accum_us: 0,
            last_buttons: [false; BUTTON_COUNT],
            last_axis: [-1; AXIS_COUNT],
            last_hat: -1,
            last_thumb_x: -1,
            last_thumb_y: -1,
            now_us: 0,
        }
    }

    pub fn set_sink(&mut self, sink: Option<Box<dyn OutputSink>>) {
        self.sink = sink;
    }

    pub fn set_profile(&mut self, p: Profile) {
        // Release anything a running macro may have left down.
        let held = std::mem::take(&mut self.held_keys);
        if let Some(sink) = self.sink.as_mut() {
            for code in &held {
                sink.key(*code, false);
            }
            sink.sync();
        }
        self.scheduled.clear();

        self.page = p.settings.mfd_page;
        self.profile = p;
        self.last_axis = [-1; AXIS_COUNT];
        self.last_hat = -1;
        self.last_thumb_x = -1;
        self.last_thumb_y = -1;
        self.mode = self.mode.clamp(1, MODE_COUNT as i32);
        self.shift = false;
        self.last_buttons = [false; BUTTON_COUNT];
    }

    pub fn mode(&self) -> i32 {
        self.mode
    }

    pub fn set_mode(&mut self, mode: i32) {
        self.mode = mode.clamp(1, MODE_COUNT as i32);
    }

    pub fn shift_active(&self) -> bool {
        self.shift
    }

    pub fn set_shift(&mut self, on: bool) {
        self.shift = on;
    }

    pub fn page(&self) -> MfdPage {
        self.page
    }

    pub fn set_page(&mut self, page: MfdPage) {
        self.page = page;
    }

    pub fn next_page(&mut self) {
        self.page = self.page.next();
    }

    pub fn set_custom_text(&mut self, text: [String; MFD_LINE_COUNT]) {
        self.profile.settings.custom_text = text;
    }

    pub fn set_now(&mut self, now_us: u64) {
        self.now_us = now_us;
    }

    pub fn now(&self) -> u64 {
        self.now_us
    }

    pub fn current_leds(&self) -> Option<[LedColor; Led::COUNT]> {
        let layer = self.profile.layer(self.mode);
        if !layer.has_leds {
            return None;
        }
        Some(layer.leds)
    }

    pub fn stopwatch_start(&mut self, now_us: u64) {
        if self.sw_running {
            return;
        }
        self.sw_running = true;
        self.sw_started_us = now_us;
    }

    pub fn stopwatch_stop(&mut self, now_us: u64) {
        if !self.sw_running {
            return;
        }
        self.sw_accum_us += now_us.saturating_sub(self.sw_started_us);
        self.sw_running = false;
    }

    pub fn stopwatch_reset(&mut self) {
        self.sw_running = false;
        self.sw_accum_us = 0;
        self.sw_started_us = 0;
    }

    pub fn stopwatch_running(&self) -> bool {
        self.sw_running
    }

    pub fn stopwatch_elapsed_us(&self, now_us: u64) -> u64 {
        self.sw_accum_us
            + if self.sw_running {
                now_us.saturating_sub(self.sw_started_us)
            } else {
                0
            }
    }

    fn start_macro(&mut self, a: &Action) {
        let Ok(steps) = Macro::parse(&a.macro_steps) else {
            return;
        };
        let mut base = self.now_us;
        if let Some(last) = self.scheduled.last() {
            if last.0 > base {
                base = last.0;
            }
        }
        let mut events = Vec::new();
        Macro::schedule(&steps, base, &mut events);
        self.scheduled.extend(events);
        self.scheduled.sort_by_key(|e| e.0);
    }

    fn dispatch(&mut self, a: &Action, pressed: bool) {
        match a.kind {
            ActionType::None | ActionType::Passthrough | ActionType::Macro => {}
            ActionType::Key => {
                let vk = keymap::lookup(&a.key);
                if let (Some(vk), Some(sink)) = (vk, self.sink.as_mut()) {
                    sink.key(vk, pressed);
                    sink.sync();
                }
            }
            ActionType::Mouse => {
                if let Some(sink) = self.sink.as_mut() {
                    sink.mouse_button(a.mouse, pressed);
                    sink.sync();
                }
            }
            ActionType::Wheel => {
                if pressed {
                    if let Some(sink) = self.sink.as_mut() {
                        sink.wheel(a.wheel_delta);
                        sink.sync();
                    }
                }
            }
            ActionType::Mode => {
                if pressed {
                    self.mode = a.mode.clamp(1, MODE_COUNT as i32);
                }
            }
            ActionType::MfdPage => {
                if pressed {
                    self.page = a.page;
                }
            }
            ActionType::Exec => {
                if pressed {
                    if let Some(sink) = self.sink.as_mut() {
                        sink.exec(&a.command);
                    }
                }
            }
            ActionType::Button => {
                if (0..BUTTON_COUNT as i32).contains(&a.button) {
                    if let Some(sink) = self.sink.as_mut() {
                        sink.button(a.button as usize, pressed);
                    }
                }
            }
        }
    }

    /// Feeds a new input state. `prev` is unused by the reference algorithm
    /// (edges come from the internal button snapshot) but kept so call sites read
    /// the same as the Linux code.
    pub fn process(&mut self, cur: &InputState, _prev: &InputState) {
        // --- shift sources -------------------------------------------------
        let mut shift_src = false;
        if self.profile.settings.shift_on_pinky && cur.button(Button::Shift) {
            shift_src = true;
        }
        if self.profile.settings.clutch_as_shift && cur.button(Button::Clutch) {
            shift_src = true;
        }
        self.shift = shift_src;

        // --- mode buttons --------------------------------------------------
        for m in 0..MODE_COUNT {
            let b = Button::Mode1 as usize + m;
            let now = cur.buttons[b];
            let before = self.last_buttons[b];
            if now && !before {
                self.mode = (m + 1) as i32;
            }
        }

        // --- hardwired MFD controls (unless the profile binds them) --------
        if !bound(self, Button::MfdSelect) && edge(self, cur, Button::MfdSelect) == 1 {
            self.next_page();
        }
        if !bound(self, Button::Function) && edge(self, cur, Button::Function) == 1 {
            self.page = if self.page == MfdPage::Clock {
                MfdPage::Stopwatch
            } else {
                MfdPage::Clock
            };
        }
        if !bound(self, Button::StartStop) && edge(self, cur, Button::StartStop) == 1 {
            if self.sw_running {
                self.stopwatch_stop(self.now_us);
            } else {
                self.stopwatch_start(self.now_us);
            }
        }
        if !bound(self, Button::Reset) && edge(self, cur, Button::Reset) == 1 {
            self.stopwatch_reset();
        }

        // --- everything else ----------------------------------------------
        let clutch_shift = self.profile.settings.clutch_as_shift;
        for i in 0..BUTTON_COUNT {
            let button = Button::ALL[i];
            if matches!(
                button,
                Button::Mode1 | Button::Mode2 | Button::Mode3 | Button::Shift
            ) {
                self.last_buttons[i] = cur.buttons[i];
                continue;
            }
            if button == Button::Clutch && clutch_shift {
                self.last_buttons[i] = cur.buttons[i];
                continue;
            }

            let now = cur.buttons[i];
            let before = self.last_buttons[i];
            self.last_buttons[i] = now;
            if now == before {
                continue;
            }

            let mut action = {
                let layer = self.profile.layer(self.mode);
                if self.shift {
                    layer.shift_buttons[i].clone()
                } else {
                    layer.buttons[i].clone()
                }
            };
            if self.shift && action.kind == ActionType::Passthrough {
                // Unset shift bindings fall through to the base layer, so users
                // only describe what actually differs.
                action = self.profile.layer(self.mode).buttons[i].clone();
            }

            if action.kind == ActionType::Passthrough {
                if let Some(sink) = self.sink.as_mut() {
                    sink.button(i, now);
                }
            } else if action.kind == ActionType::Macro {
                if now {
                    self.start_macro(&action);
                }
            } else {
                self.dispatch(&action, now);
            }
        }

        self.apply_axis(cur);
        self.apply_hat(cur);
        self.apply_thumb(cur);
    }

    fn apply_axis(&mut self, st: &InputState) {
        let mut events: Vec<(usize, i32)> = Vec::with_capacity(AXIS_COUNT);
        for axis in Axis::ALL {
            let i = axis.index();
            let raw = st.axis[i];
            let max = axis.raw_max();
            let cfg: &AxisConfig = &self.profile.axes[i];
            let mut value = raw;
            if cfg.center != 0.0
                || cfg.deadzone > 0.0
                || cfg.saturation < 1.0
                || cfg.invert
                || cfg.curve != 1.0
            {
                let norm = raw as f64 / max as f64;
                let shaped = crate::profile::shape_axis(norm, cfg);
                value = (shaped * max as f64 + 0.5) as i32;
            }
            // Only push real changes: this is the hot path.
            if value == self.last_axis[i] {
                continue;
            }
            self.last_axis[i] = value;
            events.push((i, value));
        }
        if let Some(sink) = self.sink.as_mut() {
            for (i, v) in events {
                sink.axis(i, v);
            }
        }
    }

    fn apply_hat(&mut self, st: &InputState) {
        if st.hat == self.last_hat {
            return;
        }
        self.last_hat = st.hat;
        if let Some(sink) = self.sink.as_mut() {
            sink.hat(st.hat);
        }
    }

    /// The 4-bit ministick has no axis of its own, so it is forwarded as a
    /// second hat: centre 6..10, else -1/0/1 per axis.
    fn apply_thumb(&mut self, st: &InputState) {
        if st.thumb_x == self.last_thumb_x && st.thumb_y == self.last_thumb_y {
            return;
        }
        self.last_thumb_x = st.thumb_x;
        self.last_thumb_y = st.thumb_y;
        let axis = |v: i32| {
            if v <= 6 {
                -1
            } else if v >= 10 {
                1
            } else {
                0
            }
        };
        let (x, y) = (axis(st.thumb_x), axis(st.thumb_y));
        if let Some(sink) = self.sink.as_mut() {
            sink.thumb(x, y);
        }
    }

    pub fn tick(&mut self, now_us: u64) {
        if self.scheduled.is_empty() {
            return;
        }
        let mut split = 0;
        while split < self.scheduled.len() && self.scheduled[split].0 <= now_us {
            split += 1;
        }
        if split == 0 {
            return;
        }
        let due: Vec<(u64, u16, bool)> = self.scheduled.drain(0..split).collect();

        if let Some(sink) = self.sink.as_mut() {
            for (_, vk, pressed) in &due {
                sink.key(*vk, *pressed);
            }
            sink.sync();
        }
        for (_, vk, pressed) in &due {
            if *pressed {
                self.held_keys.push(*vk);
            } else {
                self.held_keys.retain(|k| k != vk);
            }
        }
    }

    /// Renders the three MFD lines for the current page (pure).
    pub fn render_mfd(&self) -> [String; MFD_LINE_COUNT] {
        let layer = self.profile.layer(self.mode);
        let mode_tag = || {
            let name = if layer.name.is_empty() {
                "MODE"
            } else {
                layer.name.as_str()
            };
            format!("M{} {}", self.mode, name)
        };

        let mut lines: [String; MFD_LINE_COUNT] = Default::default();
        match self.page {
            MfdPage::Clock => {
                use chrono::{Datelike, Local, Timelike};
                let now = Local::now();
                lines[0] = self.profile.settings.mfd_clock_label.clone();
                lines[1] = format!(
                    "TIME {:02}:{:02}:{:02}",
                    now.hour(),
                    now.minute(),
                    now.second()
                );
                lines[2] = format!("DATE {:04}-{:02}-{:02}", now.year(), now.month(), now.day());
            }
            MfdPage::Stopwatch => {
                lines[0] = "STOPWATCH".to_string();
                lines[1] = format_stopwatch(self.stopwatch_elapsed_us(self.now_us));
                lines[2] = if self.sw_running {
                    "RUNNING"
                } else {
                    "STOPPED"
                }
                .to_string();
            }
            MfdPage::Status => {
                if layer.has_mfd {
                    lines[0] = layer.mfd_lines[0].clone();
                    lines[1] = layer.mfd_lines[1].clone();
                    lines[2] = if layer.mfd_lines[2].is_empty() {
                        mode_tag()
                    } else {
                        layer.mfd_lines[2].clone()
                    };
                } else {
                    lines[0] = self.profile.name.clone();
                    lines[1] = mode_tag();
                    lines[2] = if self.shift {
                        "SHIFT LAYER"
                    } else {
                        "SHIFT OFF"
                    }
                    .to_string();
                }
            }
            MfdPage::Custom => {
                lines = self.profile.settings.custom_text.clone();
            }
            MfdPage::Telemetry => {
                // The daemon replaces these with the live template rendering.
                lines[0] = "GAME".to_string();
                lines[1] = "NO TELEMETRY".to_string();
                lines[2] = String::new();
            }
            MfdPage::Profile => {
                lines[0] = self.profile.name.clone();
                lines[1] = mode_tag();
                lines[2] = if self.profile.description.is_empty() {
                    "X52 PRO WINDOWS".to_string()
                } else {
                    self.profile.description.clone()
                };
            }
        }

        let mut out: [String; MFD_LINE_COUNT] = Default::default();
        for (i, line) in lines.iter().enumerate() {
            out[i] = mfd::sanitize(line, crate::protocol::MFD_LINE_WIDTH)
                .trim_end()
                .to_string();
        }
        out
    }
}

/// Records every sink call so tests can assert the exact event stream.
#[derive(Default, Debug)]
pub struct RecordingSink {
    pub keys: Vec<(u16, bool)>,
    pub mouse: Vec<(MouseButton, bool)>,
    pub wheels: Vec<i32>,
    pub axes: Vec<(usize, i32)>,
    pub buttons: Vec<(usize, bool)>,
    pub hats: Vec<i32>,
    pub thumbs: Vec<(i32, i32)>,
    pub execs: Vec<String>,
    pub syncs: usize,
}

impl RecordingSink {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn clear(&mut self) {
        *self = Self::default();
    }
    pub fn has_key(&self, vk: u16, pressed: bool) -> bool {
        self.keys.iter().any(|(k, p)| *k == vk && *p == pressed)
    }
    pub fn has_button(&self, index: usize, pressed: bool) -> bool {
        self.buttons
            .iter()
            .any(|(b, p)| *b == index && *p == pressed)
    }
}

impl OutputSink for RecordingSink {
    fn key(&mut self, vk: u16, pressed: bool) {
        self.keys.push((vk, pressed));
    }
    fn mouse_button(&mut self, button: MouseButton, pressed: bool) {
        self.mouse.push((button, pressed));
    }
    fn wheel(&mut self, delta: i32) {
        self.wheels.push(delta);
    }
    fn axis(&mut self, index: usize, value: i32) {
        self.axes.push((index, value));
    }
    fn button(&mut self, index: usize, pressed: bool) {
        self.buttons.push((index, pressed));
    }
    fn hat(&mut self, direction: i32) {
        self.hats.push(direction);
    }
    fn thumb(&mut self, x: i32, y: i32) {
        self.thumbs.push((x, y));
    }
    fn sync(&mut self) {
        self.syncs += 1;
    }
    fn exec(&mut self, command: &str) {
        self.execs.push(command.to_string());
    }
}

/// Shared recorder, so a test can hold a handle while the engine owns the sink.
#[derive(Clone, Default)]
pub struct SharedSink(pub std::sync::Arc<std::sync::Mutex<RecordingSink>>);

impl SharedSink {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn with<R>(&self, f: impl FnOnce(&RecordingSink) -> R) -> R {
        let g = self.0.lock().unwrap();
        f(&g)
    }
    pub fn with_mut<R>(&self, f: impl FnOnce(&mut RecordingSink) -> R) -> R {
        let mut g = self.0.lock().unwrap();
        f(&mut g)
    }
}

impl OutputSink for SharedSink {
    fn key(&mut self, vk: u16, pressed: bool) {
        self.0.lock().unwrap().key(vk, pressed);
    }
    fn mouse_button(&mut self, button: MouseButton, pressed: bool) {
        self.0.lock().unwrap().mouse_button(button, pressed);
    }
    fn wheel(&mut self, delta: i32) {
        self.0.lock().unwrap().wheel(delta);
    }
    fn axis(&mut self, index: usize, value: i32) {
        self.0.lock().unwrap().axis(index, value);
    }
    fn button(&mut self, index: usize, pressed: bool) {
        self.0.lock().unwrap().button(index, pressed);
    }
    fn hat(&mut self, direction: i32) {
        self.0.lock().unwrap().hat(direction);
    }
    fn thumb(&mut self, x: i32, y: i32) {
        self.0.lock().unwrap().thumb(x, y);
    }
    fn sync(&mut self) {
        self.0.lock().unwrap().sync();
    }
    fn exec(&mut self, command: &str) {
        self.0.lock().unwrap().exec(command);
    }
}

#[cfg(test)]
mod tests {
    //! Ports of `tests/test_engine.cpp`.

    use super::*;
    use crate::profile::AxisConfig;

    fn with_buttons(buttons: &[Button]) -> InputState {
        let mut st = InputState::default();
        for b in buttons {
            st.buttons[b.index()] = true;
        }
        st
    }

    fn engine() -> (Engine, SharedSink) {
        let sink = SharedSink::new();
        let mut e = Engine::new(Some(Box::new(sink.clone())));
        e.set_profile(Profile::make_default());
        (e, sink)
    }

    #[test]
    fn passthrough_forwards_buttons() {
        let (mut e, sink) = engine();
        let empty = InputState::default();
        let down = with_buttons(&[Button::A]);
        e.process(&down, &empty);
        assert!(sink.with(|s| s.has_button(2, true)));

        e.process(&empty, &down);
        assert!(sink.with(|s| s.has_button(2, false)));
    }

    #[test]
    fn key_action_emits_keycode() {
        let (mut e, sink) = engine();
        let mut p = Profile::make_default();
        p.modes[0].buttons[1] = Action::key("space");
        e.set_profile(p);

        let empty = InputState::default();
        let fire = with_buttons(&[Button::Fire]);
        e.process(&fire, &empty);
        assert!(sink.with(|s| s.has_key(0x20, true)));
        e.process(&empty, &fire);
        assert!(sink.with(|s| s.has_key(0x20, false)));
    }

    #[test]
    fn none_action_swallows_the_button() {
        let (mut e, sink) = engine();
        let mut p = Profile::make_default();
        p.modes[0].buttons[4] = Action::none();
        e.set_profile(p);
        e.process(&with_buttons(&[Button::C]), &InputState::default());
        assert!(sink.with(|s| s.buttons.is_empty()));
    }

    #[test]
    fn mode_button_switches_mode() {
        let (mut e, _sink) = engine();
        assert_eq!(e.mode(), 1);
        e.process(&with_buttons(&[Button::Mode2]), &InputState::default());
        assert_eq!(e.mode(), 2);
        e.process(&with_buttons(&[Button::Mode3]), &InputState::default());
        assert_eq!(e.mode(), 3);
    }

    #[test]
    fn mode_uses_its_own_layer() {
        let (mut e, sink) = engine();
        let mut p = Profile::make_default();
        p.modes[1].buttons[2] = Action::key("b");
        e.set_profile(p);
        let empty = InputState::default();

        e.process(&with_buttons(&[Button::A]), &empty);
        assert_eq!(sink.with(|s| s.buttons.len()), 1);

        e.process(&with_buttons(&[Button::Mode2]), &empty);
        sink.with_mut(|s| s.clear());
        e.process(&with_buttons(&[Button::Mode2, Button::A]), &empty);
        assert!(sink.with(|s| s.has_key(0x42, true)));
    }

    #[test]
    fn shift_layer_overrides() {
        let (mut e, sink) = engine();
        let mut p = Profile::make_default();
        p.modes[0].shift_buttons[2] = Action::key("enter");
        e.set_profile(p);

        let empty = InputState::default();
        let shift = with_buttons(&[Button::Shift]);
        e.process(&shift, &empty);
        assert!(e.shift_active());
        e.process(&with_buttons(&[Button::Shift, Button::A]), &shift);
        assert!(sink.with(|s| s.has_key(0x0D, true)));
    }

    #[test]
    fn unbound_shift_falls_back_to_base() {
        let (mut e, sink) = engine();
        let mut p = Profile::make_default();
        p.modes[0].buttons[3] = Action::key("f1");
        e.set_profile(p);

        let empty = InputState::default();
        let shift = with_buttons(&[Button::Shift]);
        e.process(&shift, &empty);
        e.process(&with_buttons(&[Button::Shift, Button::B]), &shift);
        assert!(sink.with(|s| s.has_key(0x70, true)));
    }

    #[test]
    fn wheel_mouse_and_exec_actions() {
        let (mut e, sink) = engine();
        let mut p = Profile::make_default();
        p.modes[0].buttons[6] = Action {
            kind: ActionType::Wheel,
            wheel_delta: -1,
            ..Default::default()
        };
        p.modes[0].buttons[7] = Action {
            kind: ActionType::Exec,
            command: "true".into(),
            ..Default::default()
        };
        p.modes[0].buttons[2] = Action {
            kind: ActionType::Mouse,
            mouse: MouseButton::Right,
            ..Default::default()
        };
        e.set_profile(p);

        e.process(
            &with_buttons(&[Button::D, Button::E, Button::A]),
            &InputState::default(),
        );
        sink.with(|s| {
            assert_eq!(s.wheels, vec![-1]);
            assert_eq!(s.execs, vec!["true".to_string()]);
            assert_eq!(s.mouse.len(), 1);
            assert_eq!(s.mouse[0].0, MouseButton::Right);
        });
    }

    #[test]
    fn axes_are_forwarded() {
        let (mut e, sink) = engine();
        let mut st = InputState::default();
        st.axis[Axis::X.index()] = 512;
        st.axis[Axis::Throttle.index()] = 200;
        e.process(&st, &InputState::default());
        sink.with(|s| {
            assert!(s.axes.len() >= AXIS_COUNT);
            assert_eq!(s.axes[0], (0, 512));
            assert_eq!(s.axes[3], (3, 200));
        });
    }

    #[test]
    fn axis_deadzone_snaps_to_centre() {
        let (mut e, sink) = engine();
        let mut p = Profile::make_default();
        p.axes[Axis::X.index()].deadzone = 0.2;
        e.set_profile(p);
        let mut st = InputState::default();
        st.axis[0] = 530;
        e.process(&st, &InputState::default());
        assert_eq!(sink.with(|s| s.axes[0].1), 512);
    }

    #[test]
    fn axis_centre_trim_is_applied() {
        let (mut e, sink) = engine();
        let mut p = Profile::make_default();
        p.axes[Axis::X.index()] = AxisConfig {
            center: 0.05,
            ..Default::default()
        };
        e.set_profile(p);
        let mut st = InputState::default();
        st.axis[0] = 562; // 0.5494 - 0.05 -> ~511
        e.process(&st, &InputState::default());
        assert!((sink.with(|s| s.axes[0].1) - 511).abs() <= 1);
    }

    #[test]
    fn mfd_controls_cycle_pages() {
        let (mut e, _s) = engine();
        assert_eq!(e.page(), MfdPage::Status);
        let empty = InputState::default();
        e.process(&with_buttons(&[Button::MfdSelect]), &empty);
        assert_eq!(e.page(), MfdPage::Custom);
        e.process(&empty, &with_buttons(&[Button::MfdSelect]));
    }

    #[test]
    fn bound_mfd_button_disables_hardwired_behaviour() {
        let (mut e, _s) = engine();
        let mut p = Profile::make_default();
        p.modes[0].buttons[38] = Action::none();
        e.set_profile(p);
        e.process(&with_buttons(&[Button::MfdSelect]), &InputState::default());
        assert_eq!(e.page(), MfdPage::Status);
    }

    #[test]
    fn function_key_toggles_clock_and_stopwatch() {
        let (mut e, _s) = engine();
        let empty = InputState::default();
        e.process(&with_buttons(&[Button::Function]), &empty);
        assert_eq!(e.page(), MfdPage::Clock);
        e.process(&empty, &with_buttons(&[Button::Function]));
        e.process(&with_buttons(&[Button::Function]), &empty);
        assert_eq!(e.page(), MfdPage::Stopwatch);
    }

    #[test]
    fn stopwatch_counts_and_resets() {
        let (mut e, _s) = engine();
        e.set_now(1_000_000);
        e.stopwatch_start(1_000_000);
        assert!(e.stopwatch_running());
        assert_eq!(e.stopwatch_elapsed_us(2_500_000), 1_500_000);
        e.stopwatch_stop(2_500_000);
        assert!(!e.stopwatch_running());
        assert_eq!(e.stopwatch_elapsed_us(9_000_000), 1_500_000);
        e.stopwatch_reset();
        assert_eq!(e.stopwatch_elapsed_us(9_000_000), 0);
    }

    #[test]
    fn stopwatch_hardware_buttons_drive_it() {
        let (mut e, _s) = engine();
        let empty = InputState::default();
        e.set_now(5_000_000);
        e.process(&with_buttons(&[Button::StartStop]), &empty);
        assert!(e.stopwatch_running());
        e.process(&empty, &with_buttons(&[Button::StartStop]));
        e.process(&with_buttons(&[Button::StartStop]), &empty);
        assert!(!e.stopwatch_running());
        e.process(&empty, &with_buttons(&[Button::StartStop]));
        e.process(&with_buttons(&[Button::Reset]), &empty);
        assert_eq!(e.stopwatch_elapsed_us(9_000_000), 0);
    }

    #[test]
    fn stopwatch_format() {
        assert_eq!(format_stopwatch(0), "00:00.00");
        assert_eq!(format_stopwatch(61_500_000), "01:01.50");
    }

    #[test]
    fn renders_status_page() {
        let (mut e, _s) = engine();
        let mut p = Profile::make_default();
        p.name = "TESTPROFILE".into();
        p.modes[0].name = "NAV".into();
        e.set_profile(p);
        let lines = e.render_mfd();
        assert_eq!(lines[0], "TESTPROFILE");
        assert_eq!(lines[1], "M1 NAV");
        assert_eq!(lines[2], "SHIFT OFF");
    }

    #[test]
    fn renders_custom_and_sanitises() {
        let (mut e, _s) = engine();
        let mut p = Profile::make_default();
        p.settings.custom_text = [
            "ciao mondo".into(),
            "àèìòù".into(),
            "0123456789abcdefgh".into(),
        ];
        e.set_profile(p);
        e.set_page(MfdPage::Custom);
        let lines = e.render_mfd();
        assert_eq!(lines[0], "CIAO MONDO");
        assert_eq!(lines[1], "AEIOU");
        assert_eq!(lines[2], "0123456789ABCDEF");
    }

    #[test]
    fn renders_per_mode_mfd() {
        let (mut e, _s) = engine();
        let mut p = Profile::make_default();
        p.modes[1].has_mfd = true;
        p.modes[1].mfd_lines = ["COMBAT".into(), "WEAPONS HOT".into(), String::new()];
        e.set_profile(p);
        e.set_mode(2);
        let lines = e.render_mfd();
        assert_eq!(lines[0], "COMBAT");
        assert_eq!(lines[1], "WEAPONS HOT");
        assert_eq!(lines[2], "M2 MODE");
    }

    #[test]
    fn macro_runs_and_releases() {
        let (mut e, sink) = engine();
        let mut p = Profile::make_default();
        p.modes[0].buttons[1] = Action {
            kind: ActionType::Macro,
            macro_steps: vec!["ctrl+c".into()],
            ..Default::default()
        };
        e.set_profile(p);

        e.set_now(1000);
        e.process(&with_buttons(&[Button::Fire]), &InputState::default());
        assert!(sink.with(|s| s.keys.is_empty()));

        e.tick(1000);
        assert!(sink.with(|s| s.has_key(keymap::VK_LCONTROL, true)));
        assert!(sink.with(|s| s.has_key(0x43, true)));

        e.tick(20_000);
        assert!(sink.with(|s| s.has_key(0x43, false)));
        assert!(sink.with(|s| s.has_key(keymap::VK_LCONTROL, false)));
    }

    #[test]
    fn macro_parse_rejects_unknown_keys() {
        assert!(Macro::parse(&["ctrl+notakey".to_string()]).is_err());
        let steps = Macro::parse(&[
            "delay:50".to_string(),
            "text:hi".to_string(),
            "down:a".to_string(),
            "up:a".to_string(),
        ])
        .unwrap();
        assert_eq!(steps.len(), 4);
    }

    #[test]
    fn macro_text_types_shifted_characters() {
        let steps = Macro::parse(&["text:A".to_string()]).unwrap();
        let mut events = Vec::new();
        Macro::schedule(&steps, 0, &mut events);
        assert!(events
            .iter()
            .any(|(_, vk, down)| *vk == keymap::VK_LSHIFT && *down));
        assert!(events.iter().any(|(_, vk, down)| *vk == 0x41 && *down));
    }

    #[test]
    fn led_theme_follows_mode() {
        let mut e = Engine::new(None);
        e.set_profile(Profile::make_example());
        let colors = e.current_leds().unwrap();
        assert_eq!(colors[Led::T1.index()], LedColor::Green);
        e.set_mode(2);
        let colors = e.current_leds().unwrap();
        assert_eq!(colors[Led::T1.index()], LedColor::Red);

        let mut p = Profile::make_default();
        p.modes[0].has_leds = false;
        e.set_profile(p);
        assert!(e.current_leds().is_none());
    }

    #[test]
    fn forwards_hat_and_ministick() {
        let (mut e, sink) = engine();
        let mut st = InputState::default();
        st.hat = 3;
        st.thumb_x = 0;
        st.thumb_y = 15;
        e.process(&st, &InputState::default());
        sink.with(|s| {
            assert_eq!(s.hats.last(), Some(&3));
            assert_eq!(s.thumbs.last(), Some(&(-1, 1)));
        });

        let mut centre = st;
        centre.thumb_x = 8;
        centre.thumb_y = 8;
        e.process(&centre, &st);
        sink.with(|s| assert_eq!(s.thumbs.last(), Some(&(0, 0))));
    }

    #[test]
    fn clutch_as_shift_uses_the_clutch_button() {
        let (mut e, _s) = engine();
        let mut p = Profile::make_default();
        p.settings.clutch_as_shift = true;
        e.set_profile(p);
        e.process(&with_buttons(&[Button::Clutch]), &InputState::default());
        assert!(e.shift_active());
    }
}
