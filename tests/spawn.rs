//! Integration test for the child process machinery, using the fake child.

use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

use tauri_plugin_rust_glass::__test_only::{ChildEvent, HostChild};
use tauri_plugin_rust_glass::{Builder, Error, GlassExt};

fn recv(rx: &mpsc::Receiver<ChildEvent>, secs: u64) -> ChildEvent {
    rx.recv_timeout(Duration::from_secs(secs))
        .expect("timed out waiting for child event")
}

#[test]
fn spawn_ready_echo_close() {
    let bin = PathBuf::from(env!("CARGO_BIN_EXE_rust-glass-fake-child"));
    let (tx, rx) = mpsc::channel();
    let mut child = HostChild::spawn(
        &bin,
        "echo",
        serde_json::json!({"init": true}),
        Box::new(move |ev| {
            let _ = tx.send(ev);
        }),
    )
    .expect("spawn");

    assert!(matches!(recv(&rx, 5), ChildEvent::Ready), "expected ready");

    child
        .send(&rust_glass_ipc::HostInput::message(
            serde_json::json!({"ping": 7}),
        ))
        .unwrap();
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
fn output_written_before_exit_is_reported_before_exited() {
    let bin = PathBuf::from(env!("CARGO_BIN_EXE_rust-glass-fake-child"));
    let (tx, rx) = mpsc::channel();
    let _child = HostChild::spawn(
        &bin,
        "ready-exit",
        serde_json::Value::Null,
        Box::new(move |ev| {
            let _ = tx.send(ev);
        }),
    )
    .expect("spawn");

    assert!(
        matches!(recv(&rx, 5), ChildEvent::Ready),
        "ready must not lose ordering to process exit"
    );
    assert!(
        matches!(recv(&rx, 5), ChildEvent::Exited { clean: true }),
        "exit should follow the final protocol output"
    );
}

#[test]
fn exit_is_reported_when_a_descendant_keeps_stdout_open() {
    let bin = PathBuf::from(env!("CARGO_BIN_EXE_rust-glass-fake-child"));
    let (tx, rx) = mpsc::channel();
    let _child = HostChild::spawn(
        &bin,
        "orphan-exit",
        serde_json::Value::Null,
        Box::new(move |ev| {
            let _ = tx.send(ev);
        }),
    )
    .expect("spawn");

    assert!(matches!(recv(&rx, 5), ChildEvent::Ready));
    assert!(
        matches!(recv(&rx, 5), ChildEvent::Exited { clean: true }),
        "exit must be reported even though a descendant still holds stdout"
    );
}

#[test]
fn eof_when_parent_drops_stdin() {
    let bin = PathBuf::from(env!("CARGO_BIN_EXE_rust-glass-fake-child"));
    let (tx, rx) = mpsc::channel();
    let mut child = HostChild::spawn(
        &bin,
        "echo",
        serde_json::Value::Null,
        Box::new(move |ev| {
            let _ = tx.send(ev);
        }),
    )
    .expect("spawn");
    assert!(matches!(recv(&rx, 5), ChildEvent::Ready));
    child.close_stdin();
    assert!(matches!(recv(&rx, 5), ChildEvent::Exited { clean: true }));
}

#[test]
fn kill_reports_unclean_exit() {
    let bin = PathBuf::from(env!("CARGO_BIN_EXE_rust-glass-fake-child"));
    let (tx, rx) = mpsc::channel();
    let mut child = HostChild::spawn(
        &bin,
        "echo",
        serde_json::Value::Null,
        Box::new(move |ev| {
            let _ = tx.send(ev);
        }),
    )
    .expect("spawn");
    assert!(matches!(recv(&rx, 5), ChildEvent::Ready));
    child.kill();
    match recv(&rx, 5) {
        ChildEvent::Exited { clean } => assert!(!clean, "killed child should not be clean"),
        other => panic!("expected Exited, got {other:?}"),
    }
}

#[test]
fn invalid_output_after_ready_produces_a_protocol_error_event() {
    let bin = PathBuf::from(env!("CARGO_BIN_EXE_rust-glass-fake-child"));
    let (tx, rx) = mpsc::channel();
    let mut child = HostChild::spawn(
        &bin,
        "ready-then-garbage",
        serde_json::Value::Null,
        Box::new(move |ev| {
            let _ = tx.send(ev);
        }),
    )
    .expect("spawn");

    assert!(matches!(recv(&rx, 5), ChildEvent::Ready));
    match recv(&rx, 5) {
        ChildEvent::Error { message } => assert!(
            message.contains("invalid protocol"),
            "expected a protocol error, got '{message}'"
        ),
        other => panic!("expected protocol error, got {other:?}"),
    }

    // The error is non-fatal: the child keeps speaking the protocol.
    child.send(&rust_glass_ipc::HostInput::close()).unwrap();
    assert!(matches!(recv(&rx, 5), ChildEvent::Exited { clean: true }));
}

fn fake_host_app() -> tauri::App<tauri::test::MockRuntime> {
    let bin = PathBuf::from(env!("CARGO_BIN_EXE_rust-glass-fake-child"));
    tauri::test::mock_builder()
        .plugin(Builder::new().host_binary(bin).build())
        .build(tauri::test::mock_context(tauri::test::noop_assets()))
        .expect("mock app")
}

fn wait_until_no_windows(app: &tauri::App<tauri::test::MockRuntime>) {
    for _ in 0..100 {
        if app.glass().list().expect("registry lock").is_empty() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!(
        "window registry did not become empty: {:?}",
        app.glass().list()
    );
}

#[test]
fn wrong_version_output_before_ready_fails_open_deterministically() {
    let app = fake_host_app();
    let result = tauri::async_runtime::block_on(
        app.glass()
            .open("garbage-before-ready", serde_json::Value::Null),
    );
    assert!(
        matches!(result, Err(Error::Host(ref message)) if message.contains("unsupported protocol version")),
        "expected a deterministic protocol error, got {result:?}"
    );
    wait_until_no_windows(&app);
}

#[test]
fn exit_before_ready_fails_open_and_leaves_no_window() {
    let app = fake_host_app();
    let result = tauri::async_runtime::block_on(
        app.glass()
            .open("exit-before-ready", serde_json::Value::Null),
    );
    assert!(
        matches!(result, Err(Error::HostExitedBeforeReady)),
        "expected HostExitedBeforeReady, got {result:?}"
    );
    wait_until_no_windows(&app);
}

#[test]
fn startup_error_written_before_exit_wins_over_exit_event() {
    let app = fake_host_app();
    let result =
        tauri::async_runtime::block_on(app.glass().open("error-exit", serde_json::Value::Null));
    assert!(
        matches!(result, Err(Error::Host(ref message)) if message == "startup exploded"),
        "expected the host's startup error rather than a bare exit, got {result:?}"
    );
    wait_until_no_windows(&app);
}

#[test]
fn ready_then_immediate_exit_never_leaves_a_stale_window() {
    let app = fake_host_app();
    let _ = tauri::async_runtime::block_on(app.glass().open("ready-exit", serde_json::Value::Null));
    wait_until_no_windows(&app);
}

#[test]
fn unknown_window_error_is_typed() {
    let app = fake_host_app();
    let err = app
        .glass()
        .post("missing", serde_json::json!({}))
        .unwrap_err();
    assert!(
        matches!(err, Error::WindowNotFound { ref id } if id == "missing"),
        "expected typed WindowNotFound, got {err:?}"
    );
}
