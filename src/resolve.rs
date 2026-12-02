//! Locates the rust-glass host binary: override, next to the app executable,
//! or on PATH.

use std::path::{Path, PathBuf};

const HOST_BIN: &str = "rust-glass-host";
const TRIPLE: &str = env!("HOST_TARGET_TRIPLE");

/// File names the host binary may have, in priority order. The plain name is
/// the dev layout (a `[[bin]]` of the app crate lands next to the app exe) and
/// the bundled layout; the triple-suffixed name is the tauri sidecar layout.
pub(crate) fn binary_names() -> Vec<String> {
    let ext = if cfg!(windows) { ".exe" } else { "" };
    vec![format!("{HOST_BIN}{ext}"), format!("{HOST_BIN}-{TRIPLE}{ext}")]
}

/// Directories next to the executable to search. When the exe is a test binary
/// in `target/<profile>/deps`, the parent directory is included too — the same
/// trick tauri-plugin-shell uses, since build artifacts sit one level up.
pub(crate) fn exe_dir_candidates() -> Vec<PathBuf> {
    let Ok(exe) = std::env::current_exe() else { return vec![] };
    let Some(dir) = exe.parent() else { return vec![] };
    let mut dirs = vec![dir.to_path_buf()];
    if dir.ends_with("deps") {
        if let Some(parent) = dir.parent() {
            dirs.push(parent.to_path_buf());
        }
    }
    dirs
}

/// Resolves the host binary path, or explains why none was found.
pub(crate) fn resolve_host_binary(override_path: Option<&Path>) -> Result<PathBuf, String> {
    if let Some(p) = override_path {
        if p.is_file() {
            return Ok(p.to_path_buf());
        }
        return Err(format!("configured host binary '{}' does not exist", p.display()));
    }

    let names = binary_names();
    for dir in exe_dir_candidates() {
        for name in &names {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
    }

    // PATH lookup, without the `which` crate.
    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) {
            for name in &names {
                let candidate = dir.join(name);
                if candidate.is_file() {
                    return Ok(candidate);
                }
            }
        }
    }

    Err(format!(
        "rust-glass host binary not found. Looked for {} next to the executable and on PATH. \
         Build it as a bin target of your src-tauri crate or configure Builder::host_binary.",
        names.join(" or ")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn binary_names_cover_plain_and_triple() {
        let names = binary_names();
        let plain = if cfg!(windows) { "rust-glass-host.exe" } else { "rust-glass-host" };
        assert!(names.iter().any(|n| n == plain), "{names:?}");
        assert!(names.iter().any(|n| n.contains(env!("HOST_TARGET_TRIPLE"))), "{names:?}");
        assert_eq!(names.len(), 2);
    }

    #[test]
    fn override_path_wins() {
        // Use the current exe as a stand-in for "a file that exists".
        let exe = std::env::current_exe().unwrap();
        let resolved = resolve_host_binary(Some(&exe)).unwrap();
        assert_eq!(resolved, exe);
    }

    #[test]
    fn missing_override_is_an_error() {
        let missing = Path::new("/definitely/not/here/rust-glass-host");
        assert!(resolve_host_binary(Some(missing)).is_err());
    }

    #[test]
    fn exe_dir_candidates_handle_deps() {
        // Just exercise it: current test exe lives in target/<profile>/deps.
        let dirs = exe_dir_candidates();
        assert!(!dirs.is_empty());
        assert!(dirs.iter().all(|d| d.is_absolute() || d.exists()));
    }
}
