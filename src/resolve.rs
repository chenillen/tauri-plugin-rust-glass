//! Locates the rust-glass host binary: override, next to the app executable,
//! or on PATH.

use std::path::{Path, PathBuf};

use crate::error::{Error, Result};

const HOST_BIN: &str = "rust-glass-host";
const TRIPLE: &str = env!("HOST_TARGET_TRIPLE");

/// File names the host binary may have, in priority order. The triple-suffixed
/// name is the exact Tauri sidecar layout and therefore wins when both files
/// exist. The plain name is the dev layout produced by Cargo in the target dir.
pub(crate) fn binary_names() -> Vec<String> {
    let ext = if cfg!(windows) { ".exe" } else { "" };
    vec![
        format!("{HOST_BIN}-{TRIPLE}{ext}"),
        format!("{HOST_BIN}{ext}"),
    ]
}

/// Directories next to the executable to search. When the exe is a test binary
/// in `target/<profile>/deps`, the parent directory is included too — the same
/// trick tauri-plugin-shell uses, since build artifacts sit one level up.
pub(crate) fn exe_dir_candidates() -> Vec<PathBuf> {
    let Ok(exe) = std::env::current_exe() else {
        return vec![];
    };
    let Some(dir) = exe.parent() else {
        return vec![];
    };
    let mut dirs = vec![dir.to_path_buf()];
    if dir.ends_with("deps")
        && let Some(parent) = dir.parent()
    {
        dirs.push(parent.to_path_buf());
    }
    dirs
}

#[cfg(unix)]
fn is_executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(not(unix))]
fn is_executable_file(path: &Path) -> bool {
    path.is_file()
}

fn candidates_in_priority_order(dirs: &[PathBuf], names: &[String]) -> Vec<PathBuf> {
    names
        .iter()
        .flat_map(|name| dirs.iter().map(move |dir| dir.join(name)))
        .collect()
}

/// Resolves the host binary path, or explains why none was found.
pub(crate) fn resolve_host_binary(override_path: Option<&Path>) -> Result<PathBuf> {
    if let Some(p) = override_path {
        if is_executable_file(p) {
            return Ok(p.to_path_buf());
        }
        return Err(Error::HostBinaryNotFound(format!(
            "configured host binary '{}' does not exist or is not executable",
            p.display()
        )));
    }

    let names = binary_names();
    let exe_dirs = exe_dir_candidates();
    let mut searched = Vec::new();
    for candidate in candidates_in_priority_order(&exe_dirs, &names) {
        if is_executable_file(&candidate) {
            return Ok(candidate);
        }
        searched.push(candidate);
    }

    // PATH lookup, without the `which` crate. Name priority still wins over
    // directory order: a triple-specific sidecar on PATH beats a plain binary
    // in an earlier PATH directory.
    if let Some(paths) = std::env::var_os("PATH") {
        let path_dirs = std::env::split_paths(&paths).collect::<Vec<_>>();
        for candidate in candidates_in_priority_order(&path_dirs, &names) {
            if is_executable_file(&candidate) {
                return Ok(candidate);
            }
            searched.push(candidate);
        }
    }

    let locations = searched
        .iter()
        .map(|p| p.display().to_string())
        .collect::<Vec<_>>()
        .join(", ");
    Err(Error::HostBinaryNotFound(format!(
        "looked for {} next to the executable and on PATH ({}). \
         Build the rust-glass-host binary, bundle it as a Tauri sidecar, \
         or configure Builder::host_binary",
        names.join(" or "),
        locations
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn binary_names_cover_plain_and_triple() {
        let names = binary_names();
        let plain = if cfg!(windows) {
            "rust-glass-host.exe"
        } else {
            "rust-glass-host"
        };
        assert!(names.iter().any(|n| n == plain), "{names:?}");
        assert!(
            names.iter().any(|n| n.contains(env!("HOST_TARGET_TRIPLE"))),
            "{names:?}"
        );
        assert_eq!(names.len(), 2);
    }

    #[test]
    fn triple_sidecar_has_priority_over_plain_name() {
        let names = binary_names();
        let plain_pos = names
            .iter()
            .position(|n| !n.contains(env!("HOST_TARGET_TRIPLE")))
            .unwrap();
        let triple_pos = names
            .iter()
            .position(|n| n.contains(env!("HOST_TARGET_TRIPLE")))
            .unwrap();
        assert!(triple_pos < plain_pos, "{names:?}");
    }

    #[test]
    fn name_priority_wins_over_directory_order() {
        let dirs = vec![PathBuf::from("/a/deps"), PathBuf::from("/a")];
        let names = vec!["triple".to_string(), "plain".to_string()];
        let candidates = candidates_in_priority_order(&dirs, &names);
        assert_eq!(
            candidates,
            vec![
                PathBuf::from("/a/deps/triple"),
                PathBuf::from("/a/triple"),
                PathBuf::from("/a/deps/plain"),
                PathBuf::from("/a/plain"),
            ]
        );
    }

    #[test]
    fn override_path_wins() {
        // Use the current exe as a stand-in for "an executable file that exists".
        let exe = std::env::current_exe().unwrap();
        let resolved = resolve_host_binary(Some(&exe)).unwrap();
        assert_eq!(resolved, exe);
    }

    #[test]
    fn missing_override_is_an_error() {
        let missing = Path::new("/definitely/not/here/rust-glass-host");
        assert!(resolve_host_binary(Some(missing)).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn unix_override_requires_executable_bit() {
        use std::os::unix::fs::PermissionsExt;

        let path =
            std::env::temp_dir().join(format!("rust-glass-resolve-test-{}", std::process::id()));
        std::fs::write(&path, "#!/bin/sh\n").unwrap();
        let mut permissions = std::fs::metadata(&path).unwrap().permissions();
        permissions.set_mode(0o644);
        std::fs::set_permissions(&path, permissions).unwrap();
        assert!(resolve_host_binary(Some(&path)).is_err());

        let mut permissions = std::fs::metadata(&path).unwrap().permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&path, permissions).unwrap();
        assert!(resolve_host_binary(Some(&path)).is_ok());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn exe_dir_candidates_handle_deps() {
        // Just exercise it: current test exe lives in target/<profile>/deps.
        let dirs = exe_dir_candidates();
        assert!(!dirs.is_empty());
        assert!(dirs.iter().all(|d| d.is_absolute() || d.exists()));
    }
}
