// SPDX-License-Identifier: BSD-3-Clause
//!
//! x52-service: the process that owns the hardware.
//!
//! It runs as a Windows Service (Session 0) and talks to the panel and the CLI
//! over a named pipe. `run` starts the same daemon in the foreground for
//! debugging.

#![cfg_attr(not(debug_assertions), windows_subsystem = "console")]

mod daemon;
mod device;
mod pipe;

use std::ffi::OsString;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use windows_service::service::{
    ServiceAccess, ServiceControl, ServiceControlAccept, ServiceErrorControl, ServiceExitCode,
    ServiceInfo, ServiceStartType, ServiceState, ServiceStatus, ServiceType,
};
use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};
use windows_service::{define_windows_service, service_dispatcher};

use x52_core::{paths, profile::Profile};

const SERVICE_NAME: &str = "x52pro-service";
const DISPLAY_NAME: &str = "X52 Pro HOTAS Service";
const DESCRIPTION: &str =
    "Owns the Logitech/Saitek X52 Pro, runs the profile engine and serves the control panel.";

/// Profiles compiled in, so a fresh install has something to load even if the
/// installer only drops the executable.
const DEFAULT_PROFILE: &str = include_str!("../../../profiles/Default.json");
const DEMO_PROFILE: &str = include_str!("../../../profiles/Demo.json");

define_windows_service!(ffi_service_main, service_main);

/// One instance only: two services would open the same device and fight over the
/// pipe name. The handle is intentionally leaked for the process lifetime.
fn acquire_single_instance() -> bool {
    use windows_sys::Win32::Foundation::ERROR_ALREADY_EXISTS;
    use windows_sys::Win32::System::Threading::CreateMutexW;

    let name: Vec<u16> = "Global\\x52pro-service\0".encode_utf16().collect();
    unsafe {
        let handle = CreateMutexW(std::ptr::null(), 1, name.as_ptr());
        if handle.is_null() {
            return true; // cannot tell; let the SCM decide
        }
        windows_sys::Win32::Foundation::GetLastError() != ERROR_ALREADY_EXISTS
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("install") => exit_with(run_install()),
        Some("uninstall") => exit_with(run_uninstall()),
        Some("start") => exit_with(run_control_start()),
        Some("stop") => exit_with(run_control_stop()),
        Some("status") => exit_with(print_status()),
        Some("run") => {
            init_console_logging();
            if !acquire_single_instance() {
                eprintln!("x52-service: another instance is already running");
                exit_with(3);
            }
            exit_with(run_console())
        }
        Some("--help") | Some("-h") | Some("help") => {
            println!("{USAGE}");
            exit_with(0)
        }
        Some(other) => {
            eprintln!("x52-service: unknown command '{other}'\n\n{USAGE}");
            exit_with(2)
        }
        None => {
            if !acquire_single_instance() {
                exit_with(3);
            }
            // Started by the SCM.
            match service_dispatcher::start(SERVICE_NAME, ffi_service_main) {
                Ok(()) => exit_with(0),
                Err(e) => {
                    eprintln!("x52-service: not started by the service manager ({e}).");
                    eprintln!("Run `x52-service run` for a foreground instance.\n\n{USAGE}");
                    exit_with(1)
                }
            }
        }
    }
}

const USAGE: &str = "\
x52-service - X52 Pro HOTAS service

Usage: x52-service <command>

Commands:
  run         run in the foreground (debugging)
  install     register the Windows service (needs an elevated shell)
  uninstall   remove the Windows service
  start       start the installed service
  stop        stop the installed service
  status      show the service state

With no command the process expects to be started by the service manager.";

fn exit_with(code: i32) -> ! {
    std::process::exit(code)
}

fn ensure_data_dir() {
    let dir = paths::profile_directory();
    if let Err(e) = std::fs::create_dir_all(&dir) {
        eprintln!("x52-service: cannot create {}: {e}", dir.display());
        return;
    }
    for (name, body) in [("Default", DEFAULT_PROFILE), ("Demo", DEMO_PROFILE)] {
        let path = dir.join(format!("{name}.json"));
        if path.exists() {
            continue;
        }
        // Validate before shipping it, so a broken build fails loudly here
        // rather than in the panel.
        if let Err(e) = Profile::from_json_string(body) {
            eprintln!("x52-service: built-in profile {name} is invalid: {e}");
            continue;
        }
        if let Err(e) = std::fs::write(&path, body) {
            eprintln!("x52-service: cannot seed {}: {e}", path.display());
        }
    }
}

fn init_console_logging() {
    let _ = env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"))
        .format_timestamp_millis()
        .try_init();
}

fn init_service_logging() {
    let dir = paths::data_dir();
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("service.log");
    match std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        Ok(file) => {
            let _ =
                env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"))
                    .format_timestamp_millis()
                    .target(env_logger::Target::Pipe(Box::new(file)))
                    .try_init();
        }
        Err(_) => {
            // No log file: better to run without logs than not at all.
        }
    }
}

fn run_console() -> i32 {
    ensure_data_dir();
    let stop = Arc::new(AtomicBool::new(false));

    install_console_handler();
    {
        let stop = stop.clone();
        std::thread::Builder::new()
            .name("x52-ctrl".into())
            .spawn(move || loop {
                if CONSOLE_STOP.load(Ordering::SeqCst) {
                    stop.store(true, Ordering::SeqCst);
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            })
            .ok();
    }

    match daemon::Daemon::new(stop) {
        Ok(mut d) => {
            println!("x52-service: running in the foreground (Ctrl-C to stop)");
            d.run()
        }
        Err(e) => {
            eprintln!("x52-service: {e}");
            1
        }
    }
}

static CONSOLE_STOP: AtomicBool = AtomicBool::new(false);

unsafe extern "system" fn console_ctrl_handler(_ctrl_type: u32) -> i32 {
    CONSOLE_STOP.store(true, Ordering::SeqCst);
    1
}

fn install_console_handler() {
    unsafe {
        windows_sys::Win32::System::Console::SetConsoleCtrlHandler(
            Some(console_ctrl_handler),
            windows_sys::Win32::Foundation::TRUE,
        );
    }
}

// ---------------------------------------------------------------------------
// SCM side
// ---------------------------------------------------------------------------

fn service_main(_args: Vec<OsString>) {
    init_service_logging();
    ensure_data_dir();

    let stop = Arc::new(AtomicBool::new(false));
    let handler_stop = stop.clone();

    let event_handler = move |control| -> ServiceControlHandlerResult {
        match control {
            ServiceControl::Stop | ServiceControl::Shutdown => {
                handler_stop.store(true, Ordering::SeqCst);
                ServiceControlHandlerResult::NoError
            }
            ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
            _ => ServiceControlHandlerResult::NotImplemented,
        }
    };

    let status_handle = match service_control_handler::register(SERVICE_NAME, event_handler) {
        Ok(h) => h,
        Err(e) => {
            log::error!("cannot register the control handler: {e}");
            return;
        }
    };

    let running = ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: ServiceState::Running,
        controls_accepted: ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN,
        exit_code: ServiceExitCode::Win32(0),
        checkpoint: 0,
        wait_hint: Duration::default(),
        process_id: None,
    };
    if let Err(e) = status_handle.set_service_status(running) {
        log::error!("cannot report Running: {e}");
        return;
    }

    let code = match daemon::Daemon::new(stop) {
        Ok(mut d) => d.run(),
        Err(e) => {
            log::error!("startup failed: {e}");
            1
        }
    };

    let stopped = ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: ServiceState::Stopped,
        controls_accepted: ServiceControlAccept::empty(),
        exit_code: ServiceExitCode::Win32(code as u32),
        checkpoint: 0,
        wait_hint: Duration::default(),
        process_id: None,
    };
    let _ = status_handle.set_service_status(stopped);
}

fn manager(access: ServiceManagerAccess) -> Result<ServiceManager, String> {
    ServiceManager::local_computer(None::<&str>, access).map_err(|e| e.to_string())
}

fn run_install() -> i32 {
    let manager =
        match manager(ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE) {
            Ok(m) => m,
            Err(e) => {
                eprintln!("x52-service: cannot open the service manager: {e}");
                eprintln!("Run this from an elevated shell.");
                return 1;
            }
        };

    let exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("x52-service: cannot locate the executable: {e}");
            return 1;
        }
    };

    let info = ServiceInfo {
        name: OsString::from(SERVICE_NAME),
        display_name: OsString::from(DISPLAY_NAME),
        service_type: ServiceType::OWN_PROCESS,
        start_type: ServiceStartType::AutoStart,
        error_control: ServiceErrorControl::Normal,
        executable_path: exe,
        launch_arguments: Vec::new(),
        dependencies: Vec::new(),
        account_name: None,
        account_password: None,
    };

    match manager.create_service(&info, ServiceAccess::CHANGE_CONFIG) {
        Ok(service) => {
            let _ = service.set_description(DESCRIPTION);
            println!("installed {SERVICE_NAME} (automatic start)");
            0
        }
        Err(e) => {
            eprintln!("x52-service: install failed: {e}");
            1
        }
    }
}

fn run_uninstall() -> i32 {
    let manager = match manager(ServiceManagerAccess::CONNECT) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("x52-service: {e}");
            return 1;
        }
    };
    match manager.open_service(SERVICE_NAME, ServiceAccess::DELETE | ServiceAccess::STOP) {
        Ok(service) => {
            let _ = service.stop();
            let _ = service.query_status();
            std::thread::sleep(Duration::from_millis(300));
            match service.delete() {
                Ok(()) => {
                    println!("removed {SERVICE_NAME}");
                    0
                }
                Err(e) => {
                    eprintln!("x52-service: delete failed: {e}");
                    1
                }
            }
        }
        Err(e) => {
            eprintln!("x52-service: {e}");
            1
        }
    }
}

fn run_control_start() -> i32 {
    let manager = match manager(ServiceManagerAccess::CONNECT) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("x52-service: {e}");
            return 1;
        }
    };
    let service = match manager.open_service(SERVICE_NAME, ServiceAccess::START) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("x52-service: {e}");
            return 1;
        }
    };
    match service.start(&Vec::<OsString>::new()) {
        Ok(()) => {
            println!("started {SERVICE_NAME}");
            0
        }
        Err(e) => {
            eprintln!("x52-service: start failed: {e}");
            1
        }
    }
}

fn run_control_stop() -> i32 {
    let manager = match manager(ServiceManagerAccess::CONNECT) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("x52-service: {e}");
            return 1;
        }
    };
    let service = match manager.open_service(SERVICE_NAME, ServiceAccess::STOP) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("x52-service: {e}");
            return 1;
        }
    };
    match service.stop() {
        Ok(_) => {
            println!("stopped {SERVICE_NAME}");
            0
        }
        Err(e) => {
            eprintln!("x52-service: stop failed: {e}");
            1
        }
    }
}

fn print_status() -> i32 {
    let manager = match manager(ServiceManagerAccess::CONNECT) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("x52-service: {e}");
            return 1;
        }
    };
    match manager.open_service(SERVICE_NAME, ServiceAccess::QUERY_STATUS) {
        Ok(service) => match service.query_status() {
            Ok(status) => {
                println!("{SERVICE_NAME}: {:?}", status.current_state);
                0
            }
            Err(e) => {
                eprintln!("x52-service: {e}");
                1
            }
        },
        Err(e) => {
            eprintln!("x52-service: {e}");
            1
        }
    }
}
