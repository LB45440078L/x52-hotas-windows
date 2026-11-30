// SPDX-License-Identifier: BSD-3-Clause
//!
//! Game telemetry sources.
//!
//! A source is polled a few times per second and produces a flat set of named
//! values ("ias", "alt", "gear", ...). Everything downstream - the MFD template,
//! the LED rules - only knows those names, so adding DCS or Elite later is a new
//! source, not a new pipeline.

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

use serde_json::Value;

pub use crate::rules::TelemetryValues;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TelemetrySourceKind {
    None,
    WarThunder,
}

impl TelemetrySourceKind {
    pub fn name(self) -> &'static str {
        match self {
            TelemetrySourceKind::None => "none",
            TelemetrySourceKind::WarThunder => "warthunder",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "none" | "" => Some(TelemetrySourceKind::None),
            "warthunder" | "war_thunder" | "wt" => Some(TelemetrySourceKind::WarThunder),
            _ => None,
        }
    }

    pub fn all() -> &'static [TelemetrySourceKind] {
        &[TelemetrySourceKind::None, TelemetrySourceKind::WarThunder]
    }
}

#[derive(Debug, Clone, Default)]
pub struct TelemetrySample {
    pub valid: bool,
    pub connected: bool,
    pub source: String,
    pub error: String,
    pub values: TelemetryValues,
}

/// Minimal HTTP/1.1 GET. Only ever called from the telemetry thread.
pub fn http_get(host: &str, port: u16, path: &str, timeout: Duration) -> Result<String, String> {
    let addr = (host, port)
        .to_socket_addrs()
        .map_err(|e| format!("resolve {host}:{port}: {e}"))?
        .next()
        .ok_or_else(|| format!("no address for {host}:{port}"))?;

    let mut stream = TcpStream::connect_timeout(&addr, timeout).map_err(|e| e.to_string())?;
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));

    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\nUser-Agent: x52pro-windows\r\n\r\n"
    );
    stream
        .write_all(request.as_bytes())
        .map_err(|e| e.to_string())?;

    let mut raw = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                raw.extend_from_slice(&buf[..n]);
                if raw.len() > (1 << 20) {
                    break;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }

    let text = String::from_utf8_lossy(&raw).to_string();
    let Some(header_end) = text.find("\r\n\r\n") else {
        return Err("malformed HTTP response".to_string());
    };
    let headers = &text[..header_end];
    let status_ok = headers
        .lines()
        .next()
        .map(|line| line.split_whitespace().nth(1) == Some("200"))
        .unwrap_or(false);
    if !status_ok {
        return Err(format!(
            "HTTP {}",
            headers.lines().next().unwrap_or("response").trim()
        ));
    }

    let mut body = text[header_end + 4..].to_string();
    // Honour Content-Length when present; the connection is closed either way.
    for line in headers.lines() {
        let lower = line.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix("content-length:") {
            if let Ok(len) = rest.trim().parse::<usize>() {
                if len <= body.len() {
                    body.truncate(len);
                }
            }
        }
    }
    Ok(body)
}

fn lookup(obj: &Value, key: &str) -> Option<f64> {
    obj.get(key).and_then(Value::as_f64)
}

/// Parses War Thunder's `/state` and `/indicators` payloads.
pub fn parse_warthunder(
    state_json: &str,
    indicators_json: &str,
) -> Result<TelemetryValues, String> {
    let state: Value = serde_json::from_str(state_json).map_err(|e| format!("state: {e}"))?;
    if !state.get("valid").and_then(Value::as_bool).unwrap_or(false) {
        return Err("no aircraft in flight".to_string());
    }

    let mut out = TelemetryValues::new();
    let mut put = |name: &str, key: &str| {
        if let Some(v) = lookup(&state, key) {
            out.insert(name.to_string(), v);
        }
    };
    put("ias", "IAS, km/h");
    put("tas", "TAS, km/h");
    put("alt", "H, m");
    put("mach", "M");
    put("g", "Ny");
    put("aoa", "AoA, deg");
    put("vy", "Vy, m/s");
    put("fuel", "Mfuel, kg");
    put("flaps", "flaps, %");
    put("aileron", "aileron, %");
    put("elevator", "elevator, %");
    put("rudder", "rudder, %");
    put("throttle", "throttle 1, %");
    put("rpm", "RPM 1");

    if let Some(fuel_max) = lookup(&state, "Mfuel0, kg") {
        if fuel_max > 1.0 {
            let fuel = out.get("fuel").copied().unwrap_or(0.0);
            out.insert("fuel_pct".to_string(), fuel * 100.0 / fuel_max);
        }
    }
    out.insert("valid".to_string(), 1.0);

    // /indicators carries the gear animation and the horizon; it is optional.
    if !indicators_json.is_empty() {
        if let Ok(ind) = serde_json::from_str::<Value>(indicators_json) {
            for (name, key) in [
                ("gear", "gears"),
                ("compass", "compass"),
                ("bank", "aviahorizon_roll"),
                ("airbrake", "airbrake_indicator"),
                ("vario", "vario"),
                ("weapon2", "weapon2"),
                ("weapon3", "weapon3"),
                ("g_peak", "g_meter"),
            ] {
                if let Some(v) = lookup(&ind, key) {
                    out.insert(name.to_string(), v);
                }
            }
        }
    }
    Ok(out)
}

/// Expands `{ias:04.0f}` / `{alt}` / `{mach:.2f}` against the value map.
/// Missing values render as `--`.
pub fn format_telemetry_line(tmpl: &str, values: &TelemetryValues) -> String {
    let mut out = String::new();
    let mut rest = tmpl;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let Some(close) = after.find('}') else {
            out.push_str(&rest[open..]);
            return out;
        };
        let token = &after[..close];
        rest = &after[close + 1..];

        let (name, spec) = match token.split_once(':') {
            Some((n, s)) => (n, s),
            None => (token, ""),
        };
        let name = name.trim().to_ascii_lowercase();
        match values.get(&name) {
            Some(v) => out.push_str(&format_value(*v, spec)),
            None => out.push_str("--"),
        }
    }
    out.push_str(rest);
    out
}

/// printf-subset used by the telemetry templates: `%[0][-][+][ ][width][.prec](f|e|g|d)`.
fn format_value(v: f64, spec: &str) -> String {
    let spec = spec.trim();
    if spec.is_empty() {
        if v == v.trunc() {
            return format!("{}", v as i64);
        }
        return format!("{v:.1}");
    }

    let bytes = spec.as_bytes();
    let mut i = 0;
    let mut zero_pad = false;
    let mut left_align = false;
    let mut plus = false;
    while i < bytes.len() {
        match bytes[i] {
            b'0' => {
                zero_pad = true;
                i += 1;
            }
            b'-' => {
                left_align = true;
                i += 1;
            }
            b'+' => {
                plus = true;
                i += 1;
            }
            b' ' => i += 1,
            _ => break,
        }
    }
    let width_start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    let width: usize = spec[width_start..i].parse().unwrap_or(0);
    let mut precision: Option<usize> = None;
    if i < bytes.len() && bytes[i] == b'.' {
        i += 1;
        let start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        precision = spec[start..i].parse().ok();
    }
    let conv = spec[i..].chars().next().unwrap_or('f');

    let sign = if v < 0.0 {
        "-"
    } else if plus {
        "+"
    } else {
        ""
    };
    let magnitude = v.abs();

    let body = match conv {
        'd' | 'i' => format!("{}", magnitude as i64),
        'e' | 'E' => match precision {
            Some(p) => format!("{magnitude:.*e}", p),
            None => format!("{magnitude:e}"),
        },
        'g' => {
            // Rust has no %g; approximate it by trimming trailing zeros.
            let p = precision.unwrap_or(6).max(1);
            let mut s = format!("{magnitude:.*}", p);
            if s.contains('.') {
                while s.ends_with('0') {
                    s.pop();
                }
                if s.ends_with('.') {
                    s.pop();
                }
            }
            s
        }
        _ => format!("{magnitude:.*}", precision.unwrap_or(6)),
    };

    let mut full = format!("{sign}{body}");
    if full.len() < width {
        let pad = width - full.len();
        if left_align {
            full.push_str(&" ".repeat(pad));
        } else if zero_pad {
            let mut s = String::with_capacity(width);
            s.push_str(sign);
            s.push_str(&"0".repeat(pad));
            s.push_str(&body);
            full = s;
        } else {
            full = format!("{}{}", " ".repeat(pad), full);
        }
    }
    full
}

pub trait TelemetrySource: Send {
    fn kind(&self) -> TelemetrySourceKind;
    fn poll(&mut self) -> Result<TelemetryValues, String>;
}

pub struct WarThunderSource;

impl TelemetrySource for WarThunderSource {
    fn kind(&self) -> TelemetrySourceKind {
        TelemetrySourceKind::WarThunder
    }

    fn poll(&mut self) -> Result<TelemetryValues, String> {
        let state = http_get("127.0.0.1", 8111, "/state", Duration::from_millis(400))
            .map_err(|_| "localhost:8111 not answering (is a battle running?)".to_string())?;
        let indicators = http_get("127.0.0.1", 8111, "/indicators", Duration::from_millis(300))
            .unwrap_or_default();
        parse_warthunder(&state, &indicators)
    }
}

pub fn make_source(kind: TelemetrySourceKind) -> Option<Box<dyn TelemetrySource>> {
    match kind {
        TelemetrySourceKind::WarThunder => Some(Box::new(WarThunderSource)),
        TelemetrySourceKind::None => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vals(pairs: &[(&str, f64)]) -> TelemetryValues {
        pairs.iter().map(|(k, v)| (k.to_string(), *v)).collect()
    }

    #[test]
    fn template_formats_numbers() {
        let v = vals(&[("ias", 412.0), ("alt", 2350.0), ("mach", 0.51), ("g", 1.0)]);
        assert_eq!(format_telemetry_line("{ias:4.0f}KMH", &v), " 412KMH");
        assert_eq!(format_telemetry_line("{alt:5.0f}M", &v), " 2350M");
        assert_eq!(format_telemetry_line("M{mach:.2f}", &v), "M0.51");
        assert_eq!(format_telemetry_line("G{g:.1f}", &v), "G1.0");
    }

    #[test]
    fn template_marks_missing_values() {
        let v = vals(&[("ias", 100.0)]);
        assert_eq!(format_telemetry_line("{ias} {nosuch}", &v), "100 --");
        assert_eq!(format_telemetry_line("no tokens", &v), "no tokens");
        assert_eq!(format_telemetry_line("{unclosed", &v), "{unclosed");
    }

    #[test]
    fn integers_render_without_decimals() {
        let v = vals(&[("n", 7.0)]);
        assert_eq!(format_telemetry_line("{n}", &v), "7");
        assert_eq!(format_telemetry_line("{n:d}", &v), "7");
    }

    #[test]
    fn warthunder_state_parses() {
        let state = r#"{
            "valid": true,
            "IAS, km/h": 412.5, "TAS, km/h": 430.0, "H, m": 2350.0,
            "M": 0.51, "Ny": 2.4, "Mfuel, kg": 250.0, "Mfuel0, kg": 500.0,
            "flaps, %": 12.0, "RPM 1": 2400.0
        }"#;
        let ind = r#"{"gears": 0.0, "compass": 185.0, "aviahorizon_roll": -4.0}"#;
        let v = parse_warthunder(state, ind).unwrap();
        assert!((v["ias"] - 412.5).abs() < 1e-9);
        assert!((v["fuel_pct"] - 50.0).abs() < 1e-9);
        assert!((v["gear"]).abs() < 1e-9);
        assert!((v["bank"] + 4.0).abs() < 1e-9);
        assert_eq!(v["valid"], 1.0);
    }

    #[test]
    fn warthunder_rejects_grounded_state() {
        let err = parse_warthunder(r#"{"valid": false}"#, "").unwrap_err();
        assert!(err.contains("no aircraft"), "{err}");
    }

    #[test]
    fn indicators_are_optional() {
        let state = r#"{"valid": true, "IAS, km/h": 1.0}"#;
        let v = parse_warthunder(state, "not json").unwrap();
        assert_eq!(v["ias"], 1.0);
        assert!(!v.contains_key("gear"));
    }

    #[test]
    fn source_names_round_trip() {
        for kind in [TelemetrySourceKind::None, TelemetrySourceKind::WarThunder] {
            assert_eq!(TelemetrySourceKind::from_name(kind.name()), Some(kind));
        }
        assert_eq!(
            TelemetrySourceKind::from_name("WT"),
            Some(TelemetrySourceKind::WarThunder)
        );
        assert_eq!(TelemetrySourceKind::from_name("dcs"), None);
    }
}
