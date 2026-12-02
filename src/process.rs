//! Spawning and IO pumping for host child processes. The types here are
//! tauri-free so they can be integration-tested without an AppHandle.

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};

use rust_glass_ipc::{HostInput, HostOutput, parse_output, to_line};

/// What a host child reports over its lifetime.
#[derive(Debug)]
pub enum ChildEvent {
    /// First frame presented; the window is up.
    Ready,
    /// A user event emitted by the scene.
    Event { name: String, data: serde_json::Value },
    /// An error reported by the host (protocol error, panic, ...).
    Error { message: String },
    /// The process exited. `clean` means exit code 0.
    Exited { clean: bool },
}

type Callback = Arc<Mutex<Box<dyn Fn(ChildEvent) + Send>>>;

fn emit(cb: &Callback, ev: ChildEvent) {
    if let Ok(f) = cb.lock() {
        f(ev);
    }
}

/// A running host process. Reader/wait/stderr threads are internal.
/// Dropping it means "I don't care anymore": stdin closes and the process is
/// killed. Normal shutdown is: send Close, wait for Exited, then drop.
pub struct HostChild {
    child: Arc<Mutex<Child>>,
    stdin: Option<ChildStdin>,
}

impl HostChild {
    /// Spawns `bin`, writes the init line for `scene` with `payload`, and
    /// starts the IO threads. `on_output` runs on internal threads and must
    /// not block.
    pub fn spawn(
        bin: &Path,
        scene: &str,
        payload: serde_json::Value,
        on_output: Box<dyn Fn(ChildEvent) + Send>,
    ) -> Result<HostChild, String> {
        let mut spawned = Command::new(bin)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("failed to spawn '{}': {e}", bin.display()))?;

        let mut stdin = spawned.stdin.take().ok_or("stdin was not piped")?;
        let stdout = spawned.stdout.take().ok_or("stdout was not piped")?;
        let stderr = spawned.stderr.take().ok_or("stderr was not piped")?;

        // The init line must be the first thing on stdin.
        let line = to_line(&HostInput::init(scene, payload));
        stdin.write_all(line.as_bytes()).map_err(|e| format!("failed to write init: {e}"))?;
        stdin.flush().map_err(|e| format!("failed to write init: {e}"))?;

        let cb: Callback = Arc::new(Mutex::new(on_output));

        // stderr → log.
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines() {
                match line {
                    Ok(l) if !l.trim().is_empty() => log::info!("rust-glass host: {l}"),
                    Ok(_) => {}
                    Err(_) => return,
                }
            }
        });

        // stdout → protocol events.
        std::thread::spawn({
            let cb = cb.clone();
            move || {
                for line in BufReader::new(stdout).lines() {
                    let Ok(line) = line else { break };
                    if line.trim().is_empty() {
                        continue;
                    }
                    match parse_output(&line) {
                        Ok(HostOutput::Ready { .. }) => emit(&cb, ChildEvent::Ready),
                        Ok(HostOutput::Event { name, data, .. }) => emit(&cb, ChildEvent::Event { name, data }),
                        Ok(HostOutput::Error { message, .. }) => emit(&cb, ChildEvent::Error { message }),
                        Err(_) => log::warn!("ignoring non-protocol stdout from host: {line}"),
                    }
                }
            }
        });

        // Process exit → Exited, exactly once. The wait thread polls
        // try_wait and only holds the child lock for each poll — holding it
        // across a blocking wait() would deadlock kill() and Drop.
        let child = Arc::new(Mutex::new(spawned));
        std::thread::spawn({
            let child = child.clone();
            move || {
                let clean = loop {
                    let poll = child.lock().map_err(|_| ()).and_then(|mut c| c.try_wait().map_err(|_| ()));
                    match poll {
                        Ok(Some(status)) => break status.success(),
                        Ok(None) => std::thread::sleep(std::time::Duration::from_millis(15)),
                        Err(()) => break false,
                    }
                };
                emit(&cb, ChildEvent::Exited { clean });
            }
        });

        Ok(HostChild { child, stdin: Some(stdin) })
    }

    /// Writes one protocol message to the host.
    pub fn send(&mut self, msg: &HostInput) -> Result<(), String> {
        let stdin = self.stdin.as_mut().ok_or("stdin is closed")?;
        let line = to_line(msg);
        stdin.write_all(line.as_bytes()).map_err(|e| format!("write failed: {e}"))?;
        stdin.flush().map_err(|e| format!("write failed: {e}"))
    }

    /// Closes stdin without exiting — simulates parent death for tests.
    pub fn close_stdin(&mut self) {
        self.stdin.take();
    }

    /// Kills the process. The exit is still reported as Exited { clean: false }.
    pub fn kill(&mut self) {
        if let Ok(mut c) = self.child.lock() {
            let _ = c.kill();
        }
    }
}

impl Drop for HostChild {
    fn drop(&mut self) {
        // Closing stdin asks the host to exit; kill if it doesn't get the hint.
        self.stdin.take();
        if let Ok(mut c) = self.child.lock() {
            let _ = c.kill();
        }
    }
}

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use tauri::{AppHandle, Emitter, Runtime};

/// Per-window bookkeeping.
pub(crate) struct WindowEntry {
    child: HostChild,
}

/// Shared map of live windows; cloned into each window's event callback so the
/// entry is removed when the process exits.
pub(crate) type WindowMap = Arc<Mutex<HashMap<String, WindowEntry>>>;

/// The plugin's managed state: all live host processes.
pub(crate) struct GlassState<R: Runtime> {
    host_binary: Option<std::path::PathBuf>,
    windows: WindowMap,
    next_id: AtomicU64,
    // fn() -> R keeps GlassState Send + Sync regardless of R, which
    // tauri's state management requires. The marker is type-level only.
    _r: std::marker::PhantomData<fn() -> R>,
}

impl<R: Runtime> GlassState<R> {
    pub(crate) fn new(host_binary: Option<std::path::PathBuf>) -> Self {
        Self {
            host_binary,
            windows: Arc::new(Mutex::new(HashMap::new())),
            next_id: AtomicU64::new(1),
            _r: std::marker::PhantomData,
        }
    }

    /// Spawns a host, wires its events to the app, waits for `ready`.
    pub(crate) async fn open(
        &self,
        app: &AppHandle<R>,
        scene: &str,
        payload: serde_json::Value,
    ) -> Result<String, String> {
        let bin = crate::resolve::resolve_host_binary(self.host_binary.as_deref())?;
        let id = format!("glass-{}", self.next_id.fetch_add(1, Ordering::Relaxed));

        // The oneshot resolves open() when Ready (or an error/exit) arrives.
        let (ready_tx, ready_rx) = tokio::sync::oneshot::channel::<Result<(), String>>();
        let ready_tx = Arc::new(Mutex::new(Some(ready_tx)));

        let on_output = {
            let app = app.clone();
            let id = id.clone();
            let windows = self.windows.clone();
            Box::new(move |ev: ChildEvent| {
                let complete = |result: Result<(), String>| {
                    if let Ok(mut slot) = ready_tx.lock() {
                        if let Some(tx) = slot.take() {
                            let _ = tx.send(result);
                        }
                    }
                };
                match ev {
                    ChildEvent::Ready => {
                        complete(Ok(()));
                        let _ = app.emit("rust-glass://ready", serde_json::json!({ "id": id }));
                    }
                    ChildEvent::Event { name, data } => {
                        let _ = app.emit(
                            "rust-glass://event",
                            serde_json::json!({ "id": id, "name": name, "data": data }),
                        );
                    }
                    ChildEvent::Error { message } => {
                        complete(Err(format!("host error: {message}")));
                        let _ = app.emit(
                            "rust-glass://error",
                            serde_json::json!({ "id": id, "message": message }),
                        );
                    }
                    ChildEvent::Exited { clean } => {
                        complete(Err("host exited before it was ready".into()));
                        let _ = app.emit(
                            "rust-glass://closed",
                            serde_json::json!({ "id": id, "clean": clean }),
                        );
                        if let Ok(mut w) = windows.lock() {
                            w.remove(&id);
                        }
                    }
                }
            }) as Box<dyn Fn(ChildEvent) + Send>
        };

        let child = HostChild::spawn(&bin, scene, payload, on_output)?;
        self.windows.lock().map_err(|_| "state poisoned")?.insert(id.clone(), WindowEntry { child });

        match tokio::time::timeout(Duration::from_secs(10), ready_rx).await {
            Ok(Ok(Ok(()))) => Ok(id),
            Ok(Ok(Err(e))) => {
                self.remove(&id);
                Err(e)
            }
            Ok(Err(_)) => {
                self.remove(&id);
                Err("host died during startup".into())
            }
            Err(_) => {
                self.remove(&id);
                Err("timed out waiting for the glass window".into())
            }
        }
    }

    pub(crate) fn send(&self, id: &str, msg: &HostInput) -> Result<(), String> {
        let mut windows = self.windows.lock().map_err(|_| "state poisoned")?;
        let entry = windows.get_mut(id).ok_or_else(|| format!("no glass window '{id}'"))?;
        entry.child.send(msg)
    }

    pub(crate) fn remove(&self, id: &str) {
        if let Ok(mut windows) = self.windows.lock() {
            windows.remove(id);
        }
    }

    pub(crate) fn list(&self) -> Vec<String> {
        self.windows.lock().map(|w| w.keys().cloned().collect()).unwrap_or_default()
    }

    pub(crate) fn kill_all(&self) {
        if let Ok(mut windows) = self.windows.lock() {
            for (_, mut entry) in windows.drain() {
                entry.child.kill();
            }
        }
    }
}
