# tauri-plugin-rust-glass

Use [rust-glass](https://github.com/MasterKPG/rust-glass) Liquid Glass UI windows in
Tauri 2 apps — GPU-rendered, native, frosted-glass interfaces on macOS, Windows, and Linux.

```
┌─ Tauri app process ─────────────┐         ┌─ host process (per window) ─┐
│  webview UI (HTML/JS)           │         │  rust-glass event loop      │
│     ↕ invoke/events             │         │  winit + wgpu, unmodified   │
│  tauri-plugin-rust-glass        │ NDJSON  │  rust-glass-host crate      │
│  (spawning, IPC, event routing) │ ←stdio→ │  your scenes (Rust, full    │
│                                 │  pipes  │  immediate-mode API)        │
└─────────────────────────────────┘         └─────────────────────────────┘
```

**Why a separate process?** rust-glass's event loop (winit) must own its process's main
thread, and so must Tauri's (tao) — and macOS allows exactly one event loop per process.
The plugin therefore spawns one small host process per glass window and speaks
newline-delimited JSON with it over stdio. GPU or scene crashes can't take down your app,
and rust-glass runs completely unmodified (the plugin depends on the published crate,
so you track upstream releases).

## Platform support

| Platform | Status |
|----------|--------|
| macOS    | Runtime-verified (the demo app in `examples/demo` was exercised end-to-end) |
| Windows  | Compile-verified (`cargo check --target x86_64-pc-windows-msvc` passes for the plugin and host crates) — runtime behavior inherits from rust-glass/winit/wgpu, which upstream tests on Windows |
| Linux    | Not fully verified. `rust-glass-ipc` cross-compiles cleanly; the full plugin cannot be cross-checked from macOS because tauri's Linux backend needs system C libraries (glib/gtk/webkit2gtk) in a Linux sysroot — an environment limitation, not a code one. On a real Linux machine, `cargo check` after installing winit's documented system packages (Debian/Ubuntu: `libgtk-3-dev libwebkit2gtk-4.1-dev` for tauri, plus wayland/xcb dev packages for winit) is the verification path. Runtime behavior inherits from rust-glass/winit/wgpu upstream |

Mobile (iOS/Android) is not supported.

## Usage

A working example of everything below is in [`examples/demo`](examples/demo).

### 1. Rust dependencies

In your `src-tauri/Cargo.toml`:

```toml
[dependencies]
tauri-plugin-rust-glass = "0.1"
```

One dependency is enough: the plugin re-exports the host library as
`tauri_plugin_rust_glass::host`, which in turn re-exports `rust_glass` and `serde_json` —
so your scenes always use the exact crate instances the host library expects, with no
version alignment to manage. (The host library is also published standalone as
`rust-glass-host` if you prefer a split-workspace layout.)

### 2. Write your scenes — `src-tauri/src/bin/rust-glass-host.rs`

Scenes are plain rust-glass apps with the full immediate-mode API, plus optional
host integration: `message()` receives JSON from the Tauri app, `tx.emit()` sends
events back.

```rust
use tauri_plugin_rust_glass::host::rust_glass::prelude::*;
use tauri_plugin_rust_glass::host::{rust_glass, serde_json, Host, Scene, SceneTx};

struct Settings {
    tx: SceneTx,
    volume: f32,
}

impl App for Settings {
    fn update(&mut self, ctx: &mut Context, _info: &FrameInfo) {
        let screen = ctx.screen;
        let panel = Rect::from_center_size(screen.center(), vec2(380.0, 200.0));
        Panel::new("main", panel).padding(22.0).show(ctx, |ui| {
            ui.heading("Settings");
            ui.slider(&mut self.volume, 0.0..=1.0);
            if ui.prominent_button("Save").clicked() {
                self.tx.emit("save", serde_json::json!({ "volume": self.volume }));
            }
        });
    }
}

impl Scene for Settings {
    fn message(&mut self, _ctx: &mut Context, data: serde_json::Value) {
        if data["type"].as_str() == Some("set-volume") {
            self.volume = data["value"].as_f64().unwrap_or(self.volume as f64) as f32;
        }
    }
}

fn main() {
    Host::new()
        .scene("settings", |init| Settings {
            tx: init.tx,
            volume: init.payload["volume"].as_f64().unwrap_or(0.5) as f32,
        })
        .run();
}
```

Register it as a second binary in `src-tauri/Cargo.toml`:

```toml
[[bin]]
name = "rust-glass-host"
path = "src/bin/rust-glass-host.rs"
```

In **dev**, cargo builds it next to your app executable automatically — nothing else
to wire. The plugin also finds `rust-glass-host-<target-triple>` (sidecar naming) and
binaries on `PATH`.

**Rules for scene authors:**

- stdout is the protocol channel — never print to it. Use `log`/stderr for diagnostics.
- One window per process: heavy scenes cost one process each, lightweight ones are cheap.
- Custom window styling (always-on-top, no decorations, positioning) goes in
  `rust_glass::App::window_created`, which hands you the raw `winit` window.

### 3. Register the plugin — `src-tauri/src/main.rs`

```rust
fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_rust_glass::Builder::new().build())
        .run(tauri::generate_context!())
        .expect("error while running application");
}
```

### 4. Capability — `src-tauri/capabilities/default.json`

```json
{
  "permissions": ["core:default", "rust-glass:default"]
}
```

### 5. JavaScript

```bash
npm install tauri-plugin-rust-glass
```

```ts
import { open, post, close, onGlassEvent, onGlassClosed } from 'tauri-plugin-rust-glass';

const id = await open('settings', { volume: 0.3 });   // resolves after first frame
await onGlassEvent(id, (name, data) => {
  if (name === 'save') console.log('user saved', data);
});
await onGlassClosed(id, (clean) => console.log('closed'));
await post(id, { type: 'set-volume', value: 0.9 });   // reaches Scene::message
await close(id);                                      // graceful shutdown
```

### Bundling for release

`tauri build` needs the host binary as an external binary resource. Add to
`tauri.conf.json`:

```json
"bundle": { "externalBin": ["binaries/rust-glass-host"] }
```

and copy the release binary into place before building (Tauri's standard sidecar flow):

```bash
TRIPLE=$(rustc -vV | sed -n 's/^host: //p')
cargo build --release --bin rust-glass-host
mkdir -p src-tauri/binaries
cp ../target/release/rust-glass-host "src-tauri/binaries/rust-glass-host-$TRIPLE"
```

(On Windows the file name keeps its `.exe` extension before the triple suffix:
`rust-glass-host-x86_64-pc-windows-msvc.exe`.)

## API summary

| JS (guest-js) | Rust (`app.glass()`) | Effect |
| --- | --- | --- |
| `open(scene, payload?) → id` | `open(scene, payload).await → id` | spawn host, resolve after first frame |
| `post(id, data)` | `post(id, data)` | JSON to `Scene::message` |
| `close(id)` / `show(id)` / `hide(id)` | same | window lifecycle |
| `onGlassEvent(id, fn)` | — | scene's `tx.emit(name, data)` events |
| `onGlassClosed(id, fn)` | — | process exit, clean or not |
| `onGlassError(id, fn)` | — | protocol errors, scene panics |

Tauri events (for custom listeners): `rust-glass://ready` `{id}`,
`rust-glass://event` `{id, name, data}`, `rust-glass://closed` `{id, clean}`,
`rust-glass://error` `{id, message}`.

## Protocol (advanced)

Host binaries speak newline-delimited JSON on stdio, versioned with `"v": 1`.
stdin: `init` (first line, always), `message`, `close`, `show`, `hide`.
stdout: `ready`, `event`, `error`. stdin EOF means "parent is gone" — the host exits.
Types are shared in the `rust-glass-ipc` crate; `rust-glass-host` implements the runtime,
so you only need this if you're debugging or writing a non-Rust host.

## Repository layout

- `src/` — the plugin crate (`tauri-plugin-rust-glass`)
- `crates/rust-glass-ipc` — shared protocol types
- `crates/rust-glass-host` — library for authoring host binaries
- `guest-js/` — the npm package
- `permissions/` — Tauri ACL definitions
- `examples/demo` — full working Tauri 2 app with settings + overlay scenes

## Development

```bash
cargo test --workspace        # all tests (protocol integration included)
cd examples/demo && npm install && npm run tauri dev   # run the demo
```

Note for this machine: cross-compile checks need rustup's toolchain explicitly —
Homebrew's cargo/rustc shadow the rustup shims on `PATH`:
`rustup target add --toolchain stable-aarch64-apple-darwin <triple>`, then run cargo as
`~/.rustup/toolchains/stable-aarch64-apple-darwin/bin/cargo` with `RUSTC` pointing at the
matching rustc.

## Releasing (for maintainers)

Releases are automated: pushing a version tag publishes all three crates to
crates.io via `.github/workflows/release.yml` using
[trusted publishing](https://crates.io/docs/trusted-publishing) — no API tokens
stored anywhere.

```bash
# 1. bump `version` to X.Y.Z in all three manifests:
#    Cargo.toml, crates/rust-glass-ipc/Cargo.toml, crates/rust-glass-host/Cargo.toml
# 2. commit, then:
git tag vX.Y.Z
git push origin vX.Y.Z   # the workflow verifies versions match, tests, publishes
```

The workflow publishes in dependency order (`rust-glass-ipc` → `rust-glass-host` →
`tauri-plugin-rust-glass`) with index-propagation retries, and skips crates already
published at that version, so re-running a failed tag is safe.

**One-time setup** (because trusted publishing can only be configured for crates
that already exist):

1. Publish `0.1.0` manually once, in dependency order:
   `cargo publish -p rust-glass-ipc` → `cargo publish -p rust-glass-host` →
   `cargo publish -p tauri-plugin-rust-glass` (local `cargo login` token;
   crates.io also requires a verified email on your account).
2. On each crate's crates.io page: Settings → Trusted Publishing → Add GitHub publisher:
   repository owner `chenillen`, repository `tauri-plugin-rust-glass`,
   workflow filename `release.yml`, environment empty.

## License

[MIT](LICENSE)
