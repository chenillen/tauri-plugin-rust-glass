//! Spawning and IO pumping for host child processes. The types here are
//! tauri-free so they can be integration-tested without an AppHandle.

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use rust_glass_ipc::{HostInput, HostOutput, parse_output, to_line};

use crate::error::{Error, Result};

/// What a host child reports over its lifetime.
#[derive(Debug)]
pub enum ChildEvent {
    /// The host completed its startup UI update path.
    Ready,
    /// A user event emitted by the scene.
    Event {
        /// Event name chosen by the scene.
        name: String,
        /// JSON payload chosen by the scene.
        data: serde_json::Value,
    },
    /// An error reported by the host (protocol error, panic, ...).
    Error {
        /// Host-provided error text.
        message: String,
    },
    /// The process exited. `clean` means exit code 0.
    Exited {
        /// Whether the process exited with status code 0.
        clean: bool,
    },
}

type Callback = Arc<Mutex<Box<dyn Fn(ChildEvent) + Send>>>;

/// Interval between exit-status polls while the child is running.
const EXIT_POLL: Duration = Duration::from_millis(15);
/// How long stdout output is still forwarded after the process exited, in
/// case final protocol lines are still in flight. Bounds the wait when a
/// descendant inherited the stdout pipe and never closes it.
const DRAIN_TIMEOUT: Duration = Duration::from_millis(200);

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
    ) -> Result<HostChild> {
        let mut spawned = Command::new(bin)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| Error::Spawn(format!("failed to spawn '{}': {e}", bin.display())))?;

        let mut stdin = spawned
            .stdin
            .take()
            .ok_or_else(|| Error::Spawn("stdin was not piped".into()))?;
        let stdout = spawned
            .stdout
            .take()
            .ok_or_else(|| Error::Spawn("stdout was not piped".into()))?;
        let stderr = spawned
            .stderr
            .take()
            .ok_or_else(|| Error::Spawn("stderr was not piped".into()))?;

        // The init line must be the first thing on stdin.
        let line = to_line(&HostInput::init(scene, payload));
        if let Err(e) = stdin
            .write_all(line.as_bytes())
            .and_then(|()| stdin.flush())
        {
            let _ = spawned.kill();
            let _ = spawned.wait();
            return Err(Error::Write(format!("failed to write init: {e}")));
        }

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

        let child = Arc::new(Mutex::new(spawned));

        // stdout → parsed protocol events. The reader only forwards; the
        // monitor thread below does all emitting, so ordering of output
        // against Exited is decided in one place.
        let (out_tx, out_rx) = mpsc::channel::<ChildEvent>();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if line.trim().is_empty() {
                    continue;
                }
                let ev = match parse_output(&line) {
                    Ok(HostOutput::Ready { .. }) => ChildEvent::Ready,
                    Ok(HostOutput::Event { name, data, .. }) => ChildEvent::Event { name, data },
                    Ok(HostOutput::Error { message, .. }) => ChildEvent::Error { message },
                    // Malformed or wrong-version output is a protocol
                    // error, surfaced like a host-reported error.
                    Err(e) => ChildEvent::Error {
                        message: format!("invalid protocol output from host: {e}"),
                    },
                };
                if out_tx.send(ev).is_err() {
                    return;
                }
            }
        });

        // Process exit → Exited. Polling runs independently of stdout EOF,
        // so a descendant that inherited the pipe cannot stall exit
        // reporting; output still in flight when the exit is detected gets
        // a bounded drain so it is emitted before Exited. The poll only
        // holds the child lock briefly — holding it across a blocking
        // wait() would deadlock kill() and Drop.
        std::thread::spawn({
            let child = child.clone();
            move || {
                let clean = loop {
                    while let Ok(ev) = out_rx.try_recv() {
                        emit(&cb, ev);
                    }
                    let poll = child
                        .lock()
                        .map_err(|_| ())
                        .and_then(|mut c| c.try_wait().map_err(|_| ()));
                    match poll {
                        Ok(Some(status)) => break status.success(),
                        Ok(None) => match out_rx.recv_timeout(EXIT_POLL) {
                            Ok(ev) => emit(&cb, ev),
                            Err(mpsc::RecvTimeoutError::Timeout) => {}
                            // stdout reached EOF while the process still runs;
                            // the channel is dead, so keep polling without
                            // spinning on it.
                            Err(mpsc::RecvTimeoutError::Disconnected) => {
                                std::thread::sleep(EXIT_POLL);
                            }
                        },
                        Err(()) => break false,
                    }
                };

                let deadline = Instant::now() + DRAIN_TIMEOUT;
                loop {
                    let left = deadline.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        break;
                    }
                    match out_rx.recv_timeout(left) {
                        Ok(ev) => emit(&cb, ev),
                        Err(_) => break,
                    }
                }
                emit(&cb, ChildEvent::Exited { clean });
            }
        });

        Ok(HostChild {
            child,
            stdin: Some(stdin),
        })
    }

    /// Writes one protocol message to the host.
    pub fn send(&mut self, msg: &HostInput) -> Result<()> {
        let stdin = self
            .stdin
            .as_mut()
            .ok_or_else(|| Error::Write("stdin is closed".into()))?;
        let line = to_line(msg);
        stdin
            .write_all(line.as_bytes())
            .map_err(|e| Error::Write(format!("write failed: {e}")))?;
        stdin
            .flush()
            .map_err(|e| Error::Write(format!("write failed: {e}")))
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
