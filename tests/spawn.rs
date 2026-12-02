//! Integration test for the child process machinery, using the fake child.

use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

use tauri_plugin_rust_glass::__test_only::{ChildEvent, HostChild};

fn recv(rx: &mpsc::Receiver<ChildEvent>, secs: u64) -> ChildEvent {
    rx.recv_timeout(Duration::from_secs(secs)).expect("timed out waiting for child event")
}

#[test]
fn spawn_ready_echo_close() {
    let bin = PathBuf::from(env!("CARGO_BIN_EXE_rust-glass-fake-child"));
    let (tx, rx) = mpsc::channel();
    let mut child = HostChild::spawn(&bin, "echo", serde_json::json!({"init": true}), Box::new(move |ev| {
        let _ = tx.send(ev);
    }))
    .expect("spawn");

    assert!(matches!(recv(&rx, 5), ChildEvent::Ready), "expected ready");

    child.send(&rust_glass_ipc::HostInput::message(serde_json::json!({"ping": 7}))).unwrap();
    match recv(&rx, 5) {
        ChildEvent::Event { name, data } => {
            assert_eq!(name, "echo");
            assert_eq!(data["ping"], 7);
        }
        other => panic!("expected echo event, got {other:?}"),
    }

    child.send(&rust_glass_ipc::HostInput::close()).unwrap();
    assert!(matches!(recv(&rx, 5), ChildEvent::Exited { clean: true }));
}

#[test]
fn eof_when_parent_drops_stdin() {
    let bin = PathBuf::from(env!("CARGO_BIN_EXE_rust-glass-fake-child"));
    let (tx, rx) = mpsc::channel();
    let mut child = HostChild::spawn(&bin, "echo", serde_json::Value::Null, Box::new(move |ev| {
        let _ = tx.send(ev);
    }))
    .expect("spawn");
    assert!(matches!(recv(&rx, 5), ChildEvent::Ready));
    child.close_stdin();
    assert!(matches!(recv(&rx, 5), ChildEvent::Exited { clean: true }));
}

#[test]
fn kill_reports_unclean_exit() {
    let bin = PathBuf::from(env!("CARGO_BIN_EXE_rust-glass-fake-child"));
    let (tx, rx) = mpsc::channel();
    let mut child = HostChild::spawn(&bin, "echo", serde_json::Value::Null, Box::new(move |ev| {
        let _ = tx.send(ev);
    }))
    .expect("spawn");
    assert!(matches!(recv(&rx, 5), ChildEvent::Ready));
    child.kill();
    match recv(&rx, 5) {
        ChildEvent::Exited { clean } => assert!(!clean, "killed child should not be clean"),
        other => panic!("expected Exited, got {other:?}"),
    }
}
