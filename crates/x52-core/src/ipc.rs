// SPDX-License-Identifier: BSD-3-Clause
//!
//! Wire protocol between the service (Session 0) and its clients.
//!
//! Newline-delimited JSON over a named pipe, the same shape as the Linux unix
//! socket:
//!
//! ```text
//! {"id":1,"cmd":"set_mode","args":{"mode":2}}
//! {"id":1,"ok":true,"result":{"mode":2}}
//! {"event":"state","data":{...}}
//! ```
//!
//! Events carry no id and may arrive between a request and its reply.

use std::collections::{BTreeMap, VecDeque};
use std::io::{Read, Write};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// Named pipe the service listens on.
pub const PIPE_NAME: &str = r"\\.\pipe\x52pro-service";

/// Name without the `\\.\pipe\` prefix, for the server side.
pub const PIPE_BASENAME: &str = "x52pro-service";

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct StopwatchState {
    pub running: bool,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DriftAxis {
    pub offset: f64,
    pub jitter: f64,
    pub mean: f64,
    pub min: f64,
    pub max: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DriftState {
    pub active: bool,
    pub samples: usize,
    pub axes: BTreeMap<String, DriftAxis>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SinkState {
    /// Virtual pad created (hardware mode only).
    pub joystick: bool,
    /// A session agent is attached and can inject keys.
    pub keyboard: bool,
    pub mouse: bool,
    /// Number of clients currently subscribed.
    pub subscribers: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceState {
    /// "hidapi" (input only) or "winusb" (full control channel).
    pub transport: String,
    /// Whether LED/MFD/clock writes are possible.
    pub output_available: bool,
    pub vendor_id: String,
    pub product_id: String,
    pub product: String,
    pub manufacturer: String,
    pub serial: String,
    pub path: String,
    /// Human readable note when output is unavailable.
    pub note: String,
}

impl Default for DeviceState {
    fn default() -> Self {
        Self {
            transport: "hidapi".to_string(),
            output_available: false,
            vendor_id: format!("{:04x}", crate::protocol::VENDOR_ID),
            product_id: format!("{:04x}", crate::protocol::PRODUCT_ID),
            product: String::new(),
            manufacturer: String::new(),
            serial: String::new(),
            path: String::new(),
            note: String::new(),
        }
    }
}

/// Full state snapshot pushed at 5 Hz and returned by `get_state`.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct State {
    pub connected: bool,
    pub last_error: String,
    pub mode: i32,
    pub shift: bool,
    pub page: String,
    pub profile: String,
    pub profile_dirty: bool,
    pub grabbed: bool,
    pub mfd: [String; 3],
    pub mfd_brightness: i32,
    pub led_brightness: i32,
    pub leds: BTreeMap<String, String>,
    pub axes: BTreeMap<String, f64>,
    pub buttons: Vec<usize>,
    pub hat: i32,
    pub thumb: [i32; 2],
    pub stopwatch: StopwatchState,
    pub profiles: Vec<String>,
    pub drift: DriftState,
    pub sink: SinkState,
    pub device: DeviceState,
}

/// Compact per-frame payload: raw axis values, button bitmask, hat, ministick.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct InputFrame {
    pub a: [i32; 7],
    pub b: u64,
    pub h: i32,
    pub tx: i32,
    pub ty: i32,
}

impl InputFrame {
    pub fn from_state(st: &crate::input::InputState) -> Self {
        Self {
            a: st.axis,
            b: st.button_mask(),
            h: st.hat,
            tx: st.thumb_x,
            ty: st.thumb_y,
        }
    }
}

/// Something the user-session agent must do. The service never injects input
/// itself: Session 0 has no interactive desktop.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ActionEvent {
    Key { vk: u16, pressed: bool },
    Mouse { button: u8, pressed: bool },
    Wheel { delta: i32 },
    Exec { command: String },
    Axis { index: u8, value: i32 },
    PadButton { index: u8, pressed: bool },
    Hat { direction: i8 },
    Thumb { x: i8, y: i8 },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "event", content = "data", rename_all = "lowercase")]
pub enum ServerEvent {
    State(Box<State>),
    Input(InputFrame),
    Action(ActionEvent),
    /// Free-form notice (device attached/detached, mode change...).
    Notice {
        level: String,
        message: String,
    },
}

/// Successful reply payload.
pub fn reply_ok(id: Option<u64>, result: Value) -> Value {
    let mut out = serde_json::Map::new();
    if let Some(id) = id {
        out.insert("id".into(), json!(id));
    }
    if result.is_object() && result.get("error").and_then(Value::as_str).is_some() {
        out.insert("ok".into(), json!(false));
        out.insert("error".into(), result["error"].clone());
    } else {
        out.insert("ok".into(), json!(true));
        out.insert("result".into(), result);
    }
    Value::Object(out)
}

pub fn reply_err(id: Option<u64>, message: impl Into<String>) -> Value {
    let mut out = serde_json::Map::new();
    if let Some(id) = id {
        out.insert("id".into(), json!(id));
    }
    out.insert("ok".into(), json!(false));
    out.insert("error".into(), json!(message.into()));
    Value::Object(out)
}

/// Lenient boolean parsing: accepts `true`, `1`, `"on"`.
pub fn jbool(args: &Value, key: &str, fallback: bool) -> bool {
    match args.get(key) {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().map(|f| f != 0.0).unwrap_or(fallback),
        Some(Value::String(s)) => matches!(s.to_ascii_lowercase().as_str(), "on" | "true" | "1"),
        _ => fallback,
    }
}

pub fn jint(args: &Value, key: &str, fallback: i64) -> i64 {
    args.get(key).and_then(Value::as_i64).unwrap_or(fallback)
}

pub fn jstr(args: &Value, key: &str, fallback: &str) -> String {
    args.get(key)
        .and_then(Value::as_str)
        .unwrap_or(fallback)
        .to_string()
}

#[derive(Debug)]
pub enum ClientError {
    NotConnected(String),
    Io(String),
    Protocol(String),
    Remote(String),
}

impl std::fmt::Display for ClientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ClientError::NotConnected(m) => write!(f, "service not reachable: {m}"),
            ClientError::Io(m) => write!(f, "pipe i/o: {m}"),
            ClientError::Protocol(m) => write!(f, "protocol: {m}"),
            ClientError::Remote(m) => write!(f, "{m}"),
        }
    }
}

impl std::error::Error for ClientError {}

/// Blocking named-pipe client. Reads and writes are synchronous and small; the
/// callers that care about responsiveness (the Tauri app) run this on a worker
/// thread.
pub struct Client {
    file: std::fs::File,
    buf: Vec<u8>,
    next_id: u64,
    pending: VecDeque<ServerEvent>,
    path: String,
}

impl Client {
    /// Connects, retrying briefly while the service is still starting.
    pub fn connect_default() -> Result<Self, ClientError> {
        Self::connect_with_retry(PIPE_NAME, 10, std::time::Duration::from_millis(60))
    }

    pub fn connect(path: &str) -> Result<Self, ClientError> {
        Self::connect_with_retry(path, 1, std::time::Duration::ZERO)
    }

    pub fn connect_with_retry(
        path: &str,
        attempts: usize,
        delay: std::time::Duration,
    ) -> Result<Self, ClientError> {
        let mut last = String::new();
        for attempt in 0..attempts.max(1) {
            match std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(path)
            {
                Ok(file) => {
                    return Ok(Self {
                        file,
                        buf: Vec::new(),
                        next_id: 1,
                        pending: VecDeque::new(),
                        path: path.to_string(),
                    })
                }
                Err(e) => {
                    last = e.to_string();
                    if attempt + 1 < attempts {
                        std::thread::sleep(delay);
                    }
                }
            }
        }
        Err(ClientError::NotConnected(format!("{path}: {last}")))
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn set_read_timeout(&self, _timeout: Option<std::time::Duration>) {
        // Named pipes opened through std have no timeout control; callers that
        // need one keep the blocking work off the UI thread.
    }

    fn write_line(&mut self, value: &Value) -> Result<(), ClientError> {
        let mut line =
            serde_json::to_string(value).map_err(|e| ClientError::Protocol(e.to_string()))?;
        line.push('\n');
        self.file
            .write_all(line.as_bytes())
            .map_err(|e| ClientError::Io(e.to_string()))?;
        self.file
            .flush()
            .map_err(|e| ClientError::Io(e.to_string()))
    }

    fn read_line(&mut self) -> Result<String, ClientError> {
        loop {
            if let Some(pos) = self.buf.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = self.buf.drain(..=pos).collect();
                let text = String::from_utf8_lossy(&line[..line.len() - 1]).to_string();
                if !text.trim().is_empty() {
                    return Ok(text);
                }
                continue;
            }
            let mut chunk = [0u8; 8192];
            match self.file.read(&mut chunk) {
                Ok(0) => return Err(ClientError::Io("service closed the pipe".into())),
                Ok(n) => {
                    self.buf.extend_from_slice(&chunk[..n]);
                    if self.buf.len() > (4 << 20) {
                        return Err(ClientError::Protocol("reply too large".into()));
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(ClientError::Io(e.to_string())),
            }
        }
    }

    /// Sends one request and waits for the matching reply, buffering any events
    /// that arrive in between.
    pub fn request(&mut self, cmd: &str, args: Value) -> Result<Value, ClientError> {
        let id = self.next_id;
        self.next_id += 1;

        let mut req = serde_json::Map::new();
        req.insert("id".into(), json!(id));
        req.insert("cmd".into(), json!(cmd));
        if !args.is_null() && args.as_object().map(|o| !o.is_empty()).unwrap_or(false) {
            req.insert("args".into(), args);
        }
        self.write_line(&Value::Object(req))?;

        loop {
            let line = self.read_line()?;
            let Ok(value) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if value.get("id").and_then(Value::as_u64) == Some(id) {
                if value.get("ok").and_then(Value::as_bool).unwrap_or(false) {
                    return Ok(value.get("result").cloned().unwrap_or(Value::Null));
                }
                return Err(ClientError::Remote(
                    value
                        .get("error")
                        .and_then(Value::as_str)
                        .unwrap_or("request failed")
                        .to_string(),
                ));
            }
            if value.get("event").is_some() {
                if let Ok(ev) = serde_json::from_value::<ServerEvent>(value) {
                    self.pending.push_back(ev);
                }
            }
        }
    }

    /// Non-blocking variant: returns a buffered event if one is already queued.
    pub fn try_next_event(&mut self) -> Option<ServerEvent> {
        self.pending.pop_front()
    }

    /// Blocks for the next event frame (used by `watch` and the tray agent).
    pub fn next_event(&mut self) -> Result<ServerEvent, ClientError> {
        if let Some(ev) = self.pending.pop_front() {
            return Ok(ev);
        }
        loop {
            let line = self.read_line()?;
            let Ok(value) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if value.get("event").is_none() {
                continue;
            }
            match serde_json::from_value::<ServerEvent>(value) {
                Ok(ev) => return Ok(ev),
                Err(_) => continue,
            }
        }
    }

    pub fn subscribe(&mut self, stream: bool) -> Result<Value, ClientError> {
        self.request("subscribe", json!({ "stream": stream }))
    }

    pub fn state(&mut self) -> Result<State, ClientError> {
        let v = self.request("get_state", Value::Null)?;
        serde_json::from_value(v).map_err(|e| ClientError::Protocol(e.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replies_match_the_reference_shape() {
        let ok = reply_ok(Some(3), json!({"mode": 2}));
        assert_eq!(ok["id"], 3);
        assert_eq!(ok["ok"], true);
        assert_eq!(ok["result"]["mode"], 2);

        let err = reply_ok(Some(4), json!({"error": "nope"}));
        assert_eq!(err["ok"], false);
        assert_eq!(err["error"], "nope");

        let hard = reply_err(Some(5), "boom");
        assert_eq!(hard["ok"], false);
        assert_eq!(hard["error"], "boom");
    }

    #[test]
    fn lenient_boolean_parsing() {
        let args = json!({"a": true, "b": 1, "c": "on", "d": "off"});
        assert!(jbool(&args, "a", false));
        assert!(jbool(&args, "b", false));
        assert!(jbool(&args, "c", false));
        assert!(!jbool(&args, "d", true));
        assert!(jbool(&args, "missing", true));
    }

    #[test]
    fn events_serialise_to_the_documented_shape() {
        let ev = ServerEvent::Input(InputFrame {
            a: [1; 7],
            b: 3,
            h: 0,
            tx: 8,
            ty: 8,
        });
        let v = serde_json::to_value(&ev).unwrap();
        assert_eq!(v["event"], "input");
        assert_eq!(v["data"]["b"], 3);

        let ev = ServerEvent::Action(ActionEvent::Key {
            vk: 32,
            pressed: true,
        });
        let v = serde_json::to_value(&ev).unwrap();
        assert_eq!(v["event"], "action");
        assert_eq!(v["data"]["kind"], "key");
        assert_eq!(v["data"]["vk"], 32);
    }

    #[test]
    fn frames_round_trip() {
        let mut st = crate::input::InputState::default();
        st.axis[0] = 512;
        st.buttons[1] = true;
        st.hat = 4;
        let f = InputFrame::from_state(&st);
        assert_eq!(f.a[0], 512);
        assert_eq!(f.b, 2);
        assert_eq!(f.h, 4);
    }

    #[test]
    fn state_snapshot_has_every_documented_key() {
        let s = State {
            connected: true,
            mode: 2,
            page: "status".into(),
            mfd: ["A".into(), "B".into(), "C".into()],
            ..Default::default()
        };
        let v = serde_json::to_value(&s).unwrap();
        for key in [
            "connected",
            "last_error",
            "mode",
            "shift",
            "page",
            "profile",
            "profile_dirty",
            "grabbed",
            "mfd",
            "mfd_brightness",
            "led_brightness",
            "leds",
            "axes",
            "buttons",
            "hat",
            "thumb",
            "stopwatch",
            "profiles",
            "drift",
            "sink",
            "device",
        ] {
            assert!(v.get(key).is_some(), "missing key {key}");
        }
    }
}
