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
    /// stdin closed: the parent is gone. Treated like Close.
    Eof,
}

pub(crate) struct Adapter {
    scene: Box<dyn Scene>,
    rx: Receiver<Input>,
    tx: SceneTx,
    ready_sent: bool,
    quit: bool,
    /// Shared with the reader thread: filled once the first frame runs.
    wake_slot: Arc<Mutex<Option<Waker>>>,
}

impl Adapter {
    pub(crate) fn new(
        scene: Box<dyn Scene>,
        rx: Receiver<Input>,
        tx: SceneTx,
        wake_slot: Arc<Mutex<Option<Waker>>>,
    ) -> Self {
        Self { scene, rx, tx, ready_sent: false, quit: false, wake_slot }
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
        if let Ok(mut slot) = self.wake_slot.lock() {
            if slot.is_none() {
                *slot = ctx.waker();
            }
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
