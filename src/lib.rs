//! Use rust-glass Liquid Glass UI windows in Tauri 2 apps.
//!
//! The plugin spawns a host process per glass window and exchanges
//! newline-delimited JSON with it over stdio. See the repository README.

mod commands;
mod process;
mod resolve;

/// The host-binary library, re-exported so consumers need only this one
/// dependency. Your `src-tauri/src/bin/rust-glass-host.rs` uses
/// `tauri_plugin_rust_glass::host::{Host, Scene, rust_glass, serde_json}`.
/// (Also published standalone as `rust-glass-host` for split-workspace layouts.)
pub use rust_glass_host as host;

use std::path::PathBuf;

use tauri::{Manager, Runtime};

/// Builds the plugin. Register with `.plugin(tauri_plugin_rust_glass::Builder::new().build())`.
pub struct Builder {
    host_binary: Option<PathBuf>,
}

impl Default for Builder {
    fn default() -> Self {
        Self::new()
    }
}

impl Builder {
    /// A plugin with default host binary resolution.
    pub fn new() -> Self {
        Self { host_binary: None }
    }

    /// Use an explicit host binary path instead of resolution. Useful for
    /// tests and non-standard layouts.
    pub fn host_binary(mut self, path: impl Into<PathBuf>) -> Self {
        self.host_binary = Some(path.into());
        self
    }
}

impl Builder {
    /// The plugin. Name: `rust-glass`.
    pub fn build<R: Runtime>(self) -> tauri::plugin::TauriPlugin<R> {
        let host_binary = self.host_binary;
        tauri::plugin::Builder::new("rust-glass")
            .invoke_handler(tauri::generate_handler![
                commands::open,
                commands::post,
                commands::close,
                commands::show,
                commands::hide
            ])
            .setup(move |app, _api| {
                app.manage(process::GlassState::<R>::new(host_binary.clone()));
                Ok(())
            })
            .on_event(|app, event| {
                if let tauri::RunEvent::Exit = event {
                    if let Some(state) = app.try_state::<process::GlassState<R>>() {
                        state.kill_all();
                    }
                }
            })
            .build()
    }
}

/// Rust API for driving glass windows. Get one from [`GlassExt::glass`].
pub struct Glass<R: Runtime> {
    app: tauri::AppHandle<R>,
}

impl<R: Runtime> Glass<R> {
    /// Opens a glass window: spawns the host process and waits for the first
    /// frame. Returns the window id used by the other methods.
    pub async fn open(&self, scene: &str, payload: serde_json::Value) -> Result<String, String> {
        self.app.state::<process::GlassState<R>>().open(&self.app, scene, payload).await
    }
    /// Sends a message to the scene's `Scene::message`.
    pub fn post(&self, id: &str, data: serde_json::Value) -> Result<(), String> {
        self.app.state::<process::GlassState<R>>().send(id, &rust_glass_ipc::HostInput::message(data))
    }
    /// Closes the window gracefully; the host process exits.
    pub fn close(&self, id: &str) -> Result<(), String> {
        self.app.state::<process::GlassState<R>>().send(id, &rust_glass_ipc::HostInput::close())
    }
    /// Shows a hidden window.
    pub fn show(&self, id: &str) -> Result<(), String> {
        self.app.state::<process::GlassState<R>>().send(id, &rust_glass_ipc::HostInput::show())
    }
    /// Hides the window; the process keeps running.
    pub fn hide(&self, id: &str) -> Result<(), String> {
        self.app.state::<process::GlassState<R>>().send(id, &rust_glass_ipc::HostInput::hide())
    }
    /// Ids of live glass windows.
    pub fn list(&self) -> Vec<String> {
        self.app.state::<process::GlassState<R>>().list()
    }
}

/// Access the glass API from an AppHandle or App: `app.glass()`.
pub trait GlassExt<R: Runtime> {
    /// The glass API.
    fn glass(&self) -> Glass<R>;
}

impl<R: Runtime> GlassExt<R> for tauri::AppHandle<R> {
    fn glass(&self) -> Glass<R> {
        Glass { app: self.clone() }
    }
}

impl<R: Runtime> GlassExt<R> for tauri::App<R> {
    fn glass(&self) -> Glass<R> {
        Glass { app: self.handle().clone() }
    }
}

/// Implementation details exposed for integration tests. Not public API.
#[doc(hidden)]
pub mod __test_only {
    pub use crate::process::{ChildEvent, HostChild};
}
