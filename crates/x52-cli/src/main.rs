// SPDX-License-Identifier: BSD-3-Clause
//!
//! x52ctl - command line control for the X52 Pro service.
//!
//! Mirrors `x52ctl` from the Linux project command for command, so scripts and
//! muscle memory carry over.

use std::io::Write;
use std::time::Duration;

use serde_json::{json, Value};
use x52_core::ipc::{Client, ClientError};
use x52_core::paths;
use x52_core::profile::Profile;
use x52_core::protocol::{Button, BUTTON_COUNT};

fn usage() {
    println!(
        "\
x52ctl - control the Logitech/Saitek X52 Pro

Usage: x52ctl <command> [arguments]

Display
  status                       show device, mode and profile state
  text <l1> [l2] [l3]          write the three MFD lines
  page <clock|stopwatch|status|custom|profile|telemetry>
  bright <mfd> [led]           brightness 0-255
  clock [--offset2 <min>] [--offset3 <min>] [--12h]
  stopwatch <start|stop|reset>

Lights
  led <fire|a|b|d|e|t1|t2|t3|pov|clutch|throttle|all> <off|red|amber|green>
  shift <on|off>
  test                         run the health check
  drift [seconds]              measure axis rest positions
  settings [key value]         show or change application settings
  link                         measure the vendor channel latency
  telemetry [source <name>]    game telemetry status / source

Modes and profiles
  mode <1|2|3>
  profile list
  profile load <name>
  profile save [name]
  profile show                 dump the active profile as JSON
  profile new <name>
  profile delete <name>
  profile export <file.json>
  profile import <file.json>

Diagnostics
  watch                        stream state changes from the service
  raw <cmd-hex> <value-hex>    send a raw vendor command
  reconnect                    ask the service to re-open the device
  json <request-json>          send a raw request"
    );
}

fn fail(message: impl std::fmt::Display) -> i32 {
    eprintln!("x52ctl: {message}");
    1
}

fn pad(s: &str, n: usize) -> String {
    if s.len() >= n {
        s.to_string()
    } else {
        format!("{s}{}", " ".repeat(n - s.len()))
    }
}

fn connect() -> Result<Client, i32> {
    Client::connect_default().map_err(|e| {
        eprintln!("x52ctl: {e}");
        eprintln!("Is the X52 Pro service running?  Try: x52-service start");
        1
    })
}

fn print_status(st: &Value) {
    let connected = st["connected"].as_bool().unwrap_or(false);
    print!(
        "Device      : {}",
        if connected {
            "connected"
        } else {
            "DISCONNECTED"
        }
    );
    let last_error = st["last_error"].as_str().unwrap_or("");
    if !last_error.is_empty() {
        print!(" ({last_error})");
    }
    println!();

    let profile = st["profile"].as_str().unwrap_or("-");
    print!("Profile     : {profile}");
    if st["profile_dirty"].as_bool().unwrap_or(false) {
        print!(" (modified)");
    }
    println!();

    println!(
        "Mode        : {}   shift: {}   page: {}",
        st["mode"].as_i64().unwrap_or(1),
        if st["shift"].as_bool().unwrap_or(false) {
            "on"
        } else {
            "off"
        },
        st["page"].as_str().unwrap_or("-")
    );

    let transport = st["device"]["transport"].as_str().unwrap_or("hidapi");
    let output = st["device"]["output_available"].as_bool().unwrap_or(false);
    println!(
        "Transport   : {transport}  (LED/MFD output: {})",
        if output { "available" } else { "unavailable" }
    );
    if !output {
        if let Some(note) = st["device"]["note"].as_str() {
            if !note.is_empty() {
                println!("              {note}");
            }
        }
    }
    println!(
        "Agent       : {} client(s) attached",
        st["sink"]["subscribers"].as_u64().unwrap_or(0)
    );

    println!("\nMFD  +------------------+");
    if let Some(lines) = st["mfd"].as_array() {
        for line in lines {
            let text = line.as_str().unwrap_or("");
            println!("     |{}|", pad(text, 16));
        }
    }
    println!("     +------------------+");

    if let Some(axes) = st["axes"].as_object() {
        println!("\nAxes");
        for (name, value) in axes {
            let v = value.as_f64().unwrap_or(0.0);
            let filled = (v * 30.0 + 0.5) as usize;
            let bar = format!(
                "{}{}",
                "#".repeat(filled.min(30)),
                ".".repeat(30 - filled.min(30))
            );
            println!("  {} [{bar}] {:3}%", pad(name, 10), (v * 100.0) as i64);
        }
    }

    if let Some(leds) = st["leds"].as_object() {
        print!("\nLEDs\n  ");
        let mut any = false;
        for (name, color) in leds {
            let c = color.as_str().unwrap_or("off");
            if c == "off" {
                continue;
            }
            if any {
                print!("  ");
            }
            print!("{name}={c}");
            any = true;
        }
        if !any {
            print!("(all off)");
        }
        println!();
    }

    if let Some(buttons) = st["buttons"].as_array() {
        if !buttons.is_empty() {
            print!("\nPressed: ");
            for b in buttons {
                if let Some(idx) = b.as_u64() {
                    if (idx as usize) < BUTTON_COUNT {
                        print!("{} ", Button::ALL[idx as usize].name());
                    }
                }
            }
            println!();
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        usage();
        std::process::exit(2);
    }
    let cmd = args[0].clone();
    std::process::exit(run(&cmd, &args[1..]));
}

fn run(cmd: &str, rest: &[String]) -> i32 {
    // Commands that never need the service.
    if cmd == "help" || cmd == "--help" || cmd == "-h" {
        usage();
        return 0;
    }

    let mut client = match connect() {
        Ok(c) => c,
        Err(code) => return code,
    };

    let result = |r: Result<Value, ClientError>| match r {
        Ok(v) => Ok(v),
        Err(e) => Err(fail(e)),
    };

    match cmd {
        "status" | "state" => match result(client.request("get_state", Value::Null)) {
            Ok(v) => {
                print_status(&v);
                0
            }
            Err(code) => code,
        },
        "text" => {
            let lines: Vec<Value> = rest.iter().map(|s| json!(s)).collect();
            match result(client.request("set_text", json!({ "lines": lines }))) {
                Ok(_) => 0,
                Err(code) => code,
            }
        }
        "page" => {
            let Some(name) = rest.first() else {
                return fail("page needs a name");
            };
            match result(client.request("set_page", json!({ "page": name }))) {
                Ok(v) => {
                    println!("page: {}", v["page"].as_str().unwrap_or("?"));
                    0
                }
                Err(code) => code,
            }
        }
        "bright" => {
            let Some(mfd) = rest.first() else {
                return fail("bright needs a value 0-255");
            };
            let Ok(mfd) = mfd.parse::<i64>() else {
                return fail("bright needs a value 0-255");
            };
            let mut args = json!({ "mfd": mfd });
            if let Some(led) = rest.get(1).and_then(|s| s.parse::<i64>().ok()) {
                args["led"] = json!(led);
            }
            match result(client.request("set_brightness", args)) {
                Ok(_) => 0,
                Err(code) => code,
            }
        }
        "led" => {
            if rest.len() < 2 {
                return fail("led needs <name|all> <colour>");
            }
            let mut payload = json!({ "led": rest[0], "color": rest[1] });
            if rest.iter().any(|a| a == "--persist") {
                payload["persist"] = json!(true);
            }
            match result(client.request("set_led", payload)) {
                Ok(_) => 0,
                Err(code) => code,
            }
        }
        "shift" => {
            let on = rest.first().map(|s| s == "on").unwrap_or(false);
            match result(client.request("set_shift", json!({ "on": on }))) {
                Ok(_) => 0,
                Err(code) => code,
            }
        }
        "mode" => {
            let Some(mode) = rest.first().and_then(|s| s.parse::<i64>().ok()) else {
                return fail("mode needs 1, 2 or 3");
            };
            match result(client.request("set_mode", json!({ "mode": mode }))) {
                Ok(v) => {
                    println!("mode: {}", v["mode"].as_i64().unwrap_or(1));
                    0
                }
                Err(code) => code,
            }
        }
        "clock" => {
            let mut payload = json!({});
            let mut i = 0;
            while i < rest.len() {
                match rest[i].as_str() {
                    "--offset2" => {
                        i += 1;
                        if let Some(v) = rest.get(i).and_then(|s| s.parse::<i64>().ok()) {
                            payload["clock2_offset"] = json!(v);
                        }
                    }
                    "--offset3" => {
                        i += 1;
                        if let Some(v) = rest.get(i).and_then(|s| s.parse::<i64>().ok()) {
                            payload["clock3_offset"] = json!(v);
                        }
                    }
                    "--12h" => payload["h24"] = json!(false),
                    "--24h" => payload["h24"] = json!(true),
                    _ => {}
                }
                i += 1;
            }
            match result(client.request("set_clock", payload)) {
                Ok(_) => 0,
                Err(code) => code,
            }
        }
        "stopwatch" => {
            let op = rest.first().map(String::as_str).unwrap_or("start");
            match result(client.request("stopwatch", json!({ "op": op }))) {
                Ok(v) => {
                    println!(
                        "stopwatch {op} ({}, {} ms)",
                        if v["running"].as_bool().unwrap_or(false) {
                            "running"
                        } else {
                            "stopped"
                        },
                        v["elapsed_ms"].as_u64().unwrap_or(0)
                    );
                    0
                }
                Err(code) => code,
            }
        }
        "raw" => {
            if rest.len() < 2 {
                return fail("raw needs <cmd-hex> <value-hex>");
            }
            let command = i64::from_str_radix(rest[0].trim_start_matches("0x"), 16).unwrap_or(0);
            let value = i64::from_str_radix(rest[1].trim_start_matches("0x"), 16).unwrap_or(0);
            match result(client.request("raw", json!({ "command": command, "value": value }))) {
                Ok(v) => {
                    println!(
                        "raw -> {} {}",
                        v["error"].as_str().unwrap_or("?"),
                        v["message"].as_str().unwrap_or("")
                    );
                    0
                }
                Err(code) => code,
            }
        }
        "reconnect" => match result(client.request("reconnect", Value::Null)) {
            Ok(_) => 0,
            Err(code) => code,
        },
        "json" => {
            let Some(raw) = rest.first() else {
                return fail("json needs a request object");
            };
            let Ok(req) = serde_json::from_str::<Value>(raw) else {
                return fail("bad json");
            };
            let cmd = req["cmd"].as_str().unwrap_or("");
            let args = req.get("args").cloned().unwrap_or_else(|| json!({}));
            match result(client.request(cmd, args)) {
                Ok(v) => {
                    println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
                    0
                }
                Err(code) => code,
            }
        }
        "profile" => profile_command(&mut client, rest),
        "telemetry" => telemetry_command(&mut client, rest),
        "settings" => settings_command(&mut client, rest),
        "link" => match result(client.request("link_test", Value::Null)) {
            Ok(v) => {
                println!(
                    "transfers {}, failures {}\nwrite average {:.3} ms, worst {:.3} ms\nframes in the last 2 s {}\n{}: {}",
                    v["samples"].as_u64().unwrap_or(0),
                    v["failures"].as_u64().unwrap_or(0),
                    v["avg_ms"].as_f64().unwrap_or(0.0),
                    v["max_ms"].as_f64().unwrap_or(0.0),
                    v["frames_2s"].as_u64().unwrap_or(0),
                    if v["valid"].as_bool().unwrap_or(false) { "healthy" } else { "degraded" },
                    v["note"].as_str().unwrap_or("")
                );
                0
            }
            Err(code) => code,
        },
        "test" | "diagnostics" => diagnostics_command(&mut client),
        "drift" => drift_command(&mut client, rest),
        "watch" => watch_command(rest),
        other => {
            eprintln!("x52ctl: unknown command '{other}'\n");
            usage();
            2
        }
    }
}

fn profile_command(client: &mut Client, rest: &[String]) -> i32 {
    let action = rest.first().map(String::as_str).unwrap_or("list");
    let request = |client: &mut Client, payload: Value| -> Result<Value, i32> {
        client.request("profile", payload).map_err(|e| {
            eprintln!("x52ctl: {e}");
            1
        })
    };
    match action {
        "list" => match request(client, json!({"action": "list"})) {
            Ok(v) => {
                println!("Profiles in {}", paths::profile_directory().display());
                let current = v["current"].as_str().unwrap_or("");
                for p in v["profiles"].as_array().cloned().unwrap_or_default() {
                    let name = p.as_str().unwrap_or("");
                    println!("  {}{}", if name == current { "* " } else { "  " }, name);
                }
                0
            }
            Err(code) => code,
        },
        "load" => {
            let Some(name) = rest.get(1) else {
                return fail("profile load needs a name");
            };
            match request(client, json!({"action": "load", "name": name})) {
                Ok(v) => {
                    println!("loaded: {}", v["profile"].as_str().unwrap_or(""));
                    0
                }
                Err(code) => code,
            }
        }
        "save" => {
            let mut payload = json!({"action": "save"});
            if let Some(name) = rest.get(1) {
                payload["name"] = json!(name);
            }
            match request(client, payload) {
                Ok(v) => {
                    println!("saved: {}", v["profile"].as_str().unwrap_or(""));
                    0
                }
                Err(code) => code,
            }
        }
        "show" => match request(client, json!({"action": "get"})) {
            Ok(v) => {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&v["profile"]).unwrap_or_default()
                );
                0
            }
            Err(code) => code,
        },
        "new" => {
            let Some(name) = rest.get(1) else {
                return fail("profile new needs a name");
            };
            match request(client, json!({"action": "create", "name": name})) {
                Ok(v) => {
                    println!("created: {}", v["profile"].as_str().unwrap_or(""));
                    0
                }
                Err(code) => code,
            }
        }
        "delete" => {
            let Some(name) = rest.get(1) else {
                return fail("profile delete needs a name");
            };
            match request(client, json!({"action": "delete", "name": name})) {
                Ok(_) => {
                    println!("deleted");
                    0
                }
                Err(code) => code,
            }
        }
        "export" => {
            let Some(path) = rest.get(1) else {
                return fail("profile export needs a file path");
            };
            match request(client, json!({"action": "get"})) {
                Ok(v) => {
                    let profile = &v["profile"];
                    match Profile::from_json_value(profile) {
                        Ok(p) => {
                            let mut text = p.to_json_string(2);
                            text.push('\n');
                            match std::fs::write(path, text) {
                                Ok(()) => {
                                    println!(
                                        "exported {} -> {path}",
                                        v["name"].as_str().unwrap_or("")
                                    );
                                    0
                                }
                                Err(e) => fail(format!("cannot write {path}: {e}")),
                            }
                        }
                        Err(e) => fail(e),
                    }
                }
                Err(code) => code,
            }
        }
        "import" => {
            let Some(path) = rest.get(1) else {
                return fail("profile import needs a file path");
            };
            let text = match std::fs::read_to_string(path) {
                Ok(t) => t,
                Err(e) => return fail(format!("cannot read {path}: {e}")),
            };
            let profile = match Profile::from_json_string(&text) {
                Ok(p) => p,
                Err(e) => return fail(e),
            };
            let name = profile.name.clone();
            match request(
                client,
                json!({"action": "set", "profile": profile.to_json()}),
            ) {
                Ok(_) => match request(client, json!({"action": "save", "name": name})) {
                    Ok(v) => {
                        println!("imported {}", v["profile"].as_str().unwrap_or(""));
                        0
                    }
                    Err(code) => code,
                },
                Err(code) => code,
            }
        }
        other => fail(format!("unknown profile action '{other}'")),
    }
}

fn telemetry_command(client: &mut Client, rest: &[String]) -> i32 {
    if rest.first().map(String::as_str) == Some("source") {
        let Some(name) = rest.get(1) else {
            return fail("telemetry source needs a name");
        };
        return match client.request("set_telemetry", json!({"source": name})) {
            Ok(_) => {
                println!("telemetry source: {name}");
                0
            }
            Err(e) => fail(e),
        };
    }
    match client.request("telemetry", Value::Null) {
        Ok(v) => {
            println!("source    : {}", v["source"].as_str().unwrap_or("none"));
            println!(
                "status    : {}",
                if v["valid"].as_bool().unwrap_or(false) {
                    "live"
                } else if v["connected"].as_bool().unwrap_or(false) {
                    "no flight"
                } else {
                    "offline"
                }
            );
            let err = v["error"].as_str().unwrap_or("");
            if !err.is_empty() {
                println!("error     : {err}");
            }
            if v["valid"].as_bool().unwrap_or(false) {
                println!("\nvalues");
                if let Some(values) = v["values"].as_object() {
                    for (k, val) in values {
                        println!("  {} {}", pad(k, 10), val);
                    }
                }
                println!("\nmfd");
                for line in v["lines"].as_array().cloned().unwrap_or_default() {
                    println!("  |{}|", pad(line.as_str().unwrap_or(""), 16));
                }
            }
            0
        }
        Err(e) => fail(e),
    }
}

fn settings_command(client: &mut Client, rest: &[String]) -> i32 {
    if rest.len() >= 2 {
        let key = &rest[0];
        let value = &rest[1];
        let parsed = match value.as_str() {
            "on" | "true" | "1" => json!(true),
            "off" | "false" | "0" => json!(false),
            other => json!(other),
        };
        let mut payload = serde_json::Map::new();
        payload.insert(key.clone(), parsed);
        return match client.request("set_settings", Value::Object(payload)) {
            Ok(v) => {
                println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
                0
            }
            Err(e) => fail(e),
        };
    }
    match client.request("get_settings", Value::Null) {
        Ok(v) => {
            println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
            0
        }
        Err(e) => fail(e),
    }
}

fn diagnostics_command(client: &mut Client) -> i32 {
    let checks = match client.request("diagnostics", Value::Null) {
        Ok(v) => v,
        Err(e) => return fail(e),
    };
    println!("Diagnosis");
    for check in checks["checks"].as_array().cloned().unwrap_or_default() {
        let level = check["level"].as_str().unwrap_or("ok");
        let mark = match level {
            "fail" => "[FAIL]",
            "warn" => "[warn]",
            _ => "[ ok ]",
        };
        println!(
            "  {mark} {} {}",
            pad(check["name"].as_str().unwrap_or(""), 22),
            check["detail"].as_str().unwrap_or("")
        );
    }
    if let Ok(state) = client.request("get_state", Value::Null) {
        if state["drift"]["samples"].as_u64().unwrap_or(0) > 0 {
            println!("\nRest position");
            if let Some(axes) = state["drift"]["axes"].as_object() {
                for (name, d) in axes {
                    println!(
                        "  {} offset {:.1}%  jitter {:.1}%",
                        pad(name, 10),
                        d["offset"].as_f64().unwrap_or(0.0) * 100.0,
                        d["jitter"].as_f64().unwrap_or(0.0) * 100.0
                    );
                }
            }
        }
    }
    0
}

fn drift_command(client: &mut Client, rest: &[String]) -> i32 {
    let seconds = rest
        .first()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(5)
        .max(1);
    if let Err(e) = client.request("drift", json!({"op": "start"})) {
        return fail(e);
    }
    println!("Measuring for {seconds} s, keep the stick still...");
    let _ = std::io::stdout().flush();
    std::thread::sleep(Duration::from_secs(seconds));
    if let Err(e) = client.request("drift", json!({"op": "stop"})) {
        return fail(e);
    }
    let state = match client.request("get_state", Value::Null) {
        Ok(v) => v,
        Err(e) => return fail(e),
    };
    let drift = &state["drift"];
    println!("samples: {}", drift["samples"].as_u64().unwrap_or(0));
    if let Some(axes) = drift["axes"].as_object() {
        for (name, d) in axes {
            let offset = d["offset"].as_f64().unwrap_or(0.0);
            let centred = matches!(name.as_str(), "x" | "y" | "twist");
            print!("  {}", pad(name, 10));
            if centred {
                let verdict = if offset.abs() > 0.08 {
                    "needs correction"
                } else if offset.abs() > 0.03 {
                    "slight drift"
                } else {
                    "centred"
                };
                print!(
                    "rest {:+.1}%  jitter {:.1}%  {verdict}",
                    offset * 100.0,
                    d["jitter"].as_f64().unwrap_or(0.0) * 100.0
                );
            } else {
                print!(
                    "position {:.1}%  jitter {:.1}%",
                    d["mean"].as_f64().unwrap_or(0.0) * 100.0,
                    d["jitter"].as_f64().unwrap_or(0.0) * 100.0
                );
            }
            println!();
        }
    }
    0
}

fn watch_command(rest: &[String]) -> i32 {
    let stream = rest.iter().any(|a| a == "--stream");
    let mut client = match Client::connect_default() {
        Ok(c) => c,
        Err(e) => return fail(e),
    };
    if let Err(e) = client.subscribe(stream) {
        return fail(e);
    }
    println!("Streaming state (Ctrl-C to stop)");
    loop {
        match client.next_event() {
            Ok(x52_core::ipc::ServerEvent::State(state)) => {
                println!(
                    "mode={} shift={} page={} thr={:.0}%  [{}]",
                    state.mode,
                    if state.shift { "on " } else { "off" },
                    pad(&state.page, 9),
                    state.axes.get("throttle").copied().unwrap_or(0.0) * 100.0,
                    state.mfd[0]
                );
            }
            Ok(x52_core::ipc::ServerEvent::Input(frame)) => {
                println!(
                    "input x={} y={} thr={} buttons={:#x} hat={}",
                    frame.a[0], frame.a[1], frame.a[3], frame.b, frame.h
                );
            }
            Ok(x52_core::ipc::ServerEvent::Action(action)) => {
                println!("action {action:?}");
            }
            Ok(x52_core::ipc::ServerEvent::Notice { level, message }) => {
                println!("[{level}] {message}");
            }
            Err(e) => return fail(e),
        }
    }
}
