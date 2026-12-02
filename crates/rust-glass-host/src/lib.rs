//! Library for building rust-glass host binaries controlled by
//! tauri-plugin-rust-glass. Write scenes with the full rust-glass API,
//! register them here, and the plugin can open them as native windows.

mod adapter;
mod host;
mod runner;
mod scene;

/// Re-exported so scenes implement the exact crate instance this library
/// uses — no version-alignment needed. `use rust_glass_host::rust_glass;`
pub use rust_glass;
/// Re-exported for the same reason: the `Value` in `Init::payload`,
/// `Scene::message` and `SceneTx::emit` is this crate's `serde_json`.
pub use serde_json;

pub use host::Host;
pub use scene::{Init, Scene, SceneTx};
