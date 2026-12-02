//! Adapts a boxed Scene to rust_glass::App: drains the input channel before
//! every frame, applies window control messages, emits `ready` once.

use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};

use rust_glass::context::HostCommand;
use rust_glass::{App, Context, FrameInfo, Waker};
use rust_glass_ipc::HostInput;

use crate::{Scene, SceneTx};

/// One item from the stdin reader thread.
pub(crate) enum Input {
    /// A parsed protocol message (`Init` never appears here — consumed at startup).
    Msg(HostInput),
    /// A stdin line that is not valid protocol input for this version.
    Invalid(String),
    /// stdin closed: the parent is gone. Treated like Close.
    Eof,
}

pub(crate) struct Adapter {
    scene: Box<dyn Scene>,
    rx: Receiver<Input>,
    tx: SceneTx,
    ready_sent: bool,
    quit: bool,
    /// Shared with the reader thread: filled once the first update runs.
    wake_slot: Arc<Mutex<Option<Waker>>>,
}

impl Adapter {
    pub(crate) fn new(
        scene: Box<dyn Scene>,
        rx: Receiver<Input>,
        tx: SceneTx,
        wake_slot: Arc<Mutex<Option<Waker>>>,
    ) -> Self {
        Self {
            scene,
            rx,
            tx,
            ready_sent: false,
            quit: false,
            wake_slot,
        }
    }

    /// True after a Close or EOF was processed. The headless pump uses it;
    /// windowed mode exits through HostCommand::Close instead.
    pub(crate) fn quit_requested(&self) -> bool {
        self.quit
    }

    fn handle(&mut self, ctx: &mut Context, input: Input) {
        match input {
            Input::Eof => {
                self.quit = true;
                ctx.host_commands.push(HostCommand::Close);
            }
            Input::Invalid(error) => {
                self.tx.error(&format!("invalid protocol input: {error}"));
            }
            Input::Msg(HostInput::Close { .. }) => {
                self.quit = true;
                ctx.host_commands.push(HostCommand::Close);
            }
            Input::Msg(HostInput::Show { .. }) => ctx.show_window(),
            Input::Msg(HostInput::Hide { .. }) => ctx.hide_window(),
            Input::Msg(HostInput::Message { data, .. }) => self.scene.message(ctx, data),
            Input::Msg(HostInput::Init { .. }) => {
                log::warn!("unexpected second init message ignored");
            }
        }
    }
}

impl App for Adapter {
    fn setup(&mut self, ctx: &mut Context) {
        self.scene.setup(ctx);
    }

    fn update(&mut self, ctx: &mut Context, info: &FrameInfo) {
        if let Ok(mut slot) = self.wake_slot.lock()
            && slot.is_none()
        {
            *slot = ctx.waker();
        }
        while let Ok(input) = self.rx.try_recv() {
            self.handle(ctx, input);
        }
        self.scene.update(ctx, info);
        if !self.ready_sent {
            self.ready_sent = true;
            self.tx.write_msg(&rust_glass_ipc::HostOutput::ready());
        }
    }

    fn file_dropped(&mut self, ctx: &mut Context, path: &std::path::Path) {
        self.scene.file_dropped(ctx, path);
    }

    fn close_requested(&mut self, ctx: &mut Context) -> bool {
        self.scene.close_requested(ctx)
    }

    fn window_created(&mut self, window: &rust_glass::winit::window::Window) {
        self.scene.window_created(window);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Scene, SceneTx};
    use std::sync::mpsc;

    #[derive(Default)]
    struct Rec {
        messages: Vec<serde_json::Value>,
        updates: usize,
    }

    struct Recorder {
        state: Arc<Mutex<Rec>>,
    }

    impl rust_glass::App for Recorder {
        fn update(&mut self, _ctx: &mut rust_glass::Context, _info: &rust_glass::FrameInfo) {
            self.state.lock().unwrap().updates += 1;
        }
    }

    impl Scene for Recorder {
        fn message(&mut self, _ctx: &mut rust_glass::Context, data: serde_json::Value) {
            self.state.lock().unwrap().messages.push(data);
        }
    }

    fn frame(adapter: &mut Adapter, ctx: &mut rust_glass::Context, t: f64) {
        ctx.begin_frame(rust_glass::vec2(400.0, 300.0), 1.0, t, &[]);
        rust_glass::App::update(adapter, ctx, &rust_glass::FrameInfo::default());
        ctx.end_frame();
    }

    #[test]
    fn adapter_delivers_messages_before_update() {
        let (tx, _sink) = SceneTx::for_test();
        let (send, recv) = mpsc::channel();
        let state = Arc::new(Mutex::new(Rec::default()));
        let recorder = Box::new(Recorder {
            state: state.clone(),
        });
        let wake_slot = Arc::new(Mutex::new(None));
        let mut adapter = Adapter::new(recorder, recv, tx, wake_slot);

        send.send(Input::Msg(HostInput::message(serde_json::json!({"n": 1}))))
            .unwrap();
        send.send(Input::Msg(HostInput::message(serde_json::json!({"n": 2}))))
            .unwrap();

        let mut ctx = rust_glass::Context::new();
        frame(&mut adapter, &mut ctx, 0.0);

        let state = state.lock().unwrap();
        assert_eq!(state.messages.len(), 2);
        assert_eq!(state.messages[0]["n"], 1);
        assert_eq!(state.messages[1]["n"], 2);
        assert_eq!(state.updates, 1);
    }

    #[test]
    fn adapter_sends_ready_once() {
        let (tx, sink) = SceneTx::for_test();
        let (_send, recv) = mpsc::channel();
        let recorder = Box::new(Recorder {
            state: Arc::new(Mutex::new(Rec::default())),
        });
        let wake_slot = Arc::new(Mutex::new(None));
        let mut adapter = Adapter::new(recorder, recv, tx, wake_slot);

        let mut ctx = rust_glass::Context::new();
        for f in 0..2 {
            frame(&mut adapter, &mut ctx, f as f64 / 60.0);
        }
        let text = String::from_utf8(sink.lock().unwrap().clone()).unwrap();
        assert_eq!(text.matches("\"type\":\"ready\"").count(), 1, "{text}");
    }

    #[test]
    fn adapter_close_pushes_host_command_and_sets_quit() {
        let (tx, _sink) = SceneTx::for_test();
        let (send, recv) = mpsc::channel();
        let recorder = Box::new(Recorder {
            state: Arc::new(Mutex::new(Rec::default())),
        });
        let wake_slot = Arc::new(Mutex::new(None));
        let mut adapter = Adapter::new(recorder, recv, tx, wake_slot);

        send.send(Input::Msg(HostInput::close())).unwrap();
        let mut ctx = rust_glass::Context::new();
        frame(&mut adapter, &mut ctx, 0.0);

        assert!(adapter.quit_requested());
        assert!(
            ctx.host_commands
                .iter()
                .any(|c| matches!(c, rust_glass::context::HostCommand::Close)),
            "expected HostCommand::Close"
        );
    }
}
