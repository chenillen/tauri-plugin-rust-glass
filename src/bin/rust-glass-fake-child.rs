//! A minimal protocol-speaking fake host, for plugin tests. No rust-glass, no GPU.
//! Reads init, prints ready, echoes every message as an "echo" event,
//! exits 0 on close or stdin EOF.

use std::io::{BufRead, Write as _};

fn main() {
    // `--hold-pipe` mode: spawned by a fake child to keep the parent's
    // stdout pipe open after the parent exits.
    if std::env::args().nth(1).as_deref() == Some("--hold-pipe") {
        std::thread::sleep(std::time::Duration::from_secs(10));
        return;
    }
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let Ok(msg) = rust_glass_ipc::parse_input(&line) else {
            continue;
        };
        match msg {
            rust_glass_ipc::HostInput::Init { scene, .. } => {
                if scene == "exit-before-ready" {
                    std::process::exit(1);
                }
                if scene == "error-exit" {
                    let l = rust_glass_ipc::to_line(&rust_glass_ipc::HostOutput::error(
                        "startup exploded",
                    ));
                    let _ = out.write_all(l.as_bytes());
                    let _ = out.flush();
                    std::process::exit(1);
                }
                if scene == "garbage-before-ready" {
                    // Valid JSON, valid shape, wrong protocol version.
                    let _ = out.write_all(b"{\"v\":2,\"type\":\"ready\"}\n");
                    let _ = out.flush();
                    std::process::exit(1);
                }
                let l = rust_glass_ipc::to_line(&rust_glass_ipc::HostOutput::ready());
                let _ = out.write_all(l.as_bytes());
                let _ = out.flush();
                if scene == "ready-then-garbage" {
                    let _ = out.write_all(b"this is not protocol json\n");
                    let _ = out.flush();
                }
                if scene == "orphan-exit" {
                    // A detached descendant inherits our stdout pipe and
                    // keeps it open after we exit.
                    let _ = std::process::Command::new(std::env::current_exe().unwrap())
                        .arg("--hold-pipe")
                        .spawn();
                    std::process::exit(0);
                }
                if scene == "ready-exit" {
                    std::process::exit(0);
                }
            }
            rust_glass_ipc::HostInput::Message { data, .. } => {
                let l = rust_glass_ipc::to_line(&rust_glass_ipc::HostOutput::event("echo", data));
                let _ = out.write_all(l.as_bytes());
                let _ = out.flush();
            }
            rust_glass_ipc::HostInput::Close { .. } => std::process::exit(0),
            rust_glass_ipc::HostInput::Show { .. } | rust_glass_ipc::HostInput::Hide { .. } => {}
        }
    }
    // stdin EOF: exit cleanly like a real host.
    std::process::exit(0);
}
