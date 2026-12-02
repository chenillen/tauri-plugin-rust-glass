# Whole-Project Refactor Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Refactor the complete repository into a strict three-crate layered architecture at version 0.1.1, with hardened protocol validation, deterministic child lifecycle management, typed plugin errors, improved packaging, CI/release automation, documentation, and a consumer-like demo.

**Architecture:** `rust-glass-ipc` owns protocol encoding/decoding; `rust-glass-host` owns the rust-glass runtime; `tauri-plugin-rust-glass` owns lightweight Tauri/process integration. The plugin no longer depends on the host crate or the GPU/windowing stack.

**Tech Stack:** Rust 2024/rust-version 1.90, Tauri 2, serde/serde_json, thiserror, rust-glass 0.4, TypeScript/tsc, npm, GitHub Actions.

## Global Constraints

- Target version is exactly `0.1.1` for all three Rust crates and the npm package.
- Do not create git commits under the current user instruction.
- Preserve the architectural behavior: one host process per glass window, NDJSON over stdio, rust-glass unmodified.
- Protocol wire format remains version `1`; validation is hardened without redesigning the wire protocol.
- No mobile support, no in-process rendering, no multi-window host redesign, no class-based JS API rewrite.
- Public JavaScript operation names remain `open`, `post`, `close`, `show`, `hide`, `onGlassEvent`, `onGlassClosed`, `onGlassError`.
- Rust operation names remain `open`, `post`, `close`, `show`, `hide`, `list`.
- Final verification must include `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, and `cd guest-js && npm run build`.

---

### Task 1: Harden IPC protocol validation

**Files:**
- Modify: `crates/rust-glass-ipc/src/lib.rs`

**Interfaces:**
- Produces: `ProtocolError`, `HostInput::version()`, `HostOutput::version()`,
  `parse_input(line) -> Result<HostInput, ProtocolError>`,
  `parse_output(line) -> Result<HostOutput, ProtocolError>`.
- Consumes: existing `HostInput`, `HostOutput`, `to_line`.

- [ ] **Step 1: Add failing version-validation tests**

Add tests equivalent to:

```rust
#[test]
fn input_rejects_wrong_version() {
    let line = r#"{"v":2,"type":"close"}"#;
    match parse_input(line) {
        Err(ProtocolError::UnsupportedVersion { expected: 1, found: 2 }) => {}
        other => panic!("expected unsupported version, got {other:?}"),
    }
}

#[test]
fn output_rejects_wrong_version() {
    let line = r#"{"v":2,"type":"ready"}"#;
    match parse_output(line) {
        Err(ProtocolError::UnsupportedVersion { expected: 1, found: 2 }) => {}
        other => panic!("expected unsupported version, got {other:?}"),
    }
}
```

Run: `cargo test -p rust-glass-ipc`
Expected: fail because wrong-version messages currently parse successfully.

- [ ] **Step 2: Implement protocol errors and validation**

Implement:

```rust
#[derive(Debug)]
pub enum ProtocolError {
    InvalidJson(serde_json::Error),
    UnsupportedVersion { expected: u32, found: u32 },
}
```

Implement `Display` and `std::error::Error`. Add `version()` accessors for both enums and make both parse functions reject any version other than `PROTOCOL_VERSION`.

Run: `cargo test -p rust-glass-ipc`
Expected: all IPC tests pass.

---

### Task 2: Split the host crate into focused modules

**Files:**
- Create: `crates/rust-glass-host/src/host.rs`
- Create: `crates/rust-glass-host/src/scene.rs`
- Modify: `crates/rust-glass-host/src/lib.rs`
- Modify: `crates/rust-glass-host/src/adapter.rs`
- Modify: `crates/rust-glass-host/src/runner.rs`

**Interfaces:**
- Preserves public API: `Host`, `Scene`, `Init`, `SceneTx`, `rust_glass`, `serde_json`.
- Produces internal `SceneFactory` type alias to remove clippy type-complexity warnings.
- Consumes `ProtocolError` behavior from Task 1.

- [ ] **Step 1: Move scene types without behavior changes**

Move `Init`, `SceneTx`, and `Scene` into `scene.rs`; re-export them from `lib.rs`.

- [ ] **Step 2: Move host registry without behavior changes**

Move `Host` and registry implementation into `host.rs`; re-export from `lib.rs`. Add:

```rust
pub(crate) type SceneFactory = Box<dyn FnOnce(Init) -> Box<dyn Scene>>;
```

- [ ] **Step 3: Move tests beside the code they test**

Move `SceneTx` tests to `scene.rs`, registry tests to `host.rs`, and adapter tests to `adapter.rs`.

- [ ] **Step 4: Verify host crate**

Run:

```bash
cargo test -p rust-glass-host --lib
cargo fmt --all -- --check
```

Expected: tests pass; formatting may still fail for unrelated files at this stage.

---

### Task 3: Surface invalid host input deterministically

**Files:**
- Modify: `crates/rust-glass-host/src/adapter.rs`
- Modify: `crates/rust-glass-host/src/runner.rs`
- Modify: `crates/rust-glass-host/tests/protocol.rs`

**Interfaces:**
- Extends internal `adapter::Input` with `Invalid(String)`.
- Invalid input after startup emits a protocol `error` but does not crash the host.
- Invalid or wrong-version first input exits with code `2`.

- [ ] **Step 1: Add failing integration test**

Add a test that starts the `echo` scene, sends a hand-written wrong-version message line, expects a protocol error containing `unsupported` or `version`, then closes cleanly:

```rust
fn send_raw(host: &mut Host2, line: &str) {
    let stdin = host.stdin.as_mut().expect("stdin already closed");
    stdin.write_all(line.as_bytes()).unwrap();
    stdin.write_all(b"\n").unwrap();
    stdin.flush().unwrap();
}

#[test]
fn wrong_version_message_reports_protocol_error() {
    let mut host = spawn_host();
    host.send(&HostInput::init("echo", serde_json::Value::Null));
    let _ = host.next_output(Duration::from_secs(10));
    send_raw(&mut host, r#"{"v":2,"type":"message","data":{"x":1}}"#);
    let line = host.next_line(Duration::from_secs(5));
    assert!(line.contains("\"type\":\"error\""), "{line}");
    assert!(line.contains("version"), "{line}");
    host.send(&HostInput::close());
    assert!(host.child.wait().expect("wait").success());
}
```

Run: `cargo test -p rust-glass-host --test protocol wrong_version_message_reports_protocol_error -- --nocapture`
Expected: fail because the wrong-version message is currently accepted or silently ignored.

- [ ] **Step 2: Implement invalid-input propagation**

Extend `Input` with `Invalid(String)`. The stdin reader sends `Invalid` when `parse_input` fails. During startup, `Invalid` as the first input is fatal with exit code `2`. After startup, the adapter emits `HostOutput::error` and continues.

Run: `cargo test -p rust-glass-host`
Expected: all host tests pass.

---

### Task 4: Introduce typed plugin errors

**Files:**
- Create: `src/error.rs`
- Modify: `src/lib.rs`
- Modify: `src/commands.rs`
- Modify: `Cargo.toml`

**Interfaces:**
- Produces: `pub enum Error`, `pub type Result<T> = std::result::Result<T, Error>`.
- Commands return `Result<T, Error>` while serializing errors as plain strings to JavaScript.
- Adds dependency `thiserror = "2"` unless the lockfile already carries a compatible version.

- [ ] **Step 1: Add the error module**

Implement variants for host binary resolution, spawn, write, unknown window, startup timeout, host-reported error, host exit before readiness, startup death, and poisoned state. Implement `serde::Serialize` manually as `serializer.serialize_str(&self.to_string())`.

- [ ] **Step 2: Re-export errors**

Re-export `Error` and `Result` from `src/lib.rs`.

- [ ] **Step 3: Compile check**

Run: `cargo check -p tauri-plugin-rust-glass`
Expected: compile may fail until Tasks 5-7 migrate call sites; complete those migrations before treating this task as done.

---

### Task 5: Split child process management from plugin state

**Files:**
- Create: `src/child.rs`
- Create: `src/state.rs`
- Modify: `src/lib.rs`
- Modify: `tests/spawn.rs`
- Remove logic from: `src/process.rs`

**Interfaces:**
- `child.rs` produces `ChildEvent` and `HostChild` with the same test-visible behavior as before.
- `state.rs` produces crate-internal `GlassState<R>`.
- `__test_only` continues exposing `ChildEvent` and `HostChild`, and also exposes `GlassState` for integration tests.

- [ ] **Step 1: Move process code**

Move `ChildEvent` and `HostChild` into `child.rs`; convert string errors to typed plugin errors.

- [ ] **Step 2: Move state code**

Move `WindowEntry`, `WindowMap`, and `GlassState` into `state.rs` before redesigning lifecycle behavior.

- [ ] **Step 3: Delete process.rs**

Remove `src/process.rs` after imports are migrated. Do not leave a forwarding module unless needed during migration.

- [ ] **Step 4: Verify existing child integration tests**

Run: `cargo test -p tauri-plugin-rust-glass --test spawn`
Expected: existing spawn/echo/close/EOF/kill tests pass.

---

### Task 6: Rework lifecycle event sequencing and locking

**Files:**
- Modify: `src/state.rs`
- Modify: `src/bin/rust-glass-fake-child.rs`
- Modify: `tests/spawn.rs`

**Interfaces:**
- `GlassState::open` returns typed `Result<String>`.
- `GlassState::send`, `remove`, `list`, `kill_all` use typed errors where failure is meaningful.
- Child events flow through a per-window `std::sync::mpsc` queue and dispatcher thread.

- [ ] **Step 1: Add lifecycle regression tests**

Extend the fake child with scenes:

- `exit-before-ready` exits nonzero without writing ready.
- `ready-exit` writes ready and exits zero immediately.

Add integration tests using `tauri::test::mock_app()` and `tauri::async_runtime::block_on`:

```rust
#[test]
fn exit_before_ready_fails_open_and_leaves_no_window() {
    // open scene "exit-before-ready"; assert Err; assert state.list() is empty
}

#[test]
fn ready_then_immediate_exit_eventually_leaves_no_window() {
    // open scene "ready-exit" if ready wins; otherwise accept startup failure only if
    // the child exited before ready. In either case list must become empty.
}
```

- [ ] **Step 2: Implement queued dispatch**

In `GlassState::open`:

1. create `mpsc::channel::<ChildEvent>()`;
2. pass a nonblocking callback to `HostChild::spawn` that only sends into the channel;
3. insert the per-window handle into the registry;
4. start one dispatcher thread for that window;
5. process queued events in order and complete the startup oneshot only once.

- [ ] **Step 3: Implement per-window locking**

Use `Arc<Mutex<HostChild>>` inside each entry. Clone the Arc out of the global map, drop the global lock, then lock the child to write. `kill_all` drains handles first and kills them after releasing the registry lock.

- [ ] **Step 4: Verify**

Run: `cargo test -p tauri-plugin-rust-glass`
Expected: all plugin tests pass.

---

### Task 7: Correct host binary resolution

**Files:**
- Modify: `src/resolve.rs`

**Interfaces:**
- `binary_names()` returns triple-suffixed name before plain name.
- `resolve_host_binary` returns typed plugin errors.
- Unix executable permission is required for filesystem candidates.

- [ ] **Step 1: Add failing ordering test**

```rust
#[test]
fn triple_sidecar_has_priority_over_plain_name() {
    let names = binary_names();
    let plain_pos = names.iter().position(|n| !n.contains(env!("HOST_TARGET_TRIPLE"))).unwrap();
    let triple_pos = names.iter().position(|n| n.contains(env!("HOST_TARGET_TRIPLE"))).unwrap();
    assert!(triple_pos < plain_pos, "{names:?}");
}
```

Run: `cargo test -p tauri-plugin-rust-glass resolve::tests::triple_sidecar_has_priority_over_plain_name`
Expected: fail with current order.

- [ ] **Step 2: Implement ordering and executable checks**

Use `std::os::unix::fs::PermissionsExt` on Unix; non-Unix platforms treat existing files as executable candidates. Improve the final error message to include the searched locations.

Run: `cargo test -p tauri-plugin-rust-glass`
Expected: resolver and plugin tests pass.

---

### Task 8: Apply the strict dependency split and workspace metadata

**Files:**
- Modify: `Cargo.toml`
- Modify: `crates/rust-glass-ipc/Cargo.toml`
- Modify: `crates/rust-glass-host/Cargo.toml`
- Modify: `examples/demo/src-tauri/Cargo.toml`
- Modify: `examples/demo/src-tauri/src/bin/rust-glass-host.rs`
- Modify: `src/lib.rs`
- Modify: `Cargo.lock` through cargo commands

**Interfaces:**
- Plugin no longer exposes `tauri_plugin_rust_glass::host`.
- Demo imports `rust_glass_host` directly.
- All crate versions resolve to workspace `0.1.1`.

- [ ] **Step 1: Centralize metadata**

Add `version = "0.1.1"` and shared metadata to `[workspace.package]`; use workspace inheritance in all publishable crates.

- [ ] **Step 2: Remove plugin-to-host dependency**

Remove `rust-glass-host` from plugin dependencies and remove `pub use rust_glass_host as host;`.

- [ ] **Step 3: Update demo dependency and imports**

Add `rust-glass-host = { path = "../../../crates/rust-glass-host" }` to the demo and change imports to `rust_glass_host::...`.

- [ ] **Step 4: Verify compile**

Run: `cargo check --workspace`
Expected: workspace compiles.

---

### Task 9: Update guest-js API types and package metadata

**Files:**
- Modify: `guest-js/src/index.ts`
- Modify: `guest-js/package.json`
- Modify: `guest-js/package-lock.json` through npm commands

**Interfaces:**
- Exports `GlassEventPayload`, `GlassClosedPayload`, `GlassErrorPayload` types.
- Existing runtime functions remain unchanged.
- npm version is `0.1.1` and package metadata is release-ready.

- [ ] **Step 1: Export payload types**

Define and export:

```ts
export interface GlassEventPayload {
  id: string;
  name: string;
  data: unknown;
}

export interface GlassClosedPayload {
  id: string;
  clean: boolean;
}

export interface GlassErrorPayload {
  id: string;
  message: string;
}
```

Use those types in listener wrappers.

- [ ] **Step 2: Update package metadata**

Set version `0.1.1`; add repository, keywords, homepage, and provenance-compatible metadata. Run `npm install --package-lock-only` if needed.

- [ ] **Step 3: Verify**

Run: `cd guest-js && npm run build && npm pack --dry-run`
Expected: TypeScript build succeeds and package contents contain `dist` plus metadata only.

---

### Task 10: Make the demo release-sidecar flow real

**Files:**
- Create: `examples/demo/scripts/copy-host-sidecar.mjs`
- Modify: `examples/demo/package.json`
- Modify: `examples/demo/src-tauri/tauri.conf.json`
- Modify: `.gitignore`
- Modify: `examples/demo/package-lock.json` through npm commands if scripts/metadata require it

**Interfaces:**
- `npm run sidecar` builds the release host binary and copies it to the correct triple-suffixed sidecar path.
- `beforeBuildCommand` runs frontend build and sidecar preparation.
- `bundle.externalBin` contains `binaries/rust-glass-host`.

- [ ] **Step 1: Implement portable copy script**

The script must:

1. determine the host triple with `rustc --print host-tuple`;
2. run `cargo build --manifest-path src-tauri/Cargo.toml --release --bin rust-glass-host`;
3. resolve the workspace target directory, honoring `CARGO_TARGET_DIR`;
4. copy `rust-glass-host[.exe]` to `src-tauri/binaries/rust-glass-host-<triple>[.exe]`.

- [ ] **Step 2: Wire Tauri build config**

Add script `sidecar`, change `beforeBuildCommand` to run frontend build and sidecar preparation, and add `externalBin`.

- [ ] **Step 3: Ignore generated binaries**

Add `examples/demo/src-tauri/binaries/` to `.gitignore`.

- [ ] **Step 4: Verify**

Run: `cd examples/demo && npm run build`
Expected: frontend compile succeeds. If Rust compilation is expensive, `cargo check -p demo` is sufficient for normal refactor verification.

---

### Task 11: Update CI and release automation

**Files:**
- Create: `.github/workflows/ci.yml`
- Modify: `.github/workflows/release.yml`

**Interfaces:**
- CI validates formatting, clippy, tests, guest-js build, and compile checks.
- Tag release verifies Rust/npm versions, publishes crates in dependency order, and publishes npm with trusted publishing/provenance.

- [ ] **Step 1: Add CI workflow**

Use GitHub-hosted Ubuntu with system dependencies needed by Tauri. Include:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test -p rust-glass-ipc -p tauri-plugin-rust-glass
cargo check -p rust-glass-host
cd guest-js && npm ci && npm run build
```

- [ ] **Step 2: Update release version verification**

Because versions are workspace-inherited, verify `[workspace.package].version` once and verify each publishable crate uses workspace inheritance or the identical explicit version. Verify `guest-js/package.json` is the same version.

- [ ] **Step 3: Add npm publish steps**

Use Node 22.14+ and npm 11.5.1+; run `npm ci`, `npm run build`, and `npm publish --provenance --access public` from `guest-js`. Keep `id-token: write` at the job level.

- [ ] **Step 4: Static inspection**

Run: `python3 - <<'PY'
import yaml, pathlib
for p in pathlib.Path('.github/workflows').glob('*.yml'):
    yaml.safe_load(p.read_text())
print('workflow yaml parses')
PY`
Expected: parses successfully.

---

### Task 12: Rewrite documentation and migration notes

**Files:**
- Modify: `README.md`
- Optionally create concise durable docs under `docs/`

**Interfaces:**
- Consumers see two explicit Rust dependencies at `0.1.1`.
- Migration note explains replacing `tauri_plugin_rust_glass::host::...` with `rust_glass_host::...`.
- Resolution order and sidecar flow match implementation.

- [ ] **Step 1: Update dependency and scene examples**

Use `rust_glass_host` imports and explicit dependency lines.

- [ ] **Step 2: Update protocol/ready semantics**

State accurately that `ready` means the host completed its first UI update/startup frame path, not a post-present compositor guarantee.

- [ ] **Step 3: Update release instructions**

Document crates.io trusted publishing and npm trusted publisher setup, including Node/npm version requirements.

- [ ] **Step 4: Verify consistency**

Run: `rg -n "tauri_plugin_rust_glass::host|0\.1\.0|0\.2|one dependency|first frame" README.md examples crates src guest-js`
Expected: no stale migration-relevant references remain except intentional migration notes or historical docs.

---

### Task 13: Remove obsolete generated process artifacts

**Files:**
- Delete: `docs/superpowers/plans/2026-12-02-tauri-plugin-rust-glass.md`
- Delete: `docs/superpowers/specs/2026-12-02-tauri-plugin-rust-glass-design.md`

**Interfaces:**
- The new refactor spec/plan remain available during this uncommitted review cycle.
- Obsolete initial-generation artifacts are removed from the final source tree.

- [ ] **Step 1: Delete only the two obsolete files approved by the user**

Do not delete the new refactor spec or this plan.

- [ ] **Step 2: Verify**

Run: `ls docs/superpowers/plans docs/superpowers/specs`
Expected: only refactor-era files remain.

---

### Task 14: Format, lint, test, and final self-review

**Files:**
- Potentially modify any Rust/TS/config file needing formatting or lint fixes.

**Interfaces:**
- Final tree implements the approved spec without commits.

- [ ] **Step 1: Format**

Run: `cargo fmt --all`
Then verify: `cargo fmt --all -- --check`

- [ ] **Step 2: Clippy**

Run: `cargo clippy --workspace --all-targets -- -D warnings`
Expected: zero warnings/errors.

- [ ] **Step 3: Rust tests**

Run: `cargo test --workspace`
Expected: all tests pass.

- [ ] **Step 4: JS builds**

Run: `cd guest-js && npm run build`
Run: `cd examples/demo && npm run build`
Expected: both pass.

- [ ] **Step 5: Packaging checks**

Run feasible dry-runs:

```bash
cargo package -p rust-glass-ipc --allow-dirty --no-verify
cargo package -p rust-glass-host --allow-dirty --no-verify
cargo package -p tauri-plugin-rust-glass --allow-dirty --no-verify
cd guest-js && npm pack --dry-run
```

- [ ] **Step 6: Review diff without committing**

Run in parallel: `git status --short`, `git diff --stat`, `git diff --check`.
Expected: no whitespace errors; every changed line traces to the approved refactor design.
