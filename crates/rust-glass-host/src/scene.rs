//! Scene-facing public API: construction input, event channel, and the Scene trait.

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
        Self {
            out: Arc::new(Mutex::new(out)),
        }
    }

    /// The protocol channel: locked stdout shared by every SceneTx clone.
    pub(crate) fn stdout() -> Self {
        struct Stdout;
        impl Write for Stdout {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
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
    #[cfg(test)]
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
    fn scene_default_options_exist() {
        let d = Dummy;
        let o = d.options();
        assert!(o.visible);
    }
}
