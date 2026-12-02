//! Scene registry and process entry point for rust-glass host binaries.

use std::collections::HashMap;

use crate::{Init, Scene, runner};

pub(crate) type SceneFactory = Box<dyn FnOnce(Init) -> Box<dyn Scene>>;

/// Registers the scenes of this host binary. One process shows one window:
/// the scene is chosen by the `init` message the Tauri app sends first.
///
/// ```no_run
/// struct MySettings;
/// impl rust_glass::App for MySettings {
///     fn update(&mut self, _ctx: &mut rust_glass::Context, _info: &rust_glass::FrameInfo) {}
/// }
/// impl rust_glass_host::Scene for MySettings {}
///
/// fn main() {
///     rust_glass_host::Host::new()
///         .scene("settings", |_init| MySettings)
///         .run();
/// }
/// ```
pub struct Host {
    scenes: HashMap<String, SceneFactory>,
}

impl Default for Host {
    fn default() -> Self {
        Self::new()
    }
}

impl Host {
    /// An empty registry.
    pub fn new() -> Self {
        Self {
            scenes: HashMap::new(),
        }
    }

    /// Registers a scene under `name`, the string the Tauri app passes to `open`.
    pub fn scene<S, F>(mut self, name: &str, factory: F) -> Self
    where
        S: Scene + 'static,
        F: FnOnce(Init) -> S + 'static,
    {
        self.scenes.insert(
            name.into(),
            Box::new(move |init| Box::new(factory(init)) as Box<dyn Scene>),
        );
        self
    }

    /// Names of registered scenes. For tests and diagnostics.
    pub fn scene_names(&self) -> Vec<String> {
        self.scenes.keys().cloned().collect()
    }

    /// Consumes the registry and returns the factory for `name`, if present.
    pub(crate) fn into_factory(mut self, name: &str) -> Option<SceneFactory> {
        self.scenes.remove(name)
    }

    /// Runs the host: handshake, window, protocol loop. Never returns; the
    /// process exits with the returned code (0 clean, 1 runtime error, 2
    /// protocol error).
    pub fn run(self) -> ! {
        let headless = std::env::args().any(|a| a == "--headless");
        let code = runner::run_inner(self, headless);
        std::process::exit(code);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dummy;
    impl rust_glass::App for Dummy {
        fn update(&mut self, _ctx: &mut rust_glass::Context, _info: &rust_glass::FrameInfo) {}
    }
    impl Scene for Dummy {}

    #[test]
    fn registry_stores_factories() {
        let host = Host::new()
            .scene("a", |_init| Dummy)
            .scene("b", |_init| Dummy);
        assert!(host.scene_names().contains(&"a".to_string()));
        assert!(host.scene_names().contains(&"b".to_string()));
        assert_eq!(host.scene_names().len(), 2);
    }
}
