# Whole-Project Refactor Design

Date: 2026-12-02
Status: approved design, awaiting implementation planning
Target version: 0.1.1

## 1. Purpose

Refactor `tauri-plugin-rust-glass` across internals, architecture, packaging, documentation,
testing, and developer experience. The project remains a Tauri 2 plugin for using rust-glass
Liquid Glass UI windows through one native host process per window. The refactor improves
long-term maintainability and release quality without changing the fundamental sidecar-host
architecture.

The user has explicitly approved pre-1.0 breaking API changes where they produce a cleaner
long-term design. No git commits will be created unless the user explicitly reverses the
current no-commit instruction.

## 2. Approved architectural direction

Keep three publishable Rust crates, but make their dependency direction strict and honest:

```text
rust-glass-ipc
  ↑                 ↑
  │                 │
rust-glass-host     tauri-plugin-rust-glass
  (window runtime)   (Tauri/process/API layer)
```

- `rust-glass-ipc` owns versioned wire types, serialization, parsing, and validation.
- `rust-glass-host` owns all rust-glass/winit/wgpu-facing runtime code: scene registration,
  frame/input adaptation, process startup, and host-side protocol implementation.
- `tauri-plugin-rust-glass` owns only the lightweight Tauri-facing plugin: process lifecycle,
  host-binary resolution, command handlers, Tauri state, events, and the Rust-facing `Glass`
  API.

`tauri-plugin-rust-glass` will no longer depend on or re-export `rust-glass-host`. Consumers
will explicitly use:

```toml
tauri-plugin-rust-glass = "0.1.1"
rust-glass-host = "0.1.1"
```

`rust-glass-host` continues re-exporting `rust_glass` and `serde_json`, so scene authors still
use the exact crate instances expected by the host library.

The fundamental runtime behavior remains unchanged: one host process per glass window,
newline-delimited JSON over stdio, rust-glass unmodified, and widget interaction handled
locally inside the host process.

## 3. Module structure

### Plugin crate

Split the current mixed process/state implementation into focused modules:

- `src/lib.rs` — public plugin builder, `Glass`, `GlassExt`, and crate-level documentation.
- `src/commands.rs` — thin Tauri command adapters only.
- `src/child.rs` — host process spawning, stdin writes, stdout/stderr pumping, exit watching,
  kill/drop behavior.
- `src/state.rs` — window registry, lifecycle state, event sequencing, Tauri event emission.
- `src/resolve.rs` — host-binary resolution.
- `src/error.rs` — typed plugin errors and serialization for Tauri commands.
- `src/models.rs` — event payload types or shared plugin-side data types if needed.

### Host crate

Split public API and runtime implementation by responsibility:

- `src/lib.rs` — crate documentation and selective public re-exports.
- `src/host.rs` — `Host` registry and `run` entry point.
- `src/scene.rs` — `Scene`, `Init`, and `SceneTx`.
- `src/adapter.rs` — rust-glass `App` adapter and per-frame input handling.
- `src/runner.rs` — init handshake, stdin reader, headless/windowed run loop, panic hook.

### IPC crate

Keep the crate small and dependency-light. Implementation may be split into codec/validation
modules if that improves clarity, but no additional runtime responsibility belongs here.

## 4. Public API design

### Rust plugin API

Keep the existing operation names:

```rust
open(scene, payload).await
post(id, data)
close(id)
show(id)
hide(id)
list()
```

Replace public `Result<_, String>` with a typed plugin error enum. Tauri command handlers
serialize errors as plain strings for JavaScript consumers, while Rust callers can inspect
meaningful error variants. Error categories distinguish at least:

- host binary resolution failure;
- process spawn or stdin write failure;
- unknown window id;
- startup timeout;
- host-reported error;
- host exit before startup completed;
- poisoned internal state.

The exact variants are implementation details, but they must be stable enough for meaningful
exhaustive matching by Rust consumers.

### Rust host API

Keep the scene authoring model unchanged:

```rust
Host::new()
    .scene("settings", |init| Settings::new(init))
    .run();
```

`Scene`, `Init`, `SceneTx`, `rust_glass`, and `serde_json` remain public through
`rust-glass-host`. `SceneTx::emit` and `SceneTx::error` remain fire-and-forget because stdout
failure normally means the parent process is already gone.

### JavaScript API

Keep the existing functional API:

```ts
open(scene, payload?)
post(id, data)
close(id)
show(id)
hide(id)
onGlassEvent(id, handler)
onGlassClosed(id, handler)
onGlassError(id, handler)
```

Export TypeScript payload types and improve documentation. Do not replace the API with a
class-based API and do not add speculative features during this refactor.

## 5. Protocol design

Keep the existing newline-delimited JSON protocol and protocol version 1. The refactor hardens
validation rather than redesigning the wire format:

- every message's `v` field is validated, not only `init`;
- malformed or wrong-version messages produce deterministic protocol errors;
- parent-side parsing validates host output before dispatching events;
- stdout remains reserved for protocol messages;
- stderr remains the diagnostics channel.

The protocol remains intentionally small: lifecycle commands, user JSON messages, ready,
events, and errors.

## 6. Host binary resolution

Resolution order becomes:

1. explicit `Builder::host_binary` override;
2. exact Tauri sidecar name: `rust-glass-host-<target-triple>[.exe]`;
3. plain development binary `rust-glass-host[.exe]` next to the app/test executable;
4. PATH fallback.

The exact triple-suffixed sidecar wins over the plain binary when both exist. On Unix, PATH
candidates must actually be executable, not merely exist. Resolution errors must explain where
the resolver looked and how to configure or build the host binary.

## 7. Lifecycle and concurrency design

Keep the thread-per-child implementation model; it is appropriately simple for a small number
of native child processes. Do not replace it with a large async actor system.

Internally, each window follows explicit lifecycle phases:

```text
Starting → Ready → Closing/Exiting → Exited
```

The exact enum is internal. Required behavior:

- `open()` resolves only once, either successfully on `ready` or with the first startup failure.
- A child that exits before, during, or immediately after startup cannot remain registered as
  a live window.
- Late events from a removed or exited process never resurrect it in state.
- `close()` means the close message was written successfully; process completion is observed
  through `rust-glass://closed`.
- `RunEvent::Exit` kills all remaining child processes.

Child events are queued first and dispatched only after the window entry is registered. This
removes the current race where `Exited` can be processed before insertion into the window map.

The global window map is not held while writing to child stdin. Window entries use cloneable
per-window handles so lifecycle commands can look up the handle, release the registry lock,
and write under the individual window lock. Correctness-sensitive poisoned locks produce
errors rather than being silently ignored.

## 8. Workspace and package metadata

Move shared crate metadata into `[workspace.package]`, including version `0.1.1`, edition,
rust-version, license, and repository. All three publishable crates inherit these values.
This makes version synchronization structural rather than manual.

Set the npm package version to `0.1.1` as well. Add missing npm metadata required for a
high-quality provenance-compatible package, including repository and keywords. Keep the npm
build as plain `tsc`; adding a bundler is unnecessary for this small API.

## 9. CI and release automation

Add ordinary CI separate from tag release. It should cover, as practical:

- `cargo fmt --all -- --check`;
- `cargo clippy --workspace --all-targets -- -D warnings`;
- GPU-free Rust tests;
- host/plugin compile checks;
- guest-js TypeScript build;
- demo compile/build checks.

Extend the tag release workflow so one tag verifies and publishes one coherent release:

1. all Rust crate versions match the tag;
2. the npm package version matches the tag;
3. crates publish in dependency order using crates.io trusted publishing;
4. the npm package builds, packs, and publishes using npm trusted publishing/OIDC and
   provenance;
5. release documentation explains the one-time npm trusted-publisher setup.

## 10. Documentation and example

Update README for the strict split and the 0.1.1 migration path:

- replace `tauri_plugin_rust_glass::host::...` imports with `rust_glass_host::...`;
- add the explicit `rust-glass-host` dependency;
- document the corrected sidecar/plain-binary resolution priority;
- clarify that `ready` means the host completed its first UI update/startup frame path, not a
  post-present compositor guarantee that rust-glass cannot currently expose.

Make `examples/demo` a real consumer of the public packages:

- import scenes from `rust_glass_host` directly;
- depend directly on both publishable crates;
- document and wire the release sidecar flow;
- ignore generated sidecar binaries;
- keep the demo small and avoid new demo features.

Remove the obsolete generated `docs/superpowers` implementation artifacts from the final
source tree. Durable documentation should be concise and intentional rather than generated
process history.

## 11. Testing and verification strategy

Existing behavior tests must continue passing:

- IPC round trips;
- host protocol integration tests;
- fake-child spawn/echo/close/kill tests;
- resolver unit tests.

Add targeted regression tests for:

- wrong protocol versions on non-init messages;
- child exit before ready;
- exit immediately after ready without stale registry state;
- executable-bit/path resolution behavior where platform-supportable;
- typed error conversion at command boundaries.

Final verification gates:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cd guest-js && npm run build
```

Also perform demo Rust/frontend compile checks and package dry-runs where feasible.

## 12. Explicit non-goals

- No in-process rendering inside or behind the Tauri webview.
- No multi-window-per-host redesign.
- No JS-declarative widget schema.
- No mobile support.
- No upstream modification of rust-glass.
- No class-based JavaScript API rewrite.
- No speculative feature additions beyond small correctness/completeness fixes required by the
  refactor.
- No git commits under the current user instruction.
