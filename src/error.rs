//! Typed errors exposed by the plugin's Rust API and serialized as plain
//! strings when returned from Tauri commands.

/// Errors reported by the rust-glass plugin.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The host executable could not be resolved.
    #[error("rust-glass host binary not found: {0}")]
    HostBinaryNotFound(String),
    /// The host process could not be spawned.
    #[error("failed to spawn rust-glass host: {0}")]
    Spawn(String),
    /// A protocol message could not be written to the host.
    #[error("failed to write to rust-glass host: {0}")]
    Write(String),
    /// No live window exists under the requested id.
    #[error("no glass window '{id}'")]
    WindowNotFound {
        /// The unknown window id.
        id: String,
    },
    /// The host did not become ready before the startup deadline.
    #[error("timed out waiting for the glass window")]
    StartupTimeout,
    /// The host reported a protocol or runtime error.
    #[error("host error: {0}")]
    Host(String),
    /// The host process exited before its first ready message.
    #[error("host exited before it was ready")]
    HostExitedBeforeReady,
    /// The startup channel closed before the host reported readiness.
    #[error("host died during startup")]
    HostDiedDuringStartup,
    /// Internal shared state was poisoned by a panic.
    #[error("internal state lock poisoned")]
    StatePoisoned,
}

impl serde::Serialize for Error {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(&self.to_string())
    }
}

/// Result type used by the plugin's public Rust API.
pub type Result<T> = std::result::Result<T, Error>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_serialize_as_plain_strings() {
        let error = Error::WindowNotFound {
            id: "glass-7".into(),
        };
        assert_eq!(
            serde_json::to_string(&error).unwrap(),
            "\"no glass window 'glass-7'\""
        );
    }
}
