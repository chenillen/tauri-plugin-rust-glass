# tauri-plugin-rust-glass — Design Spec

Date: 2026-12-02
Status: approved design, pre-implementation

## 1. Purpose

Make [rust-glass](https://github.com/MasterKPG/rust-glass) — a GPU-rendered immediate-mode
"Liquid Glass" UI framework (winit 0.30 + wgpu 30) — usable from Tauri 2 applications on
macOS, Windows and Linux, as a proper Tauri plugin (Rust crate + npm package).

## 2. The core constraint

rust-glass's `run()` owns the process event loop (winit). Tauri also owns the process event
loop (tao, a winit fork). On macOS exactly one event loop may exist per process, so rust-glass
cannot run inside the Tauri process. Tauri never exposes raw input events for its windows,
which rules out in-process hosting without fragile per-platform hacks.

**Decision: sidecar host process architecture** (approved by user).

## 3. Architecture

```
┌─ Tauri app process ─────────────┐         ┌─ host process (per window) ─┐
│  webview UI (HTML/JS)           │         │  rust-glass event loop      │
│     ↕ invoke/events             │         │  winit + wgpu, unmodified   │
│  tauri-plugin-rust-glass        │ NDJSON  │  rust-glass-host crate      │
│  (spawning, IPC, event routing) │ ←stdio→ │  user scenes (Rust, full    │
│                                 │  pipes  │  immediate-mode API)        │
└─────────────────────────────────┘         └─────────────────────────────┘
```

- **One host process per glass window.** rust-glass's event loop is single-window.
- **All interaction logic stays inside the host process** — immediate-mode widgets respond
  locally, no IPC round-trips for clicks/drags. Only high-level semantics cross the wire:
  window lifecycle + JSON messages in both directions.
- **rust-glass itself is not modified.** The host crate depends on the published crate
  (0.4.x). Everything needed is public API: `run()`, the `App` trait, `Context::waker()`,
  `hide_window()`/`show_window()`, `close_requested()`, the `window_created()` hook,
  `Context::host_commands` / `HostCommand` (for programmatic close), and the `headless`
  module for testing.

## 4. Repository layout

```
tauri-plugin-rust-glass/
├── Cargo.toml                  # workspace root
├── src/                        # crate: tauri-plugin-rust-glass
│   └── lib.rs (+ modules)
├── crates/
│   ├── rust-glass-host/        # crate: rust-glass-host — host binary library
│   └── rust-glass-ipc/         # crate: rust-glass-ipc — shared protocol types
├── guest-js/                   # npm package: tauri-plugin-rust-glass
├── permissions/                # tauri plugin permission files
├── examples/
│   └── demo/                   # full Tauri 2 example app (src-tauri + frontend)
│       └── src-tauri/src/bin/rust-glass-host.rs   # example scenes binary
├── docs/superpowers/specs/     # this spec
└── README.md
```

Three Rust crates:

- **`rust-glass-ipc`** — shared serde types for the protocol, depended on by both the plugin
  and the host crate. Guarantees both sides serialize identically. No other deps besides
  serde/serde_json.
- **`rust-glass-host`** — the library consumers use to build their host sidecar binary.
  Depends on `rust-glass` + `rust-glass-ipc`.
- **`tauri-plugin-rust-glass`** — the Tauri plugin. Depends on `tauri` + `rust-glass-ipc`.
  Notably does *not* depend on rust-glass/wgpu/winit — it only spawns processes.

## 5. IPC protocol

Newline-delimited JSON over stdin/stdout. Every message carries `"v": 1` (protocol version).
stdout is reserved for protocol messages — anything else a host prints there is skipped with
a warning by the parent. Scene logging must go to stderr (documented).

### Parent → child (stdin)

```json
{"v":1,"type":"init","scene":"settings","payload":{...}}
{"v":1,"type":"message","data":{...}}
{"v":1,"type":"close"}
{"v":1,"type":"show"}
{"v":1,"type":"hide"}
```

- The first line on stdin MUST be `init`. The host reads it synchronously before creating
  anything, so scene construction and window options can depend on `payload`.
- `message` is delivered to `Scene::message` before the next frame's `update`.
- `close` asks the host to end gracefully: it exits the rust-glass event loop (via
  `HostCommand::Close`), `run()` returns and destructors run before the process exits.
  Note this is loop-exit semantics — the scene's `close_requested` hook is NOT invoked
  (upstream rust-glass behavior; that hook only fires for user-initiated window close).
- `show`/`hide` map to rust-glass window visibility.

### Child → parent (stdout)

```json
{"v":1,"type":"ready"}
{"v":1,"type":"event","name":"save","data":{...}}
{"v":1,"type":"error","message":"..."}
```

- `ready` is emitted once after the first frame has been presented.
- `event` is user-defined, emitted by the scene via `SceneTx::emit`.
- `error` reports fatal or protocol errors (unknown scene, version mismatch, panic context).
- Process exit means the window is gone; exit code 0 = clean.

### Version handshake

If `init.v` differs from the host's protocol version, the host writes an `error` message and
exits with code 2. The plugin surfaces this as a failed `open()` call. Plugin and host crate
are versioned together; the handshake catches accidental mismatches.

### Lifecycle edge cases

- **stdin EOF** (parent died/crashed): the host treats it as `close` and exits — no orphaned
  glass windows.
- **App exit**: the plugin kills all remaining child processes on `RunEvent::Exit`.
- **Child crash/exit**: detected by a wait thread; plugin cleans up state and emits
  `rust-glass://closed`.
- Lines on stdout that fail to parse as protocol JSON are logged and skipped.

## 6. `rust-glass-host` crate API

```rust
// consumer's bin target, e.g. src-tauri/src/bin/rust-glass-host.rs
fn main() {
    rust_glass_host::Host::new()
        .scene("settings", |init| SettingsScene::new(init))
        .scene("overlay",  |init| OverlayScene::new(init))
        .run();
}
```

```rust
pub struct Init {
    pub payload: serde_json::Value,
    pub tx: SceneTx,
}

#[derive(Clone)]
pub struct SceneTx { /* Arc-wrapped, mutexed stdout writer */ }
impl SceneTx {
    /// Send a named event with JSON data to the Tauri app.
    pub fn emit(&self, name: &str, data: serde_json::Value);
    /// Report an error to the Tauri app.
    pub fn error(&self, message: &str);
}

/// A scene is a rust-glass App plus optional host integration.
pub trait Scene: rust_glass::App {
    /// Window settings. Default: `Options::default()`.
    fn options(&self) -> rust_glass::Options { Default::default() }
    /// Called for each `message` sent from the Tauri app, before `update`.
    fn message(&mut self, _ctx: &mut rust_glass::Context, _data: serde_json::Value) {}
}
```

Behavior of `Host::run()`:

1. Reads the `init` line synchronously (10 s timeout, then exit code 2).
2. Validates protocol version, resolves the scene name in the registry; unknown → `error` +
   exit code 2.
3. Constructs the scene via its factory, reads `options()`.
4. Spawns the stdin reader thread: lines → queue (+ `close`/`show`/`hide` control messages),
   then wakes the event loop via the waker slot. EOF → enqueue quit.
5. Runs `rust_glass::run(options, adapter)` on the main thread. The adapter implements
   `rust_glass::App` and delegates to the scene; before each `update` it drains the queue:
   `message` → `scene.message(...)`; `close` → push `HostCommand::Close` (fallback:
   `std::process::exit(0)`); `show`/`hide` → `ctx.show_window()/hide_window()`.
6. Captures `ctx.waker()` into the shared slot on the first frame.
7. Emits `ready` after the first successful frame present.
8. Hidden `--headless` flag: instead of `run()`, drives `rust_glass::headless::Headless` in a
   pump loop (no GPU/window needed). Used by integration tests; not a public feature.

Panics in scene code: the default panic hook is wrapped so panic messages are written as
`error` protocol messages before the process dies.

## 7. `tauri-plugin-rust-glass` crate API

Plugin name: `rust-glass`.

```rust
pub struct Builder {
    host_binary: Option<PathBuf>,   // override for tests/custom layouts
}
impl Builder {
    pub fn new() -> Self;
    pub fn host_binary(mut self, path: impl Into<PathBuf>) -> Self;
    pub fn build<R: Runtime>(self) -> TauriPlugin<R>;
}

// usage
tauri::Builder::default()
    .plugin(tauri_plugin_rust_glass::Builder::new().build())
```

Rust-facing API via extension trait:

```rust
pub trait GlassExt<R: Runtime> {
    fn glass(&self) -> Glass<'_, R>;
}
impl<R: Runtime> Glass<'_, R> {
    /// Spawn a host process, wait for `ready`, return its window id.
    pub async fn open(&self, scene: &str, payload: serde_json::Value) -> Result<String>;
    pub fn post(&self, id: &str, data: serde_json::Value) -> Result<()>;
    pub fn close(&self, id: &str) -> Result<()>;   // graceful; process exit follows
    pub fn show(&self, id: &str) -> Result<()>;
    pub fn hide(&self, id: &str) -> Result<()>;
    pub fn list(&self) -> Vec<String>;             // live window ids
}
```

JS-facing commands (same operations, camelCase args):

| command | args | returns |
|---|---|---|
| `open` | `{ scene, payload? }` | `{ id }` (resolves after `ready`, 10 s timeout) |
| `post` | `{ id, data }` | — |
| `close` | `{ id }` | — |
| `show` / `hide` | `{ id }` | — |

Events emitted on the app (JS `listen`):

- `rust-glass://ready` → `{ id }` (informational; `open` already awaits readiness)
- `rust-glass://event` → `{ id, name, data }`
- `rust-glass://closed` → `{ id, clean: boolean }`
- `rust-glass://error` → `{ id, message }` (protocol errors, scene panics, host-reported errors)

### Host binary resolution

Default resolution order:

1. `host_binary` override if configured.
2. Tauri sidecar semantics mirroring `tauri-plugin-shell`: `<exe-dir>/rust-glass-host-<target-triple>[.exe]`
   in bundled apps; in development, the same filename under the externalBin directory
   (`src-tauri/binaries/` by convention). Exact semantics to be verified against
   tauri-plugin-shell's source during implementation and matched.
3. Executable `rust-glass-host` on `PATH` as a last-resort fallback (useful for tests).

### Implementation notes

- Child spawning with piped stdin/stdout/stderr. stderr is pumped on its own thread and
  forwarded to the `log` crate.
- One stdout reader thread + one wait thread per child. `open()` coordination via
  oneshot channels keyed in the pending map.
- On plugin drop / `RunEvent::Exit`, all children are killed.
- All shared state behind `Mutex`; no blocking the async runtime on IO — command handlers
  that wait (`open`) are async and use `tokio::task::spawn_blocking` or thread+oneshot
  patterns.

## 8. guest-js package

npm package `tauri-plugin-rust-glass`, TypeScript, built with `tsc` (ESM + types):

```ts
export function open(scene: string, payload?: unknown): Promise<string>;
export function post(id: string, data: unknown): Promise<void>;
export function close(id: string): Promise<void>;
export function show(id: string): Promise<void>;
export function hide(id: string): Promise<void>;
export function onGlassEvent(id: string, handler: (name: string, data: unknown) => void): Promise<UnlistenFn>;
export function onGlassClosed(id: string, handler: (clean: boolean) => void): Promise<UnlistenFn>;
```

`onGlassEvent(id, …)` filters the global `rust-glass://event` stream by window id so callers
get a per-window API. An unfiltered `listen`-style export is also provided.

## 9. Permissions

Standard Tauri plugin layout: `permissions/autogenerated/commands/<cmd>.toml` per command
plus `permissions/default.toml` enabling all five commands. Uses the plugin ACL identifier
`rust-glass`.

## 10. Example app — `examples/demo`

A complete Tauri 2 app:

- **Frontend** (vanilla TS + Vite): buttons to open each scene, inputs to post messages, a
  live log of incoming glass events.
- **`src-tauri`**: registers the plugin; `src/bin/rust-glass-host.rs` defines two scenes:
  - `settings` — a glass `Panel` with slider/toggle/segmented/text field demonstrating
    `message` in (e.g. set volume from JS) and `event` out (e.g. `save` with current values).
  - `overlay` — small borderless always-on-top window (`window_created` hook: no decorations,
    always-on-top) showing how window styling is scene-controlled.
- `beforeDevCommand`/`beforeBuildCommand` run a script that builds the host binary and copies
  it to `binaries/rust-glass-host-<target-triple>` (the standard Tauri sidecar flow),
  implemented as a small portable node script in the example.

## 11. Testing strategy

1. **Unit tests** — protocol serde round-trips in `rust-glass-ipc`; queue/adapter logic in
   `rust-glass-host` (headless paths); plugin state bookkeeping with a fake child.
2. **Integration test** — `rust-glass-host` ships a test scene binary used by
   `tests/protocol.rs`: spawn it with `--headless`, assert: init handshake → `ready`;
   `message` in → scene emits echo `event`; `close` → clean exit. Runs without a GPU.
3. **End-to-end manual verification** — run `examples/demo` on macOS (the dev machine):
   open both scenes, drag sliders, verify events arrive in the webview, verify
   hide/show/close, verify no orphan processes after quit.
4. **Windows/Linux** — compile-verified only (`cargo check --target …` best-effort);
   README states this honestly. All platform-dependent behavior lives in unmodified
   rust-glass/winit/wgpu, which upstream tests on all three OSes.

## 12. Non-goals for v1 (explicit)

- No rendering inside or behind the webview window.
- No multiple windows per host process.
- No JS-declarative widget schema — scenes are authored in Rust.
- No mobile (iOS/Android).
- No upstream modification of rust-glass (uses published crate; fork discussion only if a
  future need arises, e.g. multi-window support).

## 13. Naming & metadata

- Repository directory: `~/Codes/OpenSource/tauri-plugin-rust-glass` (new, empty; git init'ed).
- Crates: `tauri-plugin-rust-glass`, `rust-glass-host`, `rust-glass-ipc` — all
  `MIT OR Apache-2.0` (matching rust-glass).
- npm: `tauri-plugin-rust-glass`.
- rust-glass dependency: `0.4` from crates.io (fallback to git pin only if a blocking API
  issue is found).
