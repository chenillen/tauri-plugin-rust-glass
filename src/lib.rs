//! Use rust-glass Liquid Glass UI windows in Tauri 2 apps.
//!
//! The plugin spawns a host process per glass window and exchanges
//! newline-delimited JSON with it over stdio. See the repository README.

mod commands;
mod process;
mod resolve;

use std::path::PathBuf;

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

/// Implementation details exposed for integration tests. Not public API.
#[doc(hidden)]
pub mod __test_only {
    pub use crate::process::{ChildEvent, HostChild};
}
