// SPDX-License-Identifier: BSD-3-Clause
//!
//! The service loop: owns the hardware, runs the mode engine, drives the MFD and
//! LEDs, and serves the IPC API.
//!
//! Timing mirrors the Linux daemon: 2 Hz MFD refresh, 5 s clock re-program, 5 Hz
//! state push, input frames capped at 250 Hz, 2 s reconnect backoff, 200 ms LED
//! rule evaluation and a 1.2 s quiet period before persisting a change.

use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use x52_core::clock::{Clock, ClockFormat};
use x52_core::diagnostics::{classify_centre, Check, DriftMonitor};
use x52_core::engine::{Engine, OutputSink};
use x52_core::input::InputState;
use x52_core::ipc::{
    self, ActionEvent, DeviceState, DriftAxis, DriftState, InputFrame, ServerEvent, SinkState,
    State, StopwatchState,
};
use x52_core::leds::Leds;
use x52_core::mfd::Mfd;
use x52_core::paths;
use x52_core::profile::{MfdPage, MouseButton, Profile};
use x52_core::protocol::{Axis, Button, Led, LedColor, BUTTON_COUNT};
use x52_core::rules::evaluate_rules;
use x52_core::settings::AppSettings;
use x52_core::telemetry::{
    format_telemetry_line, make_source, TelemetrySample, TelemetrySourceKind,
};
use x52_core::transport::{DeviceError, DeviceInfo, Transport};

use crate::device::{self, DeviceMsg};
use crate::pipe::{ClientFlags, Incoming, Server};

const TICK: Duration = Duration::from_millis(8);
const MFD_REFRESH_US: u64 = 500_000;
const STATE_PUSH_US: u64 = 200_000;
const INPUT_PUSH_US: u64 = 4_000;
const RULES_US: u64 = 200_000;
const CLOCK_US: u64 = 5_000_000;
const PROFILES_US: u64 = 10_000_000;
const QUIET_SAVE_US: u64 = 1_200_000;

use x52_core::vjoy::{JoystickPosition, VJoy};

/// Forwards engine events to the session agent. The service never injects
/// input: Session 0 has no interactive desktop.
struct ChannelSink {
    tx: Sender<ActionEvent>,
    /// Re-emit pad events (only when a virtual pad owns the device).
    forward_pad: bool,
    /// Virtual joystick, opened on first use. Stays `None` until something
    /// actually needs it, so the plain HIDAPI path never depends on vJoy.
    pad: Option<PadMirror>,
}

/// Keeps the virtual pad in step with the stick.
struct PadMirror {
    dev: VJoy,
    pos: JoystickPosition,
}

impl PadMirror {
    fn new() -> Result<Self, String> {
        let dev = VJoy::open(1)?;
        let mut pos = JoystickPosition::default();
        pos.b_device = 1;
        Ok(Self { dev, pos })
    }

    /// vJoy's axis range is 0..32767. The stick's X, Y and twist are 10 bit; the
    /// throttle, rotaries and slider are 8 bit.
    fn scale(index: usize, value: i32) -> i32 {
        let max = if index < 3 { 1023 } else { 255 };
        (value.clamp(0, max) * 32767 / max).clamp(0, 32767)
    }

    fn axis(&mut self, index: usize, value: i32) {
        let scaled = Self::scale(index, value);
        // Mapped onto the axes this vJoy device actually enables. Verified by
        // read-back: X, Y, Z, Rx, Ry, Rz, Slider and Dial store; Wheel, Throttle,
        // Rudder, Aileron and the V* axes are disabled and read back as zero.
        match index {
            0 => self.pos.w_axis_x = scaled,
            1 => self.pos.w_axis_y = scaled,
            2 => self.pos.w_axis_z_rot = scaled, // twist
            3 => self.pos.w_axis_z = scaled,     // throttle
            4 => self.pos.w_axis_x_rot = scaled,
            5 => self.pos.w_axis_y_rot = scaled,
            6 => self.pos.w_slider = scaled,
            _ => {}
        }
        self.flush();
    }

    fn button(&mut self, index: usize, pressed: bool) {
        if pressed {
            self.pos.set_button(index);
        } else {
            self.pos.clear_button(index);
        }
        self.flush();
    }

    fn hat(&mut self, direction: i32) {
        // vJoy encodes a hat as 0 = centred, 1..8 clockwise from north, which is
        // exactly the engine's convention, so no translation is needed.
        self.pos.b_hats = direction.clamp(0, 8) as u32;
        self.flush();
    }

    fn thumb(&mut self, x: i32, _y: i32) {
        let x = x.clamp(0, 15);
        // The ministick goes to Dial: it is the eighth enabled axis. Its Y half
        // has no free axis on the default device (Wheel is disabled), so it stays
        // in the panel only until the device is reconfigured in vJoyConf.
        self.pos.w_dial = x * 32767 / 15;
        self.flush();
    }

    fn flush(&mut self) {
        if let Err(e) = self.dev.update(&self.pos) {
            log::warn!("vJoy update failed: {e}");
        }
    }
}

impl ChannelSink {
    fn pad(&mut self) -> Option<&mut PadMirror> {
        if !self.forward_pad {
            return None;
        }
        if self.pad.is_none() {
            match PadMirror::new() {
                Ok(pad) => {
                    log::info!("virtual pad open: {}", pad.dev.path);
                    self.pad = Some(pad);
                }
                Err(e) => {
                    // Fall back to not mirroring rather than spamming a failure
                    // for every axis the stick moves.
                    log::warn!("virtual joystick unavailable: {e}");
                    self.forward_pad = false;
                    return None;
                }
            }
        }
        self.pad.as_mut()
    }
}

impl OutputSink for ChannelSink {
    fn key(&mut self, vk: u16, pressed: bool) {
        let _ = self.tx.send(ActionEvent::Key { vk, pressed });
    }
    fn mouse_button(&mut self, button: MouseButton, pressed: bool) {
        let _ = self.tx.send(ActionEvent::Mouse {
            button: button as u8,
            pressed,
        });
    }
    fn wheel(&mut self, delta: i32) {
        let _ = self.tx.send(ActionEvent::Wheel { delta });
    }
    fn axis(&mut self, index: usize, value: i32) {
        if let Some(pad) = self.pad() {
            pad.axis(index, value);
        }
        if self.forward_pad {
            let _ = self.tx.send(ActionEvent::Axis {
                index: index as u8,
                value,
            });
        }
    }
    fn button(&mut self, index: usize, pressed: bool) {
        if let Some(pad) = self.pad() {
            pad.button(index, pressed);
        }
        if self.forward_pad {
            let _ = self.tx.send(ActionEvent::PadButton {
                index: index as u8,
                pressed,
            });
        }
    }
    fn hat(&mut self, direction: i32) {
        if let Some(pad) = self.pad() {
            pad.hat(direction);
        }
        if self.forward_pad {
            let _ = self.tx.send(ActionEvent::Hat {
                direction: direction as i8,
            });
        }
    }
    fn thumb(&mut self, x: i32, y: i32) {
        if let Some(pad) = self.pad() {
            pad.thumb(x, y);
        }
        if self.forward_pad {
            let _ = self.tx.send(ActionEvent::Thumb {
                x: x as i8,
                y: y as i8,
            });
        }
    }
    fn exec(&mut self, command: &str) {
        let _ = self.tx.send(ActionEvent::Exec {
            command: command.to_string(),
        });
    }
}

struct Timers {
    mfd: u64,
    clock: u64,
    push: u64,
    rules: u64,
    profiles: u64,
}

impl Default for Timers {
    fn default() -> Self {
        Self {
            mfd: 0,
            clock: 0,
            push: 0,
            rules: 0,
            profiles: 0,
        }
    }
}

pub struct Daemon {
    stop: Arc<AtomicBool>,
    started: Instant,

    server: Server,
    engine: Engine,
    mfd: Mfd,
    leds: Leds,
    clock: Clock,
    transport: Option<Box<dyn Transport>>,

    profile_name: String,
    dirty_profile: bool,
    settings: AppSettings,
    dirty_settings: bool,
    last_change_us: u64,

    connected: bool,
    output_available: bool,
    last_error: String,
    device: DeviceState,
    grabbed: bool,

    state: InputState,
    prev: InputState,
    drift: DriftMonitor,
    button_since: [u64; BUTTON_COUNT],

    telemetry: Arc<Mutex<TelemetrySample>>,
    tele_kind: TelemetrySourceKind,
    forced_leds: BTreeMap<Led, LedColor>,

    cached_profiles: Vec<String>,
    timers: Timers,
    frame_ring: VecDeque<u64>,

    device_rx: Receiver<DeviceMsg>,
    action_tx: Sender<ActionEvent>,
    action_rx: Receiver<ActionEvent>,
    last_mode: i32,
    last_page: MfdPage,
    last_shift: bool,
    last_input_push_us: u64,
    input_dirty: bool,
    _reader: std::thread::JoinHandle<()>,
}

impl Daemon {
    pub fn new(stop: Arc<AtomicBool>) -> Result<Self, String> {
        let settings = AppSettings::load().unwrap_or_default();

        let server = Server::bind(stop.clone())?;
        let (action_tx, action_rx) = mpsc::channel();
        let (device_tx, device_rx) = mpsc::channel();
        let reader = device::spawn_reader(stop.clone(), device_tx);

        let mut engine = Engine::new(Some(Box::new(ChannelSink {
            tx: action_tx.clone(),
            forward_pad: settings.virtual_joystick,
            pad: None,
        })));

        // Restore the last session: settings say which profile and mode were
        // active when the service last stopped.
        let mut initial = None;
        if !settings.last_profile.is_empty() {
            initial = Profile::load(&paths::profile_path_for(&settings.last_profile)).ok();
        }
        if initial.is_none() {
            initial = Profile::load(&paths::profile_path_for("Default")).ok();
        }
        let initial = initial.unwrap_or_else(Profile::make_example);
        let profile_name = initial.name.clone();

        engine.set_profile(initial);
        engine.set_mode(settings.last_mode);

        let telemetry = Arc::new(Mutex::new(TelemetrySample::default()));

        let mut daemon = Self {
            stop,
            started: Instant::now(),
            server,
            engine,
            mfd: Mfd::new(),
            leds: Leds::new(),
            clock: Clock::new(),
            transport: None,
            profile_name,
            dirty_profile: false,
            settings,
            dirty_settings: false,
            last_change_us: 0,
            connected: false,
            output_available: false,
            last_error: "connecting".to_string(),
            device: DeviceState::default(),
            grabbed: false,
            state: InputState::default(),
            prev: InputState::default(),
            drift: DriftMonitor::new(),
            button_since: [0; BUTTON_COUNT],
            telemetry,
            tele_kind: TelemetrySourceKind::None,
            forced_leds: BTreeMap::new(),
            cached_profiles: Vec::new(),
            timers: Timers::default(),
            frame_ring: VecDeque::with_capacity(512),
            device_rx,
            action_tx,
            action_rx,
            last_mode: 1,
            last_page: MfdPage::Status,
            last_shift: false,
            last_input_push_us: 0,
            input_dirty: false,
            _reader: reader,
        };

        // Apply the restored page (a profile may name a different one).
        let page = daemon.settings.last_page.clone();
        if let Some(p) = MfdPage::from_name(&page) {
            daemon.engine.set_page(p);
        }
        daemon.last_mode = daemon.engine.mode();
        daemon.last_page = daemon.engine.page();
        daemon.cached_profiles = paths::list_profiles();
        daemon.sync_clock();
        daemon
            .settings
            .last_profile
            .clone_from(&daemon.profile_name);
        daemon.start_telemetry_thread();
        Ok(daemon)
    }

    fn now_us(&self) -> u64 {
        self.started.elapsed().as_micros() as u64
    }

    fn start_telemetry_thread(&self) {
        let telemetry = self.telemetry.clone();
        let stop = self.stop.clone();
        let mut kind = self.tele_kind;
        let mut source = make_source(kind);
        std::thread::Builder::new()
            .name("x52-telemetry".into())
            .spawn(move || loop {
                if stop.load(Ordering::SeqCst) {
                    return;
                }
                let snapshot_kind = *TELEMETRY_KIND.lock().unwrap();
                if snapshot_kind != kind {
                    kind = snapshot_kind;
                    source = make_source(kind);
                    let mut t = telemetry.lock().unwrap();
                    *t = TelemetrySample {
                        source: kind.name().to_string(),
                        ..Default::default()
                    };
                }
                if let Some(src) = source.as_mut() {
                    let result = src.poll();
                    let mut t = telemetry.lock().unwrap();
                    match result {
                        Ok(values) => {
                            t.valid = true;
                            t.connected = true;
                            t.error.clear();
                            t.values = values;
                        }
                        Err(e) => {
                            t.valid = false;
                            t.connected = false;
                            t.error = e;
                        }
                    }
                }
                std::thread::sleep(Duration::from_millis(200));
            })
            .ok();
    }

    // -----------------------------------------------------------------------
    // Device lifecycle
    // -----------------------------------------------------------------------

    fn on_connected(
        &mut self,
        info: DeviceInfo,
        winusb: Option<Arc<x52_core::winusb::WinUsbDevice>>,
    ) {
        log::info!("device connected: {} {}", info.manufacturer, info.product);
        self.connected = true;
        self.last_error.clear();

        let (transport, output, note) = match winusb {
            Some(handle) => {
                self.transport = Some(Box::new(x52_core::transport::WinUsbTransport::new(handle)));
                (
                    "winusb",
                    true,
                    "Vendor channel active: MFD, LEDs and clock are driven directly.".to_string(),
                )
            }
            None => {
                self.transport = None;
                (
                    "hidapi",
                    false,
                    "The retail firmware exposes only an input report, so HIDAPI can \
                     read the stick but cannot reach the LED/MFD control channel. \
                     See docs/HARDWARE-MODE.md."
                        .to_string(),
                )
            }
        };
        self.output_available = output;
        // WinUSB owns the device exclusively; HIDAPI mode never grabs.
        self.grabbed = output;
        self.device = DeviceState {
            transport: transport.to_string(),
            output_available: output,
            vendor_id: format!("{:04x}", x52_core::protocol::VENDOR_ID),
            product_id: format!("{:04x}", x52_core::protocol::PRODUCT_ID),
            product: if info.product.is_empty() {
                "X52 Professional H.O.T.A.S.".to_string()
            } else {
                info.product
            },
            manufacturer: info.manufacturer,
            serial: info.serial,
            path: info.path,
            note,
        };
        // Without a control channel, model state still has to start clean.
        self.mfd.mark_all_dirty();
        self.leds.mark_all_dirty();
        self.clock.mark_dirty();
        self.sync_clock();
        self.apply_mode();
        self.apply_leds();
        self.timers.mfd = 0;
        self.broadcast_notice("info", "device connected");
    }

    fn on_disconnected(&mut self, reason: String) {
        if !self.connected {
            self.last_error = reason;
            return;
        }
        log::warn!("device disconnected: {reason}");
        self.connected = false;
        self.transport = None;
        self.output_available = false;
        self.grabbed = false;
        self.last_error = reason;
        self.broadcast_notice("warn", "device disconnected");
    }

    /// Reconnect attempts are handled by the reader thread; nothing to do here
    /// beyond keeping the timer for state reporting.

    fn flush_outputs(&mut self) {
        if !self.connected || !self.output_available {
            // Keep the shadows clean so nothing churns while the channel is
            // unavailable.
            self.mfd.mark_all_clean();
            self.leds.mark_all_clean();
            return;
        }
        let Some(transport) = self.transport.as_mut() else {
            self.mfd.mark_all_clean();
            self.leds.mark_all_clean();
            return;
        };
        let mut result = self.mfd.flush(transport.as_mut());
        if result.is_ok() {
            result = self.leds.flush(transport.as_mut());
        }
        if result.is_ok() {
            result = self.clock.flush(transport.as_mut());
        }
        if let Err(e) = result {
            if e.is_fatal() {
                self.on_disconnected(e.name().to_string());
            } else {
                log::debug!("output flush failed: {e}");
            }
        }
    }

    // -----------------------------------------------------------------------
    // Output state
    // -----------------------------------------------------------------------

    fn apply_mode(&mut self) {
        if self.engine.profile.settings.mode_indicators {
            self.apply_leds();
        }
        self.timers.mfd = 0;
    }

    fn apply_leds(&mut self) {
        let settings = &self.engine.profile.settings;
        if settings.mode_indicators {
            if let Some(colors) = self.engine.current_leds() {
                for led in Led::ALL {
                    self.leds.set(led, colors[led.index()]);
                }
            }
        }
        self.leds.set_brightness(settings.led_brightness as u8);
        self.leds.set_shift(self.engine.shift_active());
    }

    fn sync_clock(&mut self) {
        let settings = self.engine.profile.settings.clone();
        self.clock.set_from_system(true);
        let fmt = if settings.clock_24h {
            ClockFormat::H24
        } else {
            ClockFormat::H12
        };
        self.clock.set_offset(1, settings.clock2_offset, fmt);
        self.clock.set_offset(2, settings.clock3_offset, fmt);
    }

    fn apply_profile(&mut self, p: Profile) {
        self.profile_name = p.name.clone();
        self.engine.set_profile(p);
        self.forced_leds.clear();
        self.mfd
            .set_brightness(self.engine.profile.settings.mfd_brightness as u8);
        self.leds
            .set_brightness(self.engine.profile.settings.led_brightness as u8);
        self.sync_clock();
        self.apply_leds();
        self.timers.mfd = 0;
        self.last_mode = self.engine.mode();
        self.last_page = self.engine.page();
    }

    fn render_lines(&self) -> [String; 3] {
        let mut lines = self.engine.render_mfd();
        if self.engine.page() != MfdPage::Telemetry {
            return lines;
        }
        let snapshot = self.telemetry.lock().unwrap().clone();
        if snapshot.valid {
            for i in 0..3 {
                lines[i] = format_telemetry_line(
                    &self.engine.profile.settings.telemetry_lines[i],
                    &snapshot.values,
                );
            }
            return lines;
        }
        lines[0] = "NO TELEMETRY".to_string();
        lines[1] = if snapshot.connected {
            "NO FLIGHT DATA".to_string()
        } else {
            "GAME NOT RUNNING".to_string()
        };
        lines[2] = "PORT 8111".to_string();
        lines
    }

    fn apply_rules(&mut self) {
        let snapshot = self.telemetry.lock().unwrap().clone();
        let wanted = if snapshot.valid {
            evaluate_rules(&self.engine.profile.rules, &snapshot.values)
        } else {
            BTreeMap::new()
        };

        let theme = self.engine.current_leds();
        let base = |led: Led| {
            theme
                .as_ref()
                .map(|t| t[led.index()])
                .unwrap_or(LedColor::Off)
        };

        let mut changed = false;
        for (led, _) in self.forced_leds.clone() {
            if !wanted.contains_key(&led) && self.leds.get(led) != base(led) {
                self.leds.set(led, base(led));
                changed = true;
            }
        }
        for (led, color) in &wanted {
            if self.leds.get(*led) != *color {
                self.leds.set(*led, *color);
                changed = true;
            }
        }
        self.forced_leds = wanted;
        if changed && self.connected && self.output_available {
            if let Some(t) = self.transport.as_mut() {
                let _ = self.leds.flush(t.as_mut());
            }
        }
        self.timers.rules = self.now_us() + RULES_US;
    }

    fn mark_dirty(&mut self) {
        self.dirty_profile = true;
        self.dirty_settings = true;
        self.last_change_us = self.now_us();
    }

    // -----------------------------------------------------------------------
    // State
    // -----------------------------------------------------------------------

    fn state(&self) -> State {
        let now = self.now_us();
        let lines = self.render_lines();

        let mut leds = BTreeMap::new();
        for led in Led::ALL {
            leds.insert(
                led.name().to_string(),
                self.leds.get(led).name().to_string(),
            );
        }

        let mut axes = BTreeMap::new();
        for axis in Axis::ALL {
            axes.insert(axis.name().to_string(), self.state.normalized(axis));
        }

        let mut drift_axes = BTreeMap::new();
        for axis in [Axis::X, Axis::Y, Axis::Twist, Axis::Throttle] {
            let stats = self.drift.axis(axis);
            drift_axes.insert(
                axis.name().to_string(),
                DriftAxis {
                    offset: if axis.is_centred() {
                        stats.offset_from_centre()
                    } else {
                        0.0
                    },
                    jitter: stats.jitter(),
                    mean: stats.mean,
                    min: stats.minimum,
                    max: stats.maximum,
                },
            );
        }

        State {
            connected: self.connected,
            last_error: self.last_error.clone(),
            mode: self.engine.mode(),
            shift: self.engine.shift_active(),
            page: self.engine.page().name().to_string(),
            profile: self.profile_name.clone(),
            profile_dirty: self.dirty_profile,
            grabbed: self.grabbed,
            mfd: lines,
            mfd_brightness: self.engine.profile.settings.mfd_brightness,
            led_brightness: self.engine.profile.settings.led_brightness,
            leds,
            axes,
            buttons: self.state.pressed(),
            hat: self.state.hat,
            thumb: [self.state.thumb_x, self.state.thumb_y],
            stopwatch: StopwatchState {
                running: self.engine.stopwatch_running(),
                elapsed_ms: self.engine.stopwatch_elapsed_us(now) / 1000,
            },
            profiles: self.cached_profiles.clone(),
            drift: DriftState {
                active: self.drift.active(),
                samples: self.drift.samples(),
                axes: drift_axes,
            },
            sink: SinkState {
                joystick: self.settings.virtual_joystick && self.output_available,
                keyboard: self.server.subscriber_count() > 0,
                mouse: self.server.subscriber_count() > 0,
                subscribers: self.server.subscriber_count(),
            },
            device: self.device.clone(),
        }
    }

    fn state_value(&self) -> Value {
        serde_json::to_value(self.state()).unwrap_or(Value::Null)
    }

    fn broadcast_notice(&mut self, level: &str, message: &str) {
        let ev = ServerEvent::Notice {
            level: level.to_string(),
            message: message.to_string(),
        };
        if let Ok(v) = serde_json::to_value(ev) {
            self.server.broadcast(&v, false);
        }
    }

    fn broadcast_action(&mut self, action: ActionEvent) {
        let ev = ServerEvent::Action(action);
        if let Ok(v) = serde_json::to_value(ev) {
            self.server.broadcast(&v, false);
        }
    }

    // -----------------------------------------------------------------------
    // IPC
    // -----------------------------------------------------------------------

    fn handle_incoming(&mut self, incoming: Incoming) {
        match incoming {
            Incoming::Connected(id, writer) => {
                log::debug!("client {id} connected to {}", self.server.name());
                self.server.register(id, writer);
            }
            Incoming::Closed(id) => {
                self.server.forget(id);
            }
            Incoming::Request(id, req) => self.handle_request(id, req),
        }
    }

    fn reply(&mut self, id: u64, req: &Value, result: Value) {
        let req_id = req.get("id").and_then(Value::as_u64);
        let out = ipc::reply_ok(req_id, result);
        self.server.send_to(id, &out);
    }

    fn reply_err(&mut self, id: u64, req: &Value, message: impl Into<String>) {
        let req_id = req.get("id").and_then(Value::as_u64);
        let out = ipc::reply_err(req_id, message);
        self.server.send_to(id, &out);
    }

    fn handle_request(&mut self, id: u64, req: Value) {
        let cmd = req
            .get("cmd")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let args = req.get("args").cloned().unwrap_or_else(|| json!({}));
        log::debug!("request {id}: {cmd}");

        let id_for_log = id;
        let _ = id_for_log;

        match cmd.as_str() {
            "get_state" | "state" => {
                let state = self.state_value();
                self.reply(id, &req, state);
            }
            "subscribe" => {
                let stream = ipc::jbool(&args, "stream", false);
                self.server.set_flags(
                    id,
                    ClientFlags {
                        subscribed: true,
                        stream,
                    },
                );
                self.reply(id, &req, json!({"ok": true}));
                let ev = ServerEvent::State(Box::new(self.state()));
                if let Ok(v) = serde_json::to_value(ev) {
                    self.server.send_to(id, &v);
                }
            }
            "set_mode" => {
                let mode = ipc::jint(&args, "mode", 1) as i32;
                self.engine.set_mode(mode);
                self.apply_mode();
                self.mark_dirty();
                let mode = self.engine.mode();
                self.reply(id, &req, json!({"mode": mode}));
            }
            "set_page" => {
                let name = ipc::jstr(&args, "page", "status");
                match MfdPage::from_name(&name) {
                    Some(page) => {
                        self.engine.set_page(page);
                        self.timers.mfd = 0;
                        self.mark_dirty();
                        self.reply(id, &req, json!({"page": page.name()}));
                    }
                    None => self.reply_err(id, &req, "unknown page"),
                }
            }
            "set_text" => self.cmd_set_text(id, &req, &args),
            "set_led" => self.cmd_set_led(id, &req, &args),
            "set_brightness" => self.cmd_set_brightness(id, &req, &args),
            "set_shift" => {
                let on = ipc::jbool(&args, "on", false);
                self.engine.set_shift(on);
                self.leds.set_shift(on);
                self.timers.mfd = 0;
                self.reply(id, &req, json!({"shift": on}));
            }
            "stopwatch" => {
                let op = ipc::jstr(&args, "op", "start");
                let now = self.now_us();
                match op.as_str() {
                    "start" => self.engine.stopwatch_start(now),
                    "stop" => self.engine.stopwatch_stop(now),
                    "reset" => self.engine.stopwatch_reset(),
                    _ => {}
                }
                self.timers.mfd = 0;
                self.reply(
                    id,
                    &req,
                    json!({
                        "running": self.engine.stopwatch_running(),
                        "elapsed_ms": self.engine.stopwatch_elapsed_us(now) / 1000,
                    }),
                );
            }
            "set_clock" => {
                {
                    let settings = &mut self.engine.profile.settings;
                    if args.get("h24").is_some() {
                        settings.clock_24h = ipc::jbool(&args, "h24", true);
                    }
                    if let Some(v) = args.get("clock2_offset").and_then(Value::as_i64) {
                        settings.clock2_offset = v.clamp(-1439, 1439) as i32;
                    }
                    if let Some(v) = args.get("clock3_offset").and_then(Value::as_i64) {
                        settings.clock3_offset = v.clamp(-1439, 1439) as i32;
                    }
                    if let Some(v) = args.get("clock_show_date") {
                        let show = ipc::jbool(&args, "clock_show_date", true);
                        let _ = v;
                        self.engine.profile.settings.clock_show_date = show;
                    }
                }
                self.sync_clock();
                self.mark_dirty();
                self.reply(id, &req, json!({"ok": true}));
            }
            "clock_now" => {
                self.clock.set_from_system(true);
                self.reply(id, &req, json!({"ok": true}));
            }
            "leds_refresh" => {
                self.apply_leds();
                self.timers.mfd = 0;
                self.reply(id, &req, json!({"ok": true}));
            }
            "get_settings" => {
                let v = self.settings.to_json();
                self.reply(id, &req, v);
            }
            "set_settings" => self.cmd_settings(id, &req, &args),
            "telemetry" => self.cmd_telemetry(id, &req),
            "set_telemetry" => self.cmd_set_telemetry(id, &req, &args),
            "link_test" => self.cmd_link_test(id, &req),
            "drift" => {
                let op = ipc::jstr(&args, "op", "start");
                match op.as_str() {
                    "start" => self.drift.start(),
                    "stop" => self.drift.stop(),
                    _ => self.drift.reset(),
                }
                self.reply(
                    id,
                    &req,
                    json!({"active": self.drift.active(), "samples": self.drift.samples()}),
                );
            }
            "apply_axis" => self.cmd_apply_axis(id, &req, &args),
            "diagnostics" => {
                let v = self.diagnostics();
                self.reply(id, &req, v);
            }
            "profile" => self.cmd_profile(id, &req, &args),
            "raw" => {
                let command = ipc::jint(&args, "command", 0) as u16;
                let value = ipc::jint(&args, "value", 0) as u16;
                if !self.connected {
                    self.reply_err(id, &req, "device not connected");
                    return;
                }
                match self.transport.as_mut() {
                    Some(t) if t.supports_output() => match t.send(command, value) {
                        Ok(()) => {
                            self.reply(id, &req, json!({"error": "none", "message": ""}))
                        }
                        Err(e) => self.reply(
                            id,
                            &req,
                            json!({"error": e.name(), "message": e.name()}),
                        ),
                    },
                    _ => self.reply_err(
                        id,
                        &req,
                        "no vendor control channel: the device is in HIDAPI mode (see docs/HARDWARE-MODE.md)",
                    ),
                }
            }
            "reconnect" => {
                self.on_disconnected("manual reconnect".to_string());
                self.reply(id, &req, json!({"ok": true}));
            }
            "shutdown" => {
                self.reply(id, &req, json!({"ok": true}));
                self.stop.store(true, Ordering::SeqCst);
            }
            other => self.reply_err(id, &req, format!("unknown command '{other}'")),
        }
    }

    fn cmd_set_text(&mut self, id: u64, req: &Value, args: &Value) {
        let Some(lines) = args.get("lines").and_then(Value::as_array) else {
            self.reply_err(id, req, "text needs a 'lines' array");
            return;
        };
        let mut text = self.engine.profile.settings.custom_text.clone();
        for i in 0..3.min(lines.len()) {
            if let Some(s) = lines[i].as_str() {
                text[i] = s.to_string();
            }
        }
        self.engine.profile.settings.custom_text = text;
        if ipc::jbool(args, "show", true) {
            self.engine.set_page(MfdPage::Custom);
        }
        self.mark_dirty();
        self.timers.mfd = 0;
        self.reply(id, req, json!({"ok": true}));
    }

    fn cmd_set_led(&mut self, id: u64, req: &Value, args: &Value) {
        let Some(color) = args.get("color").and_then(Value::as_str) else {
            self.reply_err(id, req, "set_led needs 'led' and 'color'");
            return;
        };
        let Some(color) = LedColor::from_name(color) else {
            self.reply_err(id, req, "unknown colour");
            return;
        };
        let name = ipc::jstr(args, "led", "all");
        if name == "all" {
            self.leds.set_all(color);
        } else {
            match Led::from_name(&name) {
                Some(led) => self.leds.set(led, color),
                None => {
                    self.reply_err(id, req, format!("unknown LED '{name}'"));
                    return;
                }
            }
        }
        if ipc::jbool(args, "persist", false) {
            let mut colors = [LedColor::Off; Led::COUNT];
            for led in Led::ALL {
                colors[led.index()] = self.leds.get(led);
            }
            let mode = self.engine.mode();
            let layer = self.engine.profile.layer_mut(mode);
            layer.leds = colors;
            layer.has_leds = true;
            self.mark_dirty();
        }
        self.timers.mfd = 0;
        self.reply(id, req, json!({"ok": true}));
    }

    fn cmd_set_brightness(&mut self, id: u64, req: &Value, args: &Value) {
        if let Some(v) = args.get("mfd").and_then(Value::as_i64) {
            let v = v.clamp(0, 255) as i32;
            self.engine.profile.settings.mfd_brightness = v;
            self.mfd.set_brightness(v as u8);
            self.mark_dirty();
        }
        if let Some(v) = args.get("led").and_then(Value::as_i64) {
            let v = v.clamp(0, 255) as i32;
            self.engine.profile.settings.led_brightness = v;
            self.leds.set_brightness(v as u8);
            self.mark_dirty();
        }
        self.timers.mfd = 0;
        self.reply(id, req, json!({"ok": true}));
    }

    fn cmd_apply_axis(&mut self, id: u64, req: &Value, args: &Value) {
        let name = ipc::jstr(args, "axis", "");
        let Some(axis) = Axis::from_name(&name) else {
            self.reply_err(id, req, "unknown axis");
            return;
        };
        let cfg = &mut self.engine.profile.axes[axis.index()];
        if let Some(v) = args.get("center").and_then(Value::as_f64) {
            cfg.center = v.clamp(-0.4, 0.4);
        }
        if let Some(v) = args.get("deadzone").and_then(Value::as_f64) {
            cfg.deadzone = v.clamp(0.0, 0.9);
        }
        if let Some(v) = args.get("saturation").and_then(Value::as_f64) {
            cfg.saturation = v.clamp(0.1, 1.0);
        }
        if let Some(v) = args.get("curve").and_then(Value::as_f64) {
            cfg.curve = v.clamp(0.1, 4.0);
        }
        if args.get("invert").is_some() {
            cfg.invert = ipc::jbool(args, "invert", false);
        }
        self.mark_dirty();
        self.reply(id, req, json!({"ok": true}));
    }

    fn cmd_settings(&mut self, id: u64, req: &Value, args: &Value) {
        if args.get("autostart").is_some() {
            self.settings.autostart = ipc::jbool(args, "autostart", self.settings.autostart);
        }
        if args.get("start_minimized").is_some() {
            self.settings.start_minimized =
                ipc::jbool(args, "start_minimized", self.settings.start_minimized);
        }
        if args.get("verify_link").is_some() {
            self.settings.verify_link = ipc::jbool(args, "verify_link", self.settings.verify_link);
        }
        if args.get("autosave").is_some() {
            self.settings.autosave = ipc::jbool(args, "autosave", self.settings.autosave);
        }
        if args.get("virtual_joystick").is_some() {
            self.settings.virtual_joystick =
                ipc::jbool(args, "virtual_joystick", self.settings.virtual_joystick);
            self.engine.set_sink(Some(Box::new(ChannelSink {
                tx: self.action_tx.clone(),
                forward_pad: self.settings.virtual_joystick,
                pad: None,
            })));
        }
        if let Err(e) = self.settings.save() {
            self.reply_err(id, req, format!("settings: {e}"));
            return;
        }
        self.dirty_settings = false;
        let v = self.settings.to_json();
        self.reply(id, req, v);
    }

    fn cmd_telemetry(&mut self, id: u64, req: &Value) {
        let snapshot = self.telemetry.lock().unwrap().clone();
        let mut lines = Vec::new();
        for i in 0..3 {
            lines.push(if snapshot.valid {
                format_telemetry_line(
                    &self.engine.profile.settings.telemetry_lines[i],
                    &snapshot.values,
                )
            } else {
                String::new()
            });
        }
        let values: BTreeMap<String, f64> = snapshot
            .values
            .iter()
            .map(|(k, v)| (k.clone(), *v))
            .collect();
        let out = json!({
            "source": if snapshot.source.is_empty() { "none".to_string() } else { snapshot.source },
            "connected": snapshot.connected,
            "valid": snapshot.valid,
            "error": snapshot.error,
            "values": values,
            "lines": lines,
            "rules": self.engine.profile.rules.len(),
        });
        self.reply(id, req, out);
    }

    fn cmd_set_telemetry(&mut self, id: u64, req: &Value, args: &Value) {
        if let Some(name) = args.get("source").and_then(Value::as_str) {
            let Some(kind) = TelemetrySourceKind::from_name(name) else {
                self.reply_err(id, req, "unknown source");
                return;
            };
            self.engine.profile.settings.telemetry_source = kind.name().to_string();
            if kind != self.tele_kind {
                self.tele_kind = kind;
                *TELEMETRY_KIND.lock().unwrap() = kind;
                let mut t = self.telemetry.lock().unwrap();
                *t = TelemetrySample {
                    source: kind.name().to_string(),
                    ..Default::default()
                };
            }
        }
        if let Some(lines) = args.get("lines").and_then(Value::as_array) {
            for i in 0..3.min(lines.len()) {
                if let Some(s) = lines[i].as_str() {
                    self.engine.profile.settings.telemetry_lines[i] = s.to_string();
                }
            }
        }
        if let Some(rules) = args.get("rules").and_then(Value::as_array) {
            let mut parsed = Vec::new();
            for item in rules {
                let Some(condition) = item.get("when").and_then(Value::as_str) else {
                    continue;
                };
                if condition.is_empty() {
                    continue;
                }
                parsed.push(x52_core::rules::TelemetryRule {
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
                    enabled: ipc::jbool(item, "enabled", true),
                });
            }
            self.engine.profile.rules = parsed;
            self.forced_leds.clear();
        }
        self.mark_dirty();
        self.timers.mfd = 0;
        self.timers.rules = 0;
        self.reply(id, req, json!({"ok": true}));
    }

    fn cmd_link_test(&mut self, id: u64, req: &Value) {
        if !self.connected {
            self.reply_err(id, req, "device not connected");
            return;
        }
        if !self.output_available {
            let out = json!({
                "samples": 0,
                "failures": 0,
                "avg_ms": 0.0,
                "max_ms": 0.0,
                "frames_2s": self.frames_in_last_2s(),
                "valid": false,
                "note": "no vendor control channel in HIDAPI mode; see docs/HARDWARE-MODE.md",
            });
            self.reply(id, req, out);
            return;
        }

        let mut total = 0.0f64;
        let mut worst = 0.0f64;
        let mut failures = 0;
        let brightness = self.engine.profile.settings.mfd_brightness as u16;
        for _ in 0..20 {
            let start = self.now_us();
            let result = self
                .transport
                .as_mut()
                .map(|t| t.send(x52_core::protocol::cmd::MFD_BRIGHTNESS, brightness))
                .unwrap_or(Err(DeviceError::Disconnected));
            let elapsed = self.now_us().saturating_sub(start) as f64 / 1000.0;
            match result {
                Ok(()) => {
                    total += elapsed;
                    worst = worst.max(elapsed);
                }
                Err(_) => failures += 1,
            }
        }
        let avg = if 20 > failures {
            total / (20 - failures) as f64
        } else {
            0.0
        };
        let out = json!({
            "samples": 20,
            "failures": failures,
            "avg_ms": avg,
            "max_ms": worst,
            "frames_2s": self.frames_in_last_2s(),
            "valid": failures == 0 && avg < 5.0,
            "note": if failures > 0 { "control transfers failed" }
                    else if avg < 5.0 { "vendor channel healthy" }
                    else { "slow control transfers" },
        });
        self.reply(id, req, out);
    }

    fn frames_in_last_2s(&self) -> usize {
        let now = self.now_us();
        self.frame_ring
            .iter()
            .rev()
            .take_while(|t| now.saturating_sub(**t) <= 2_000_000)
            .count()
    }

    fn diagnostics(&self) -> Value {
        let mut checks: Vec<Check> = Vec::new();

        checks.push(if self.connected {
            Check::ok("Device", "06a3:0762 open")
        } else if self.last_error.is_empty() {
            Check::fail("Device", "not connected")
        } else {
            Check::fail("Device", self.last_error.clone())
        });

        checks.push(if !self.connected {
            Check::warn("Vendor channel", "device offline")
        } else if self.output_available {
            Check::ok("Vendor channel", "WinUSB control transfers available")
        } else {
            Check::warn(
                "Vendor channel",
                "HIDAPI mode: LEDs, MFD and clock need WinUSB (docs/HARDWARE-MODE.md)",
            )
        });

        checks.push(if self.connected {
            Check::ok("Input endpoint", "input reports arriving")
        } else {
            Check::fail("Input endpoint", "no reports")
        });

        let subscribers = self.server.subscriber_count();
        checks.push(if subscribers > 0 {
            Check::ok("Session agent", format!("{subscribers} client(s) attached"))
        } else {
            Check::warn(
                "Session agent",
                "the panel is not running: key and mouse remapping is inactive",
            )
        });

        checks.push(if self.settings.virtual_joystick {
            Check::ok("Virtual pad", "hardware mode")
        } else {
            Check::warn(
                "Virtual pad",
                "passthrough mode: the physical stick is visible to games",
            )
        });

        if self.drift.samples() > 0 {
            for axis in [Axis::X, Axis::Y, Axis::Twist] {
                checks.push(classify_centre(axis, &self.drift.axis(axis)));
            }
        } else {
            checks.push(Check::warn(
                "Axis rest position",
                "run a drift test to measure it",
            ));
        }

        let now = self.now_us();
        for i in 0..BUTTON_COUNT {
            // The mode dial is a selector, not a momentary button: the device
            // holds the bit for the selected position for as long as it stays
            // there. Treating that as a stuck button reports a fault that does
            // not exist.
            if matches!(
                Button::ALL[i],
                Button::Mode1 | Button::Mode2 | Button::Mode3
            ) {
                continue;
            }
            if self.button_since[i] != 0 && now.saturating_sub(self.button_since[i]) > 8_000_000 {
                checks.push(Check::warn(
                    Button::ALL[i].name(),
                    "held down for more than 8 seconds",
                ));
            }
        }

        checks.push(if self.connected {
            Check::ok("Clock", "re-programmed every 5 seconds")
        } else {
            Check::warn("Clock", "cannot update while the device is offline")
        });

        json!({
            "checks": checks.iter().map(|c| json!({
                "name": c.name,
                "level": c.level.name(),
                "detail": c.detail,
            })).collect::<Vec<_>>(),
            "drift_samples": self.drift.samples(),
        })
    }

    fn cmd_profile(&mut self, id: u64, req: &Value, args: &Value) {
        let action = ipc::jstr(args, "action", "get");
        match action.as_str() {
            "list" => {
                let profiles = paths::list_profiles();
                self.reply(
                    id,
                    req,
                    json!({"profiles": profiles, "current": self.profile_name}),
                );
            }
            "get" => {
                let profile = self.engine.profile.to_json();
                let name = self.profile_name.clone();
                self.reply(id, req, json!({"name": name, "profile": profile}));
            }
            "load" => {
                let name = ipc::jstr(args, "name", "");
                if name.is_empty() {
                    self.reply_err(id, req, "load needs a profile name");
                    return;
                }
                match Profile::load(&paths::profile_path_for(&name)) {
                    Ok(p) => {
                        self.apply_profile(p);
                        self.engine.set_mode(1);
                        self.mark_dirty();
                        self.cached_profiles = paths::list_profiles();
                        self.reply(id, req, json!({"ok": true, "profile": name}));
                    }
                    Err(e) => self.reply_err(id, req, e),
                }
            }
            "save" => {
                let name = {
                    let n = ipc::jstr(args, "name", &self.profile_name);
                    n
                };
                self.engine.profile.name = name.clone();
                self.profile_name = name.clone();
                match self.engine.profile.save(&paths::profile_path_for(&name)) {
                    Ok(()) => {
                        self.dirty_profile = false;
                        self.cached_profiles = paths::list_profiles();
                        self.reply(id, req, json!({"ok": true, "profile": name}));
                    }
                    Err(e) => self.reply_err(id, req, e),
                }
            }
            "create" => {
                let mut p = Profile::make_default();
                p.name = ipc::jstr(args, "name", "New profile");
                if let Some(base) = args.get("from").and_then(Value::as_str) {
                    match Profile::load(&paths::profile_path_for(base)) {
                        Ok(loaded) => {
                            p = loaded;
                            p.name = ipc::jstr(args, "name", &format!("{} copy", p.name));
                        }
                        Err(e) => {
                            self.reply_err(id, req, e);
                            return;
                        }
                    }
                }
                let name = p.name.clone();
                self.apply_profile(p);
                self.dirty_profile = true;
                self.reply(id, req, json!({"ok": true, "profile": name}));
            }
            "set" => {
                let Some(profile) = args.get("profile") else {
                    self.reply_err(id, req, "set needs a profile object");
                    return;
                };
                // Go through the same parser the files use, so an in-memory
                // profile and a saved one behave identically.
                match Profile::from_json_value(profile) {
                    Ok(p) => {
                        self.apply_profile(p);
                        self.mark_dirty();
                        self.reply(id, req, json!({"ok": true}));
                    }
                    Err(e) => self.reply_err(id, req, e),
                }
            }
            "delete" => {
                let name = ipc::jstr(args, "name", "");
                if name.is_empty() {
                    self.reply_err(id, req, "delete needs a name");
                    return;
                }
                match std::fs::remove_file(paths::profile_path_for(&name)) {
                    Ok(()) => {
                        self.cached_profiles = paths::list_profiles();
                        self.reply(id, req, json!({"ok": true}));
                    }
                    Err(e) => self.reply_err(id, req, format!("cannot delete: {e}")),
                }
            }
            other => self.reply_err(id, req, format!("unknown profile action '{other}'")),
        }
    }

    // -----------------------------------------------------------------------
    // Loop
    // -----------------------------------------------------------------------

    pub fn run(&mut self) -> i32 {
        log::info!("x52-service listening on {}", self.server.name());

        while !self.stop.load(Ordering::SeqCst) {
            let deadline = Instant::now() + TICK;

            // Pipe traffic first, so a client never waits a whole tick.
            if let Some(item) = self.server.next(Duration::from_millis(1)) {
                self.handle_incoming(item);
                while let Some(item) = self.server.next(Duration::ZERO) {
                    self.handle_incoming(item);
                }
            }

            self.drain_device();
            self.drain_actions();

            let now = self.now_us();
            self.engine.set_now(now);
            self.engine.tick(now);

            if self.dirty_settings && now.saturating_sub(self.last_change_us) > QUIET_SAVE_US {
                self.persist();
            }

            if now >= self.timers.clock && self.connected {
                self.sync_clock();
                self.timers.clock = now + CLOCK_US;
            }

            if now >= self.timers.mfd && self.connected {
                let lines = self.render_lines();
                for (i, line) in lines.iter().enumerate() {
                    self.mfd.set_line(i, line);
                }
                self.mfd
                    .set_brightness(self.engine.profile.settings.mfd_brightness as u8);
                self.leds
                    .set_brightness(self.engine.profile.settings.led_brightness as u8);
                self.flush_outputs();
                self.timers.mfd = now + MFD_REFRESH_US;
            }

            if now >= self.timers.rules && !self.engine.profile.rules.is_empty() {
                self.apply_rules();
            }

            if now >= self.timers.profiles {
                self.cached_profiles = paths::list_profiles();
                self.timers.profiles = now + PROFILES_US;
            }

            if now >= self.timers.push {
                if self.server.subscriber_count() > 0 {
                    let ev = ServerEvent::State(Box::new(self.state()));
                    if let Ok(v) = serde_json::to_value(ev) {
                        self.server.broadcast(&v, false);
                    }
                }
                self.timers.push = now + STATE_PUSH_US;
            }

            if self.input_dirty && now.saturating_sub(self.last_input_push_us) >= INPUT_PUSH_US {
                let ev = ServerEvent::Input(InputFrame::from_state(&self.state));
                if let Ok(v) = serde_json::to_value(ev) {
                    self.server.broadcast(&v, true);
                }
                self.last_input_push_us = now;
                self.input_dirty = false;
            }

            let elapsed = deadline.saturating_duration_since(Instant::now());
            if !elapsed.is_zero() {
                std::thread::sleep(elapsed);
            }
        }

        log::info!("x52-service stopping");
        self.persist();
        self.server.shutdown();
        0
    }

    fn drain_device(&mut self) {
        loop {
            match self.device_rx.try_recv() {
                Ok(DeviceMsg::Connected(info, winusb)) => self.on_connected(info, winusb),
                Ok(DeviceMsg::Disconnected(reason)) => self.on_disconnected(reason),
                Ok(DeviceMsg::Report(state)) => {
                    let now = self.now_us();
                    self.frame_ring.push_back(now);
                    if self.frame_ring.len() > 512 {
                        self.frame_ring.pop_front();
                    }
                    self.drift.add(&state);
                    for i in 0..BUTTON_COUNT {
                        if state.buttons[i] {
                            if self.button_since[i] == 0 {
                                self.button_since[i] = now;
                            }
                        } else {
                            self.button_since[i] = 0;
                        }
                    }
                    self.prev = self.state;
                    self.state = state;
                    self.input_dirty = true;
                    self.engine.set_now(now);
                    let prev = self.prev;
                    self.engine.process(&self.state, &prev);

                    if self.engine.mode() != self.last_mode {
                        self.last_mode = self.engine.mode();
                        self.settings.last_mode = self.last_mode;
                        self.dirty_settings = true;
                        self.last_change_us = now;
                        self.apply_mode();
                    }
                    if self.engine.page() != self.last_page {
                        self.last_page = self.engine.page();
                        self.settings.last_page = self.last_page.name().to_string();
                        self.dirty_settings = true;
                        self.last_change_us = now;
                        self.timers.mfd = 0;
                    }
                    if self.engine.shift_active() != self.last_shift {
                        self.last_shift = self.engine.shift_active();
                        self.leds.set_shift(self.last_shift);
                        self.timers.mfd = 0;
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => break,
            }
        }
    }

    fn drain_actions(&mut self) {
        loop {
            match self.action_rx.try_recv() {
                Ok(action) => self.broadcast_action(action),
                Err(_) => break,
            }
        }
    }

    fn persist(&mut self) {
        if self.dirty_profile && self.settings.autosave {
            self.engine.profile.name = self.profile_name.clone();
            if let Err(e) = self
                .engine
                .profile
                .save(&paths::profile_path_for(&self.profile_name))
            {
                log::warn!("autosave: {e}");
            }
        }
        self.settings.last_profile = self.profile_name.clone();
        self.settings.last_mode = self.engine.mode();
        self.settings.last_page = self.engine.page().name().to_string();
        if let Err(e) = self.settings.save() {
            log::warn!("settings: {e}");
        }
        self.cached_profiles = paths::list_profiles();
        self.dirty_profile = false;
        self.dirty_settings = false;
    }
}

/// The telemetry thread reads this to know when the source changes.
static TELEMETRY_KIND: Mutex<TelemetrySourceKind> = Mutex::new(TelemetrySourceKind::None);
