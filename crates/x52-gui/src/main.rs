// SPDX-License-Identifier: BSD-3-Clause
//!
//! X52 Pro control panel.
//!
//! The window is a thin view over the service: every mutation goes over the
//! named pipe, and the service's event stream is re-emitted to the webview.
//! This process is also the session agent - it replays the engine's key, mouse,
//! wheel and exec actions with SendInput, which the service cannot do from
//! Session 0.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod inject;

use std::time::Duration;

use serde_json::{json, Value};
use tauri::{Emitter, Manager};
use x52_core::ipc::{Client, ServerEvent};

// ---------------------------------------------------------------------------
// IPC bridge
// ---------------------------------------------------------------------------

fn call(cmd: &str, args: Value) -> Result<Value, String> {
    let mut client = Client::connect_default().map_err(|e| e.to_string())?;
    client.request(cmd, args).map_err(|e| e.to_string())
}

#[tauri::command]
async fn service_call(cmd: String, args: Option<Value>) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        call(&cmd, args.unwrap_or_else(|| json!({})))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn service_state() -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(|| call("get_state", Value::Null))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
fn app_info() -> Value {
    json!({
        "version": env!("CARGO_PKG_VERSION"),
        "core": x52_core::VERSION,
        "service_pipe": x52_core::ipc::PIPE_NAME,
        "profiles": x52_core::paths::profile_directory().display().to_string(),
        "data": x52_core::paths::data_dir().display().to_string(),
        "firmware_tested": format!("{:04x}", x52_core::TESTED_FIRMWARE),
    })
}

#[tauri::command]
fn quit(app: tauri::AppHandle) {
    app.exit(0);
}

#[tauri::command]
async fn check_update(app: tauri::AppHandle) -> Result<Value, String> {
    use tauri_plugin_updater::UpdaterExt;
    let updater = app.updater().map_err(|e| e.to_string())?;
    match updater.check().await {
        Ok(Some(update)) => Ok(json!({
            "available": true,
            "version": update.version,
            "notes": update.body.unwrap_or_default(),
        })),
        Ok(None) => Ok(json!({ "available": false })),
        Err(e) => Err(e.to_string()),
    }
}

#[tauri::command]
async fn install_update(app: tauri::AppHandle) -> Result<Value, String> {
    use tauri_plugin_updater::UpdaterExt;
    let updater = app.updater().map_err(|e| e.to_string())?;
    let Some(update) = updater.check().await.map_err(|e| e.to_string())? else {
        return Ok(json!({ "installed": false, "reason": "no update available" }));
    };
    update
        .download_and_install(|_chunk, _total| {}, || {})
        .await
        .map_err(|e| e.to_string())?;
    Ok(json!({ "installed": true, "version": update.version }))
}

// ---------------------------------------------------------------------------
// Service event stream -> webview + session agent
// ---------------------------------------------------------------------------

fn spawn_stream(app: tauri::AppHandle) {
    std::thread::Builder::new()
        .name("x52-panel-stream".into())
        .spawn(move || {
            loop {
                match Client::connect_default() {
                    Ok(mut client) => {
                        let _ = app.emit("service", json!({ "connected": true }));
                        if client.subscribe(true).is_err() {
                            let _ = app.emit("service", json!({ "connected": false }));
                            std::thread::sleep(Duration::from_secs(1));
                            continue;
                        }
                        loop {
                            match client.next_event() {
                                Ok(ServerEvent::State(state)) => {
                                    let _ = app.emit("state", state);
                                }
                                Ok(ServerEvent::Input(frame)) => {
                                    let _ = app.emit("input", frame);
                                }
                                Ok(ServerEvent::Action(action)) => {
                                    inject::execute(&action);
                                    let _ = app.emit(
                                        "action",
                                        json!({ "text": inject::describe(&action) }),
                                    );
                                }
                                Ok(ServerEvent::Notice { level, message }) => {
                                    let _ = app.emit(
                                        "notice",
                                        json!({ "level": level, "message": message }),
                                    );
                                }
                                Err(_) => break,
                            }
                        }
                        let _ = app.emit("service", json!({ "connected": false }));
                    }
                    Err(e) => {
                        let _ = app.emit(
                            "service",
                            json!({ "connected": false, "error": e.to_string() }),
                        );
                    }
                }
                std::thread::sleep(Duration::from_secs(2));
            }
        })
        .ok();
}

// ---------------------------------------------------------------------------
// App
// ---------------------------------------------------------------------------

/// Locates the service binary that ships beside the panel.
fn service_exe() -> Result<std::path::PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| format!("cannot resolve the panel path: {e}"))?;
    let dir = exe.parent().ok_or("the panel has no parent directory")?;
    let candidate = dir.join("x52-service.exe");
    if candidate.exists() {
        return Ok(candidate);
    }
    Err(format!("x52-service.exe is not next to the panel ({}). Reinstall the app.", dir.display()))
}

/// Installs, starts, stops or removes the Windows service.
///
/// Service control needs administrator rights, and the panel deliberately does
/// not run elevated, so the work is handed to an elevated child via `runas`.
/// Windows shows its own consent prompt; nothing here tries to bypass it.
#[tauri::command]
async fn service_manage(action: String, elevate: Option<bool>) -> Result<String, String> {
    let verb = match action.as_str() {
        "install" | "start" | "stop" | "uninstall" => action.clone(),
        other => return Err(format!("unsupported service action: {other}")),
    };
    let exe = service_exe()?;

    if elevate.unwrap_or(true) {
        let script = format!(
            "$p = Start-Process -FilePath '{}' -ArgumentList '{}' -Verb RunAs -Wait -PassThru; exit $p.ExitCode",
            exe.display(),
            verb
        );
        let status = std::process::Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .status()
            .map_err(|e| format!("cannot start the elevated helper: {e}"))?;
        return if status.success() {
            Ok(format!("{verb}: ok"))
        } else {
            Err(format!("{verb} did not complete ({}). If the consent prompt was dismissed, nothing changed.", status))
        };
    }

    let out = std::process::Command::new(&exe)
        .arg(&verb)
        .output()
        .map_err(|e| format!("cannot run the service binary: {e}"))?;
    if out.status.success() {
        Ok(format!("{verb}: ok"))
    } else {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
        Err(if stderr.is_empty() { stdout } else { stderr })
    }
}

fn main() {
    let _ = env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"))
        .format_timestamp_millis()
        .try_init();

    tauri::Builder::default()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .invoke_handler(tauri::generate_handler![
            service_call,
            service_state,
            service_manage,
            app_info,
            check_update,
            install_update,
            quit
        ])
        .setup(|app| {
            build_tray(app.handle())?;
            spawn_stream(app.handle().clone());

            // Start hidden when the user asked for it and the service says so.
            let handle = app.handle().clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(400));
                if let Ok(settings) = call("get_settings", Value::Null) {
                    if settings["start_minimized"].as_bool().unwrap_or(false) {
                        if let Some(window) = handle.get_webview_window("main") {
                            let _ = window.hide();
                        }
                    }
                }
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            // Closing the window hides the panel: the tray keeps the session
            // agent alive so button remapping keeps working.
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .run(tauri::generate_context!())
        .expect("error while running the panel");
}

fn build_tray(app: &tauri::AppHandle) -> tauri::Result<()> {
    use tauri::menu::{Menu, MenuItem};
    use tauri::tray::TrayIconBuilder;

    let show = MenuItem::with_id(app, "show", "Show panel", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &quit])?;

    let mut builder = TrayIconBuilder::with_id("main")
        .tooltip("X52 Pro Control")
        .menu(&menu)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "show" => {
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.show();
                    let _ = window.set_focus();
                }
            }
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let tauri::tray::TrayIconEvent::DoubleClick { .. } = event {
                if let Some(window) = tray.app_handle().get_webview_window("main") {
                    let _ = window.show();
                    let _ = window.set_focus();
                }
            }
        });

    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    Ok(())
}
