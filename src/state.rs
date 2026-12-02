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

/// Per-window bookkeeping. The child is behind an Arc so commands can clone
/// the handle, release the registry lock, and only then write to the child.
#[derive(Clone)]
pub(crate) struct WindowEntry {
    child: Arc<Mutex<HostChild>>,
}

/// Shared map of live windows; cloned into each window's event dispatcher so
/// the entry is removed when the process exits.
pub(crate) type WindowMap = Arc<Mutex<HashMap<String, WindowEntry>>>;

type StartupTx = oneshot::Sender<Result<()>>;

fn complete_startup(tx: &mut Option<StartupTx>, result: Result<()>) {
    if let Some(tx) = tx.take() {
        let _ = tx.send(result);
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
        let entry = WindowEntry {
            child: Arc::new(Mutex::new(child)),
        };
        self.windows
            .lock()
            .map_err(|_| Error::StatePoisoned)?
            .insert(id.clone(), entry);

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
            let mut ready_tx = Some(ready_tx);
            for ev in events {
                let registered = windows.lock().map(|w| w.contains_key(&id)).unwrap_or(false);
                if !registered {
                    continue;
                }
                match ev {
                    ChildEvent::Ready => {
                        complete_startup(&mut ready_tx, Ok(()));
                        let _ = app.emit("rust-glass://ready", serde_json::json!({ "id": id }));
                    }
                    ChildEvent::Event { name, data } => {
                        let _ = app.emit(
                            "rust-glass://event",
                            serde_json::json!({ "id": id, "name": name, "data": data }),
                        );
                    }
                    ChildEvent::Error { message } => {
                        complete_startup(&mut ready_tx, Err(Error::Host(message.clone())));
                        let _ = app.emit(
                            "rust-glass://error",
                            serde_json::json!({ "id": id, "message": message }),
                        );
                    }
                    ChildEvent::Exited { clean } => {
                        complete_startup(&mut ready_tx, Err(Error::HostExitedBeforeReady));
                        let _ = app.emit(
                            "rust-glass://closed",
                            serde_json::json!({ "id": id, "clean": clean }),
                        );
                        if let Ok(mut w) = windows.lock() {
                            w.remove(&id);
                        }
                    }
                }
            }

            // If every producer disappeared without an Exited event, still
            // resolve startup instead of leaving open() stuck until timeout.
            complete_startup(&mut ready_tx, Err(Error::HostDiedDuringStartup));
        });
    }

    pub(crate) fn send(&self, id: &str, msg: &HostInput) -> Result<()> {
        let entry = self
            .windows
            .lock()
            .map_err(|_| Error::StatePoisoned)?
            .get(id)
            .cloned()
            .ok_or_else(|| Error::WindowNotFound { id: id.into() })?;
        let mut child = entry.child.lock().map_err(|_| Error::StatePoisoned)?;
        child.send(msg)
    }

    pub(crate) fn remove(&self, id: &str) {
        if let Ok(mut windows) = self.windows.lock() {
            windows.remove(id);
        }
    }

    pub(crate) fn list(&self) -> Vec<String> {
        let mut ids = self
            .windows
            .lock()
            .map(|w| w.keys().cloned().collect::<Vec<_>>())
            .unwrap_or_default();
        ids.sort();
        ids
    }

    pub(crate) fn kill_all(&self) {
        let entries = self
            .windows
            .lock()
            .map(|mut windows| windows.drain().map(|(_, entry)| entry).collect::<Vec<_>>())
            .unwrap_or_default();
        for entry in entries {
            if let Ok(mut child) = entry.child.lock() {
                child.kill();
            }
        }
    }
}
