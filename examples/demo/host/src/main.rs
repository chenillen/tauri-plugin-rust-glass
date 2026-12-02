//! The demo's glass host binary: scenes authored in Rust with the full
//! rust-glass API. Compiled next to the demo app in dev, bundled as a
//! sidecar in release builds.

use rust_glass_host::rust_glass::prelude::*;
use rust_glass_host::{Host, Init, Scene, SceneTx, rust_glass, serde_json};

// ---------- settings scene ----------

struct Settings {
    tx: SceneTx,
    volume: f32,
    wifi: bool,
    range: usize,
    name: String,
}

impl Settings {
    fn new(init: Init) -> Self {
        let Init { payload, tx } = init;
        Self {
            tx,
            volume: payload["volume"].as_f64().unwrap_or(0.3) as f32,
            wifi: payload["wifi"].as_bool().unwrap_or(true),
            range: 0,
            name: String::new(),
        }
    }
}

impl App for Settings {
    fn update(&mut self, ctx: &mut Context, _info: &FrameInfo) {
        let screen = ctx.screen;
        ctx.background().gradient(
            screen.expand(64.0),
            0.0,
            Color::INDIGO,
            Color::ORANGE,
            vec2(0.5, 0.5),
        );

        let panel = Rect::from_center_size(screen.center(), vec2(380.0, 320.0));
        Panel::new("main", panel).padding(22.0).show(ctx, |ui| {
            ui.heading("Glass settings");
            if ui.slider(&mut self.volume, 0.0..=1.0).changed() {
                self.tx
                    .emit("changed", serde_json::json!({ "volume": self.volume }));
            }
            if ui.toggle(&mut self.wifi, "Wi-Fi").changed() {
                self.tx
                    .emit("changed", serde_json::json!({ "wifi": self.wifi }));
            }
            ui.segmented(&mut self.range, &["Day", "Week", "Month"]);
            ui.text_edit(&mut self.name, "Name");
            if ui.prominent_button("Save").clicked() {
                self.tx.emit(
                    "save",
                    serde_json::json!({
                        "volume": self.volume,
                        "wifi": self.wifi,
                        "range": self.range,
                        "name": self.name,
                    }),
                );
            }
        });
    }
}

impl Scene for Settings {
    fn options(&self) -> Options {
        Options {
            title: "Glass settings".into(),
            size: (480.0, 420.0),
            ..Default::default()
        }
    }

    fn message(&mut self, _ctx: &mut Context, data: serde_json::Value) {
        match data["type"].as_str() {
            Some("set-volume") => {
                if let Some(v) = data["value"].as_f64() {
                    self.volume = v as f32;
                }
            }
            Some("set-wifi") => {
                if let Some(v) = data["value"].as_bool() {
                    self.wifi = v;
                }
            }
            _ => log::warn!("unknown message: {data}"),
        }
    }
}

// ---------- overlay scene ----------

struct Overlay {
    tx: SceneTx,
    clicks: u32,
}

impl App for Overlay {
    fn update(&mut self, ctx: &mut Context, _info: &FrameInfo) {
        let screen = ctx.screen;
        // Wallpaper-ish backdrop so the glass has something to bend.
        ctx.background().gradient(
            screen.expand(64.0),
            0.0,
            Color::TEAL,
            Color::PURPLE,
            vec2(0.5, 0.5),
        );

        let panel = Rect::from_center_size(screen.center(), vec2(220.0, 140.0));
        Panel::new("main", panel).padding(18.0).show(ctx, |ui| {
            ui.heading("Overlay");
            if ui.prominent_button("Ping").clicked() {
                self.clicks += 1;
                self.tx
                    .emit("ping", serde_json::json!({ "count": self.clicks }));
            }
        });
    }

    // window_created is part of rust_glass::App, not Scene — implement it here.
    fn window_created(&mut self, window: &rust_glass::winit::window::Window) {
        use rust_glass::winit::window::WindowLevel;
        window.set_decorations(false);
        window.set_window_level(WindowLevel::AlwaysOnTop);
    }
}

impl Scene for Overlay {
    fn options(&self) -> Options {
        Options {
            title: "Glass overlay".into(),
            size: (260.0, 180.0),
            ..Default::default()
        }
    }
}

fn main() {
    Host::new()
        .scene("settings", Settings::new)
        .scene("overlay", |init| Overlay {
            tx: init.tx,
            clicks: 0,
        })
        .run();
}
