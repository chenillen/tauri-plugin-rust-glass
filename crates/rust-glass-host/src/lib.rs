//! Library for building rust-glass host binaries controlled by
//! tauri-plugin-rust-glass. Write scenes with the full rust-glass API,
//! register them here, and the plugin can open them as native windows.

mod adapter;
mod runner;

use std::io::Write;
use std::sync::{Arc, Mutex};

/// Everything a scene needs at construction time.
pub struct Init {
    /// The payload passed to `open(scene, payload)` in the Tauri app.
    pub payload: serde_json::Value,
    /// Sends events back to the Tauri app.
    pub tx: SceneTx,
}

/// Sends events and errors to the Tauri app over the protocol channel.
///
/// Clone freely and move into the scene or into worker threads. Writes are
/// serialized internally, so lines never interleave.
#[derive(Clone)]
pub struct SceneTx {
    out: Arc<Mutex<Box<dyn Write + Send>>>,
}

impl SceneTx {
    pub(crate) fn new(out: Box<dyn Write + Send>) -> Self {
        Self { out: Arc::new(Mutex::new(out)) }
    }

    /// The protocol channel: locked stdout shared by every SceneTx clone.
    pub(crate) fn stdout() -> Self {
        struct Stdout;
        impl Write for Stdout {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                use std::io::Write as _;
                let mut o = std::io::stdout().lock();
                o.write_all(buf)?;
                o.flush()?;
                Ok(buf.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                std::io::stdout().lock().flush()
            }
        }
        Self::new(Box::new(Stdout))
    }

    /// Test constructor: returns the tx and the sink it writes into.
    pub(crate) fn for_test() -> (Self, Arc<Mutex<Vec<u8>>>) {
        struct Sink(Arc<Mutex<Vec<u8>>>);
        impl Write for Sink {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(buf);
                Ok(buf.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let mem = Arc::new(Mutex::new(Vec::new()));
        (Self::new(Box::new(Sink(mem.clone()))), mem)
    }

    /// Emit a named event with JSON data, delivered to the Tauri app as
    /// `rust-glass://event`.
    pub fn emit(&self, name: &str, data: serde_json::Value) {
        self.write_msg(&rust_glass_ipc::HostOutput::event(name, data));
    }

    /// Report an error to the Tauri app.
    pub fn error(&self, message: &str) {
        self.write_msg(&rust_glass_ipc::HostOutput::error(message));
    }

    pub(crate) fn write_msg(&self, msg: &rust_glass_ipc::HostOutput) {
        let line = rust_glass_ipc::to_line(msg);
        if let Ok(mut w) = self.out.lock() {
            let _ = w.write_all(line.as_bytes());
            let _ = w.flush();
        }
    }
}

/// A rust-glass UI hosted in its own window and process.
///
/// Implement [`rust_glass::App`] for the interactive behavior, and `Scene` for
/// the host integration. Both traits have sensible defaults except
/// [`rust_glass::App::update`].
///
/// Custom window styling (no decorations, always-on-top, positioning) belongs
/// in [`rust_glass::App::window_created`], which gives the `winit` window.
pub trait Scene: rust_glass::App {
    /// Window settings: title, size, visibility. Default: rust-glass defaults.
    fn options(&self) -> rust_glass::Options {
        rust_glass::Options::default()
    }
    /// Called for each message sent from the Tauri app, just before
    /// [`rust_glass::App::update`] in the frame it arrives.
    fn message(&mut self, _ctx: &mut rust_glass::Context, _data: serde_json::Value) {}
}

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
    scenes: std::collections::HashMap<String, Box<dyn FnOnce(Init) -> Box<dyn Scene>>>,
}

impl Default for Host {
    fn default() -> Self {
        Self::new()
    }
}

impl Host {
    /// An empty registry.
    pub fn new() -> Self {
        Self { scenes: std::collections::HashMap::new() }
    }

    /// Registers a scene under `name`, the string the Tauri app passes to `open`.
    pub fn scene<S, F>(mut self, name: &str, factory: F) -> Self
    where
        S: Scene + 'static,
        F: FnOnce(Init) -> S + 'static,
    {
        self.scenes.insert(name.into(), Box::new(move |init| Box::new(factory(init)) as Box<dyn Scene>));
        self
    }

    /// Names of registered scenes. For tests and diagnostics.
    pub fn scene_names(&self) -> Vec<String> {
        self.scenes.keys().cloned().collect()
    }

    /// Consumes the registry and returns the factory for `name`, if present.
    pub(crate) fn into_factory(
        mut self,
        name: &str,
    ) -> Option<Box<dyn FnOnce(Init) -> Box<dyn Scene>>> {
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

    #[test]
    fn scene_tx_writes_protocol_lines() {
        let (tx, sink) = SceneTx::for_test();
        tx.emit("save", serde_json::json!({"volume": 0.5}));
        tx.error("boom");
        let text = String::from_utf8(sink.lock().unwrap().clone()).unwrap();
        let mut lines = text.lines();
        let first = lines.next().unwrap();
        assert!(first.contains("\"type\":\"event\""), "{first}");
        assert!(first.contains("\"name\":\"save\""), "{first}");
        let second = lines.next().unwrap();
        assert!(second.contains("\"type\":\"error\""), "{second}");
        assert!(second.contains("boom"), "{second}");
        assert!(lines.next().is_none());
    }

    struct Dummy;
    impl rust_glass::App for Dummy {
        fn update(&mut self, _ctx: &mut rust_glass::Context, _info: &rust_glass::FrameInfo) {}
    }
    impl Scene for Dummy {}

    #[test]
    fn registry_stores_factories() {
        let host = Host::new().scene("a", |_init| Dummy).scene("b", |_init| Dummy);
        assert!(host.scene_names().contains(&"a".to_string()));
        assert!(host.scene_names().contains(&"b".to_string()));
        assert_eq!(host.scene_names().len(), 2);
    }

    #[test]
    fn scene_default_options_exist() {
        let d = Dummy;
        let o = d.options();
        assert!(o.visible);
    }
}
