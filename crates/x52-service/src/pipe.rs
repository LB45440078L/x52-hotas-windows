// SPDX-License-Identifier: BSD-3-Clause
//!
//! Named-pipe IPC server.
//!
//! One accept thread creates pipe instances in a loop; each connection gets a
//! reader thread (requests) and a writer thread (replies and events), so the
//! daemon loop never blocks on a slow client.
//!
//! The pipe is created with a security descriptor that lets any authenticated
//! user of the machine talk to it: the service runs as LocalSystem and the panel
//! runs in the interactive session, so the default DACL (SYSTEM + Administrators
//! only) would lock the panel out.

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use serde_json::Value;
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, LocalFree, ERROR_PIPE_CONNECTED, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW;
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::Storage::FileSystem::{ReadFile, WriteFile, PIPE_ACCESS_DUPLEX};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PeekNamedPipe, PIPE_READMODE_BYTE,
    PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};

/// SYSTEM and Administrators full control; authenticated users read/write.
const SDDL: &str = "D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGW;;;AU)";
const SDDL_REVISION_1: u32 = 1;
const BUFFER_SIZE: u32 = 64 * 1024;
/// Drop a client that stops reading rather than growing without bound.
const MAX_QUEUED: usize = 256;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

struct OwnedHandle(HANDLE);

// SAFETY: a pipe handle is a kernel object handle, valid from any thread.
unsafe impl Send for OwnedHandle {}
unsafe impl Sync for OwnedHandle {}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        unsafe {
            if self.0 != INVALID_HANDLE_VALUE && !self.0.is_null() {
                CloseHandle(self.0);
            }
        }
    }
}

struct Security {
    sa: SECURITY_ATTRIBUTES,
    _descriptor: *mut c_void,
}

// SAFETY: the descriptor is allocated once at startup, never mutated, and only
// read by the kernel while creating pipe instances.
unsafe impl Send for Security {}
unsafe impl Sync for Security {}

impl Security {
    fn new() -> Result<Self, String> {
        let sddl = wide(SDDL);
        let mut descriptor: *mut c_void = std::ptr::null_mut();
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 || descriptor.is_null() {
            return Err(format!(
                "ConvertStringSecurityDescriptor failed: {}",
                unsafe { GetLastError() }
            ));
        }
        let sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        Ok(Self {
            sa,
            _descriptor: descriptor,
        })
    }
}

impl Drop for Security {
    fn drop(&mut self) {
        unsafe {
            if !self._descriptor.is_null() {
                LocalFree(self._descriptor);
            }
        }
    }
}

/// A request or lifecycle notice coming from the pipe layer.
pub enum Incoming {
    /// A client connected; the sender is its outbound queue.
    Connected(u64, SyncSender<Vec<u8>>),
    Request(u64, Value),
    /// Either end closed; the daemon should forget the client.
    Closed(u64),
}

impl std::fmt::Debug for Incoming {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Incoming::Connected(id, _) => write!(f, "Connected({id})"),
            Incoming::Request(id, v) => write!(f, "Request({id}, {v})"),
            Incoming::Closed(id) => write!(f, "Closed({id})"),
        }
    }
}

#[derive(Default, Clone, Copy)]
pub struct ClientFlags {
    pub subscribed: bool,
    pub stream: bool,
}

pub struct Server {
    name: String,
    rx: Receiver<Incoming>,
    writers: HashMap<u64, SyncSender<Vec<u8>>>,
    flags: HashMap<u64, ClientFlags>,
    stop: Arc<AtomicBool>,
    accept: Option<JoinHandle<()>>,
    security: Arc<Security>,
}

impl Server {
    pub fn bind(stop: Arc<AtomicBool>) -> Result<Self, String> {
        let security = Arc::new(Security::new()?);
        let (tx, rx) = mpsc::channel();
        let name = format!(r"\\.\pipe\{}", x52_core::ipc::PIPE_BASENAME);
        let next_id = Arc::new(AtomicU64::new(1));

        let accept = {
            let name = name.clone();
            let security = security.clone();
            let next_id = next_id.clone();
            let stop = stop.clone();
            let tx = tx.clone();
            thread::Builder::new()
                .name("pipe-accept".into())
                .spawn(move || accept_loop(name, security, next_id, stop, tx))
                .map_err(|e| e.to_string())?
        };

        Ok(Self {
            name,
            rx,
            writers: HashMap::new(),
            flags: HashMap::new(),
            stop,
            accept: Some(accept),
            security,
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Waits up to `timeout` for the next inbound item.
    pub fn next(&self, timeout: Duration) -> Option<Incoming> {
        match self.rx.recv_timeout(timeout) {
            Ok(item) => Some(item),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => None,
        }
    }

    pub fn register(&mut self, id: u64, writer: SyncSender<Vec<u8>>) {
        self.writers.insert(id, writer);
        self.flags.insert(id, ClientFlags::default());
    }

    pub fn forget(&mut self, id: u64) {
        self.writers.remove(&id);
        self.flags.remove(&id);
    }

    pub fn set_flags(&mut self, id: u64, flags: ClientFlags) {
        if let Some(entry) = self.flags.get_mut(&id) {
            *entry = flags;
        }
    }

    pub fn subscriber_count(&self) -> usize {
        self.flags.values().filter(|f| f.subscribed).count()
    }

    /// Queues a line for one client. Drops the client if it has stopped reading.
    pub fn send_to(&mut self, id: u64, value: &Value) {
        let Some(tx) = self.writers.get(&id) else {
            log::warn!(
                "send_to({id}): no such writer (have {:?})",
                self.writers.keys().collect::<Vec<_>>()
            );
            return;
        };
        let mut line = match serde_json::to_vec(value) {
            Ok(v) => v,
            Err(_) => return,
        };
        line.push(b'\n');
        if let Err(TrySendError::Full(_)) = tx.try_send(line) {
            log::warn!("pipe client {id} is not reading; dropping it");
            self.forget(id);
        }
    }

    pub fn broadcast(&mut self, value: &Value, stream_only: bool) {
        let targets: Vec<u64> = self
            .flags
            .iter()
            .filter(|(_, f)| f.subscribed && (!stream_only || f.stream))
            .map(|(id, _)| *id)
            .collect();
        for id in targets {
            self.send_to(id, value);
        }
    }

    pub fn shutdown(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.writers.clear();
        // Nudge any thread blocked in ConnectNamedPipe.
        let path = wide(&self.name);
        unsafe {
            let h = CreateNamedPipeW(
                path.as_ptr(),
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                1,
                BUFFER_SIZE,
                BUFFER_SIZE,
                0,
                &self.security.sa,
            );
            if h != INVALID_HANDLE_VALUE && !h.is_null() {
                ConnectNamedPipe(h, std::ptr::null_mut());
                DisconnectNamedPipe(h);
                CloseHandle(h);
            }
        }
        if let Some(handle) = self.accept.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn create_instance(name: &str, sa: &SECURITY_ATTRIBUTES) -> Result<HANDLE, String> {
    let path = wide(name);
    let handle = unsafe {
        CreateNamedPipeW(
            path.as_ptr(),
            PIPE_ACCESS_DUPLEX,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
            PIPE_UNLIMITED_INSTANCES,
            BUFFER_SIZE,
            BUFFER_SIZE,
            0,
            sa,
        )
    };
    if handle == INVALID_HANDLE_VALUE || handle.is_null() {
        return Err(format!("CreateNamedPipeW failed: {}", unsafe {
            GetLastError()
        }));
    }
    Ok(handle)
}

fn accept_loop(
    name: String,
    security: Arc<Security>,
    next_id: Arc<AtomicU64>,
    stop: Arc<AtomicBool>,
    tx: mpsc::Sender<Incoming>,
) {
    while !stop.load(Ordering::SeqCst) {
        let handle = match create_instance(&name, &security.sa) {
            Ok(h) => h,
            Err(e) => {
                log::error!("pipe: {e}");
                thread::sleep(Duration::from_millis(500));
                continue;
            }
        };

        let connected = unsafe { ConnectNamedPipe(handle, std::ptr::null_mut()) };
        if connected == 0 {
            let err = unsafe { GetLastError() };
            if err != ERROR_PIPE_CONNECTED {
                unsafe { CloseHandle(handle) };
                if stop.load(Ordering::SeqCst) {
                    break;
                }
                continue;
            }
        }

        let id = next_id.fetch_add(1, Ordering::SeqCst);
        let handle = Arc::new(OwnedHandle(handle));

        // One thread serves this client: it polls for inbound bytes and drains
        // the outbound queue. Reading and writing on the same synchronous pipe
        // handle from two threads deadlocks (the pending read owns the file
        // object), so a single thread is both simpler and correct.
        let (wtx, wrx) = mpsc::sync_channel::<Vec<u8>>(MAX_QUEUED);
        if tx.send(Incoming::Connected(id, wtx)).is_err() {
            break;
        }
        let tx = tx.clone();
        let _ = thread::Builder::new()
            .name(format!("pipe-c{id}"))
            .spawn(move || client_loop(handle, id, tx, wrx));
    }
    log::info!("pipe accept loop stopped");
}

fn write_all(handle: HANDLE, data: &[u8]) -> bool {
    let mut sent = 0usize;
    while sent < data.len() {
        let mut written = 0u32;
        let chunk = &data[sent..];
        let ok = unsafe {
            WriteFile(
                handle,
                chunk.as_ptr(),
                chunk.len() as u32,
                &mut written,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 || written == 0 {
            return false;
        }
        sent += written as usize;
    }
    true
}

fn client_loop(
    handle: Arc<OwnedHandle>,
    id: u64,
    tx: mpsc::Sender<Incoming>,
    rx: Receiver<Vec<u8>>,
) {
    let mut buffer = [0u8; 8192];
    let mut pending: Vec<u8> = Vec::new();

    loop {
        // Outbound: replies and events queued by the daemon.
        loop {
            match rx.try_recv() {
                Ok(data) => {
                    if !write_all(handle.0, &data) {
                        let _ = tx.send(Incoming::Closed(id));
                        return;
                    }
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    let _ = tx.send(Incoming::Closed(id));
                    return;
                }
            }
        }

        // Inbound: only read when bytes are actually waiting, so this thread
        // never blocks on the handle.
        let mut available = 0u32;
        let ok = unsafe {
            PeekNamedPipe(
                handle.0,
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                &mut available,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            let _ = tx.send(Incoming::Closed(id));
            return;
        }

        if available > 0 {
            let want = (available as usize).min(buffer.len());
            let mut read = 0u32;
            let ok = unsafe {
                ReadFile(
                    handle.0,
                    buffer.as_mut_ptr(),
                    want as u32,
                    &mut read,
                    std::ptr::null_mut(),
                )
            };
            if ok == 0 || read == 0 {
                let _ = tx.send(Incoming::Closed(id));
                return;
            }
            pending.extend_from_slice(&buffer[..read as usize]);
            while let Some(pos) = pending.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = pending.drain(..=pos).collect();
                let text = String::from_utf8_lossy(&line[..line.len() - 1]).to_string();
                if text.trim().is_empty() {
                    continue;
                }
                match serde_json::from_str::<Value>(&text) {
                    Ok(value) => {
                        log::debug!(
                            "client {id}: {}",
                            text.chars().take(120).collect::<String>()
                        );
                        if tx.send(Incoming::Request(id, value)).is_err() {
                            return;
                        }
                    }
                    Err(e) => {
                        let err = x52_core::ipc::reply_err(None, format!("bad json: {e}"));
                        let line = match serde_json::to_vec(&err) {
                            Ok(mut v) => {
                                v.push(b'\n');
                                v
                            }
                            Err(_) => continue,
                        };
                        if !write_all(handle.0, &line) {
                            let _ = tx.send(Incoming::Closed(id));
                            return;
                        }
                    }
                }
            }
            if pending.len() > (1 << 20) {
                pending.clear();
            }
            continue;
        }

        thread::sleep(Duration::from_millis(2));
    }
}
