//! Window registry and lifecycle state for running host processes.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rust_glass_ipc::HostInput;
use tauri::{AppHandle, Emitter, Runtime};
use tokio::sync::oneshot;

use crate::child::{ChildEvent, HostChild};
use crate::error::{Error, Result};

const READY_TIMEOUT: Duration = Duration::from_secs(10);

/// Shared map of live windows; cloned into each window's event dispatcher so
/// the entry is removed when the process exits. The child is behind an Arc so
/// commands can clone the handle, release the registry lock, and only then
/// write to the child.
pub(crate) type WindowMap = Arc<Mutex<HashMap<String, Arc<Mutex<HostChild>>>>>;

type StartupTx = oneshot::Sender<Result<()>>;

/// Lifecycle of one window, driven in order by its dispatcher thread:
/// Starting → Ready → Exited. `Starting` holds the startup completion
/// channel, so leaving `Starting` resolves `open()` exactly once. Close and
/// kill writes bypass the dispatcher, so the spec's "Closing/Exiting" phase
/// is simply the gap between a written Close and the child's Exited event —
/// no dispatch decision depends on it.
enum Phase {
    Starting(StartupTx),
    Ready,
    Exited,
}

impl Phase {
    /// Resolves startup if it is still pending; a no-op afterwards.
    fn complete_startup(&mut self, result: Result<()>) {
        match std::mem::replace(self, Phase::Ready) {
            Phase::Starting(tx) => {
                let _ = tx.send(result);
            }
            previous => *self = previous,
        }
    }
}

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
    ) -> Result<String> {
        let bin = crate::resolve::resolve_host_binary(self.host_binary.as_deref())?;
        let id = format!("glass-{}", self.next_id.fetch_add(1, Ordering::Relaxed));

        // Child threads only enqueue events here. The dispatcher below starts
        // after the window is registered, so an early Exited event cannot be
        // processed before insertion and leave a stale entry behind.
        let (events_tx, events_rx) = std::sync::mpsc::channel::<ChildEvent>();
        let child = HostChild::spawn(
            &bin,
            scene,
            payload,
            Box::new(move |ev| {
                let _ = events_tx.send(ev);
            }),
        )?;
        self.windows
            .lock()
            .map_err(|_| Error::StatePoisoned)?
            .insert(id.clone(), Arc::new(Mutex::new(child)));

        let (ready_tx, ready_rx) = oneshot::channel::<Result<()>>();
        Self::dispatch_events(
            app.clone(),
            id.clone(),
            self.windows.clone(),
            ready_tx,
            events_rx,
        );

        match tokio::time::timeout(READY_TIMEOUT, ready_rx).await {
            Ok(Ok(Ok(()))) => Ok(id),
            Ok(Ok(Err(e))) => {
                self.remove(&id);
                Err(e)
            }
            Ok(Err(_)) => {
                self.remove(&id);
                Err(Error::HostDiedDuringStartup)
            }
            Err(_) => {
                self.remove(&id);
                Err(Error::StartupTimeout)
            }
        }
    }

    fn dispatch_events(
        app: AppHandle<R>,
        id: String,
        windows: WindowMap,
        ready_tx: StartupTx,
        events: Receiver<ChildEvent>,
    ) {
        std::thread::spawn(move || {
            let mut phase = Phase::Starting(ready_tx);
            for ev in events {
                // Late events from an exited process never touch state.
                if matches!(phase, Phase::Exited) {
                    continue;
                }
                let registered = match windows.lock() {
                    Ok(w) => w.contains_key(&id),
                    Err(_) => {
                        log::error!(
                            "window registry lock poisoned; cannot dispatch events for '{id}'"
                        );
                        let _ = app.emit(
                            "rust-glass://error",
                            serde_json::json!({ "id": id, "message": Error::StatePoisoned.to_string() }),
                        );
                        phase.complete_startup(Err(Error::StatePoisoned));
                        return;
                    }
                };
                if !registered {
                    continue;
                }
                match ev {
                    ChildEvent::Ready => {
                        if matches!(phase, Phase::Starting(_)) {
                            phase.complete_startup(Ok(()));
                            let _ = app.emit("rust-glass://ready", serde_json::json!({ "id": id }));
                        }
                    }
                    ChildEvent::Event { name, data } => {
                        let _ = app.emit(
                            "rust-glass://event",
                            serde_json::json!({ "id": id, "name": name, "data": data }),
                        );
                    }
                    ChildEvent::Error { message } => {
                        phase.complete_startup(Err(Error::Host(message.clone())));
                        let _ = app.emit(
                            "rust-glass://error",
                            serde_json::json!({ "id": id, "message": message }),
                        );
                    }
                    ChildEvent::Exited { clean } => {
                        phase.complete_startup(Err(Error::HostExitedBeforeReady));
                        let _ = app.emit(
                            "rust-glass://closed",
                            serde_json::json!({ "id": id, "clean": clean }),
                        );
                        match windows.lock() {
                            Ok(mut w) => {
                                w.remove(&id);
                            }
                            Err(_) => log::error!(
                                "window registry lock poisoned; '{id}' may stay registered"
                            ),
                        }
                        phase = Phase::Exited;
                    }
                }
            }

            // If every producer disappeared without an Exited event, still
            // resolve startup instead of leaving open() stuck until timeout.
            phase.complete_startup(Err(Error::HostDiedDuringStartup));
        });
    }

    pub(crate) fn send(&self, id: &str, msg: &HostInput) -> Result<()> {
        let child = self
            .windows
            .lock()
            .map_err(|_| Error::StatePoisoned)?
            .get(id)
            .cloned()
            .ok_or_else(|| Error::WindowNotFound { id: id.into() })?;
        let mut child = child.lock().map_err(|_| Error::StatePoisoned)?;
        child.send(msg)
    }

    pub(crate) fn remove(&self, id: &str) {
        match self.windows.lock() {
            Ok(mut windows) => {
                windows.remove(id);
            }
            Err(_) => log::error!("window registry lock poisoned; '{id}' may stay registered"),
        }
    }

    pub(crate) fn list(&self) -> Result<Vec<String>> {
        let mut ids = self
            .windows
            .lock()
            .map_err(|_| Error::StatePoisoned)?
            .keys()
            .cloned()
            .collect::<Vec<_>>();
        ids.sort();
        Ok(ids)
    }

    pub(crate) fn kill_all(&self) {
        let children = match self.windows.lock() {
            Ok(mut windows) => windows.drain().map(|(_, child)| child).collect::<Vec<_>>(),
            Err(_) => {
                log::error!("window registry lock poisoned; cannot kill remaining hosts");
                return;
            }
        };
        for child in children {
            match child.lock() {
                Ok(mut child) => child.kill(),
                Err(_) => log::error!("host child lock poisoned; process may outlive the app"),
            }
        }
    }
}
