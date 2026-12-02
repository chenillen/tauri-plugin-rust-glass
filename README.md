<p align="center">
  <img src=".github/header.jpg" alt="tauri-plugin-rust-glass — Liquid Glass windows for Tauri 2 apps" width="100%" />
</p>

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
and rust-glass runs completely unmodified.

## Platform support

| Platform | Status |
|----------|--------|
| macOS    | Runtime-verified (the demo app in `examples/demo` was exercised end-to-end) |
| Windows  | Compile-verified for the plugin and host crates — runtime behavior inherits from rust-glass/winit/wgpu, which upstream tests on Windows |
| Linux    | Compile-tested in CI with Tauri/winit system dependencies installed. Runtime behavior inherits from rust-glass/winit/wgpu upstream |

Mobile (iOS/Android) is not supported.

## Usage

A working example of everything below is in [`examples/demo`](examples/demo).

### 1. Rust dependencies

In your Tauri app's `src-tauri/Cargo.toml`:

```toml
[dependencies]
tauri-plugin-rust-glass = "0.1.1"
```

The host binary is a separate crate in your workspace and depends on `rust-glass-host`:

```toml
[dependencies]
rust-glass-host = "0.1.1"
log = "0.4"
```

Keep both packages on the same release. The plugin deliberately does **not** re-export or
depend on the host runtime, so your Tauri app does not transitively compile the GPU/windowing
stack except when building the host binary itself. `rust-glass-host` re-exports the exact
`rust_glass` and `serde_json` crates scene code should use.

### 2. Write your scenes

A scene is a plain rust-glass app with optional host integration: `message()` receives JSON
from the Tauri app and `tx.emit()` sends events back.

```rust
use rust_glass_host::rust_glass::prelude::*;
use rust_glass_host::{rust_glass, serde_json, Host, Scene, SceneTx};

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

The recommended layout is a small host package beside `src-tauri`:

```toml
[package]
name = "my-glass-host"
publish = false

[[bin]]
name = "rust-glass-host"
path = "src/main.rs"
```

The demo uses `examples/demo/host` for this package. Keeping it outside the Tauri app
package avoids a circular build problem: Tauri validates `externalBin` while compiling
the app package, so the sidecar cannot first be produced by that same package.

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

const id = await open('settings', { volume: 0.3 });
await onGlassEvent(id, (name, data) => {
  if (name === 'save') console.log('user saved', data);
});
await onGlassClosed(id, (clean) => console.log('closed'));
await post(id, { type: 'set-volume', value: 0.9 });
await close(id); // writes a close request; the exit arrives through onGlassClosed
```

`open` resolves when the host has processed init and completed its startup UI update path.
It is not a post-present compositor guarantee, because rust-glass/winit does not currently
expose that guarantee cross-platform.

### Host binary discovery

Unless `tauri_plugin_rust_glass::Builder::host_binary(...)` overrides it, the plugin looks for:

1. `rust-glass-host-<target-triple>[.exe]` beside the app executable (Tauri sidecar naming);
2. `rust-glass-host[.exe]` beside the app executable or in Cargo's `deps` directory;
3. either executable host-binary name on `PATH` (the triple-specific name still wins).

In dev, build the host package before launching the app so the plain binary is beside the
app executable in Cargo's target directory. The demo automates this through its
`beforeDevCommand`.

### Bundling for release

Add the external binary to `tauri.conf.json`:

```json
{
  "bundle": {
    "externalBin": ["binaries/rust-glass-host"]
  }
}
```

Build and copy it before Tauri compiles/bundles the app:

```bash
TRIPLE=$(rustc -vV | sed -n 's/^host: //p')
cargo build --release -p my-glass-host --bin rust-glass-host
mkdir -p src-tauri/binaries
cp target/release/rust-glass-host "src-tauri/binaries/rust-glass-host-$TRIPLE"
```

On Windows the sidecar name is `rust-glass-host-x86_64-pc-windows-msvc.exe`. For cross
builds, set `TRIPLE` to the target triple, pass `--target "$TRIPLE"` to cargo, and copy
from `target/$TRIPLE/release` to `src-tauri/binaries/rust-glass-host-$TRIPLE` — the
sidecar name must carry the target triple for Tauri to locate the binary. The demo's
`examples/demo/scripts/prepare-sidecar.mjs` is a complete implementation.

## API summary

| JS (guest-js) | Rust (`app.glass()`) | Effect |
| --- | --- | --- |
| `open(scene, payload?) → id` | `open(scene, payload).await → Result<String>` | spawn host and wait for readiness/startup failure |
| `post(id, data)` | `post(id, data) → Result<()>` | JSON to `Scene::message` |
| `close(id)` / `show(id)` / `hide(id)` | same | write lifecycle requests |
| `onGlassEvent(id, fn)` | — | scene's `tx.emit(name, data)` events |
| `onGlassClosed(id, fn)` | — | process exit, clean or not |
| `onGlassError(id, fn)` | — | protocol errors, scene panics |

The Rust API returns typed `tauri_plugin_rust_glass::Error` values such as
`WindowNotFound`, `HostBinaryNotFound`, `StartupTimeout`, and `HostExitedBeforeReady`.
Tauri command handlers serialize those errors as plain strings for JavaScript.

Tauri events for custom listeners: `rust-glass://ready` `{id}`,
`rust-glass://event` `{id, name, data}`, `rust-glass://closed` `{id, clean}`,
`rust-glass://error` `{id, message}`.

## Protocol (advanced)

Host binaries speak newline-delimited JSON on stdio, versioned with `"v": 1`. The version
is validated on every message. stdin: `init` (first line, always), `message`, `close`,
`show`, `hide`. stdout: `ready`, `event`, `error`. stdin EOF means "parent is gone" — the
host exits. Types are shared in the `rust-glass-ipc` crate; `rust-glass-host` implements
the runtime, so you only need this if you're debugging or writing a non-Rust host.

## Migrating from 0.1.0 to 0.1.1

0.1.1 keeps wire protocol v1 but makes the crate boundary explicit:

1. Add `rust-glass-host = "0.1.1"` to the crate that builds your host binary.
2. Replace `tauri_plugin_rust_glass::host::...` imports with `rust_glass_host::...`.
   The plugin no longer re-exports the host runtime.
3. Prefer moving the host binary out of the Tauri app package, as in
   `examples/demo/host`, so release sidecar preparation is reproducible.
4. Rust plugin calls now return typed errors instead of `Result<_, String>`; JavaScript
   command errors remain strings.
5. Host-binary lookup now prefers the triple-specific sidecar name over the plain binary
   when both exist. Unix PATH entries must be executable.
6. `close()` means the close request was written successfully; process completion is
   still reported through `rust-glass://closed`.

## Repository layout

- `src/` — the lightweight plugin crate (`tauri-plugin-rust-glass`)
- `crates/rust-glass-ipc` — shared protocol types
- `crates/rust-glass-host` — library for authoring host binaries
- `guest-js/` — the npm package
- `permissions/` — Tauri ACL definitions
- `examples/demo` — full working Tauri 2 app
- `examples/demo/host` — the demo's separate host-binary crate

## Development

```bash
# Tauri validates externalBin while compiling the demo, so prepare it once first.
cd examples/demo && node scripts/prepare-sidecar.mjs dev && cd ../..

cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cd guest-js && npm ci && npm run build && cd ..
cd examples/demo && npm ci && npm run tauri -- dev
```

`rust-glass-host`'s protocol integration tests need a GPU adapter even in headless mode.
CI runs the GPU-free test suites and compile/lint checks for the full workspace.

## Releasing (for maintainers)

Pushing a version tag publishes the three Rust crates and the npm package through
`.github/workflows/release.yml` using trusted publishing/OIDC — no API tokens stored in
the repository.

```bash
# 1. Set [workspace.package].version and guest-js/package.json version to X.Y.Z.
# 2. Commit and tag:
git tag vX.Y.Z
git push origin vX.Y.Z
```

The workflow verifies all versions match the tag, runs compile/tests/builds, publishes
crates in dependency order (`rust-glass-ipc` → `rust-glass-host` →
`tauri-plugin-rust-glass`), then publishes `guest-js` with npm provenance.

One-time setup:

1. Publish the first version of each crate/package manually so the publisher entries can
   be attached to existing packages.
2. For each crates.io package: Settings → Trusted Publishing → add GitHub publisher for
   this repository, workflow `release.yml`, no environment.
3. For the npm package: create a granular access token (npmjs.com → Access Tokens →
   Generate New Token → Granular Access Token) with read/write permission on
   `tauri-plugin-rust-glass` and "bypass 2FA" enabled, then store it as the
   `NPM_TOKEN` repository secret (Settings → Secrets and variables → Actions).

## License

[MIT](LICENSE)
