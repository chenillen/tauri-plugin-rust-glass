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
