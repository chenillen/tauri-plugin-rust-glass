//! Process entry: init handshake, stdin reader thread, window or headless run.

use std::io::{BufRead, BufReader};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rust_glass::Waker;
use rust_glass_ipc::{HostInput, parse_input};

use crate::adapter::{Adapter, Input};
use crate::{Host, Init, SceneTx};

const INIT_TIMEOUT: Duration = Duration::from_secs(10);

/// Full host lifecycle. Returns the process exit code.
pub(crate) fn run_inner(host: Host, headless: bool) -> i32 {
    let tx = SceneTx::stdout();
    install_panic_hook(tx.clone());

    let (send, recv) = channel::<Input>();
    let wake_slot: Arc<Mutex<Option<Waker>>> = Arc::new(Mutex::new(None));
    std::thread::spawn({
        let wake_slot = wake_slot.clone();
        move || reader_thread(send, wake_slot)
    });

    // Synchronous init handshake: the first stdin line must be init.
    let init = match recv.recv_timeout(INIT_TIMEOUT) {
        Ok(Input::Msg(HostInput::Init { scene, payload, .. })) => (scene, payload),
        Ok(Input::Invalid(error)) => {
            tx.error(&format!("invalid init message: {error}"));
            return 2;
        }
        Ok(_) => {
            tx.error("first stdin line must be an init message");
            return 2;
        }
        Err(_) => {
            tx.error("timed out waiting for the init message");
            return 2;
        }
    };
    let (scene_name, payload) = init;

    let Some(factory) = host.into_factory(&scene_name) else {
        tx.error(&format!("unknown scene '{scene_name}'"));
        return 2;
    };
    let scene = factory(Init {
        payload,
        tx: tx.clone(),
    });
    let options = scene.options();
    let adapter = Adapter::new(scene, recv, tx.clone(), wake_slot);

    if headless {
        run_headless(adapter, tx)
    } else {
        match rust_glass::run(options, adapter) {
            Ok(()) => 0,
            Err(e) => {
                tx.error(&format!("window error: {e}"));
                1
            }
        }
    }
}

/// Forwards one input to the adapter and wakes the window loop so the next
/// frame processes it promptly. Returns false when the receiver is gone.
fn send_and_wake(
    send: &Sender<Input>,
    wake_slot: &Arc<Mutex<Option<Waker>>>,
    input: Input,
) -> bool {
    if send.send(input).is_err() {
        return false;
    }
    if let Ok(slot) = wake_slot.lock()
        && let Some(w) = &*slot
    {
        w.wake();
    }
    true
}

/// Reads stdin line by line, parses protocol messages, feeds the channel.
/// Invalid lines are skipped with a log; EOF is reported once, then the thread ends.
fn reader_thread(send: Sender<Input>, wake_slot: Arc<Mutex<Option<Waker>>>) {
    let stdin = std::io::stdin();
    let mut lines = BufReader::new(stdin.lock()).lines();
    loop {
        let line = match lines.next() {
            Some(Ok(l)) => l,
            Some(Err(_)) | None => {
                let _ = send.send(Input::Eof);
                return;
            }
        };
        if line.trim().is_empty() {
            continue;
        }
        match parse_input(&line) {
            Ok(msg) => {
                if !send_and_wake(&send, &wake_slot, Input::Msg(msg)) {
                    return;
                }
            }
            Err(e) => {
                log::warn!("invalid protocol line: {e}");
                if !send_and_wake(&send, &wake_slot, Input::Invalid(e.to_string())) {
                    return;
                }
            }
        }
    }
}

/// Drives the scene without a window or event loop. Used by integration tests.
fn run_headless(mut adapter: Adapter, tx: SceneTx) -> i32 {
    let mut headless = match rust_glass::headless::Headless::new(800, 600, 2.0) {
        Ok(h) => h,
        Err(e) => {
            tx.error(&format!("no GPU for headless mode: {e}"));
            return 1;
        }
    };
    while !adapter.quit_requested() {
        headless.step(&mut adapter, 1.0 / 60.0, &[]);
        std::thread::sleep(Duration::from_millis(4));
    }
    0
}

/// Reports panics in scene code as protocol errors before the process dies.
fn install_panic_hook(tx: SceneTx) {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        tx.error(&format!("panic in host: {info}"));
        previous(info);
    }));
}
