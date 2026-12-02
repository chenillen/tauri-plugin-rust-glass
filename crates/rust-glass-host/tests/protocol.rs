//! End-to-end protocol test: spawn the test host in --headless mode and speak
//! the real protocol over its stdin/stdout.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use rust_glass_ipc::{HostInput, HostOutput, parse_output, to_line};

struct Host2 {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: mpsc::Receiver<String>,
}

fn spawn_host() -> Host2 {
    let mut child = Command::new(env!("CARGO_BIN_EXE_rust-glass-test-host"))
        .arg("--headless")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn test host");
    let stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    let (send, lines) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            match line {
                Ok(l) => {
                    if send.send(l).is_err() {
                        return;
                    }
                }
                Err(_) => return,
            }
        }
    });
    Host2 {
        child,
        stdin: Some(stdin),
        lines,
    }
}

impl Host2 {
    fn send(&mut self, msg: &HostInput) {
        let stdin = self.stdin.as_mut().expect("stdin already closed");
        stdin.write_all(to_line(msg).as_bytes()).unwrap();
        stdin.flush().unwrap();
    }

    fn send_raw(&mut self, line: &str) {
        let stdin = self.stdin.as_mut().expect("stdin already closed");
        stdin.write_all(line.as_bytes()).unwrap();
        stdin.write_all(b"\n").unwrap();
        stdin.flush().unwrap();
    }

    fn next_line(&self, timeout: Duration) -> String {
        self.lines
            .recv_timeout(timeout)
            .expect("timed out waiting for host output")
    }

    fn next_output(&self, timeout: Duration) -> HostOutput {
        let line = self.next_line(timeout);
        parse_output(&line).unwrap_or_else(|e| panic!("invalid protocol line '{line}': {e}"))
    }
}

impl Drop for Host2 {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn handshake_message_echo_close() {
    let mut host = spawn_host();

    host.send(&HostInput::init(
        "echo",
        serde_json::json!({"hello": "world"}),
    ));

    // ready arrives after the first update.
    match host.next_output(Duration::from_secs(10)) {
        HostOutput::Ready { v } => assert_eq!(v, 1),
        other => panic!("expected ready, got {other:?}"),
    }

    // a message round-trips as an echo event.
    host.send(&HostInput::message(serde_json::json!({"ping": 42})));
    loop {
        match host.next_output(Duration::from_secs(5)) {
            HostOutput::Event { name, data, .. } if name == "echo" => {
                assert_eq!(data["ping"], 42);
                break;
            }
            _ => continue, // tolerate unrelated output ordering
        }
    }

    // close exits the process cleanly.
    host.send(&HostInput::close());
    let status = host.child.wait().expect("wait");
    assert!(status.success(), "expected clean exit, got {status}");
}

#[test]
fn unknown_scene_exits_with_protocol_error() {
    let mut host = spawn_host();
    host.send(&HostInput::init("does-not-exist", serde_json::Value::Null));
    let line = host.next_line(Duration::from_secs(5));
    assert!(line.contains("\"type\":\"error\""), "{line}");
    assert!(line.contains("unknown scene"), "{line}");
    let status = host.child.wait().expect("wait");
    assert_eq!(status.code(), Some(2));
}

#[test]
fn stdin_eof_exits_the_host() {
    let mut host = spawn_host();
    host.send(&HostInput::init("echo", serde_json::Value::Null));
    host.next_output(Duration::from_secs(10)); // ready
    host.stdin.take(); // simulate parent death: stdin closes
    let status = host.child.wait().expect("wait");
    assert!(
        status.success(),
        "expected clean exit after EOF, got {status}"
    );
}

#[test]
fn wrong_version_message_reports_protocol_error() {
    let mut host = spawn_host();
    host.send(&HostInput::init("echo", serde_json::Value::Null));
    let _ = host.next_output(Duration::from_secs(10));

    host.send_raw(r#"{"v":2,"type":"message","data":{"x":1}}"#);
    let line = host.next_line(Duration::from_secs(5));
    assert!(line.contains("\"type\":\"error\""), "{line}");
    assert!(line.contains("version"), "{line}");

    host.send(&HostInput::close());
    assert!(host.child.wait().expect("wait").success());
}
