//! Test scenes exercised by tests/protocol.rs. Not part of the public API.

use rust_glass::{Color, Context, FrameInfo};
use rust_glass_host::{Host, Scene, SceneTx};

struct Echo {
    tx: SceneTx,
}

impl rust_glass::App for Echo {
    fn update(&mut self, ctx: &mut Context, _info: &FrameInfo) {
        // Minimal visible content so the frame pipeline has something to draw.
        let screen = ctx.screen;
        ctx.background()
            .fill(screen.expand(64.0), 8.0, Color::INDIGO);
    }
}

impl Scene for Echo {
    fn message(&mut self, _ctx: &mut Context, data: serde_json::Value) {
        self.tx.emit("echo", data);
    }
}

fn main() {
    Host::new().scene("echo", |init| Echo { tx: init.tx }).run();
}
