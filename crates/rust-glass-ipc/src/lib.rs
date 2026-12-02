//! Wire protocol shared by the Tauri plugin (parent side) and rust-glass-host
//! (child side). Newline-delimited JSON on stdin/stdout; every message carries
//! the protocol version in `v`.

use serde::{Deserialize, Serialize};

/// The only protocol version this crate speaks.
pub const PROTOCOL_VERSION: u32 = 1;

/// Why a protocol line could not be accepted.
#[derive(Debug)]
pub enum ProtocolError {
    /// The line is not valid JSON for the expected message type.
    InvalidJson(serde_json::Error),
    /// The message is valid JSON but belongs to another protocol version.
    UnsupportedVersion { expected: u32, found: u32 },
}

impl std::fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidJson(e) => write!(f, "invalid protocol JSON: {e}"),
            Self::UnsupportedVersion { expected, found } => {
                write!(
                    f,
                    "unsupported protocol version {found}; expected {expected}"
                )
            }
        }
    }
}

impl std::error::Error for ProtocolError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::InvalidJson(e) => Some(e),
            Self::UnsupportedVersion { .. } => None,
        }
    }
}

/// Messages the Tauri app sends to a host process, on its stdin.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum HostInput {
    /// Must be the first line on stdin. `payload` is passed to the scene factory.
    Init {
        v: u32,
        scene: String,
        payload: serde_json::Value,
    },
    /// Delivered to `Scene::message` before the next frame.
    Message { v: u32, data: serde_json::Value },
    /// Exit the event loop gracefully; destructors run, process exits 0.
    Close { v: u32 },
    /// Show the window and bring it to the front.
    Show { v: u32 },
    /// Hide the window; the process keeps running.
    Hide { v: u32 },
}

impl HostInput {
    /// First message, selecting the scene and passing its initial payload.
    pub fn init(scene: impl Into<String>, payload: serde_json::Value) -> Self {
        Self::Init {
            v: PROTOCOL_VERSION,
            scene: scene.into(),
            payload,
        }
    }
    /// A user payload for `Scene::message`.
    pub fn message(data: serde_json::Value) -> Self {
        Self::Message {
            v: PROTOCOL_VERSION,
            data,
        }
    }
    /// Ask the host to exit gracefully.
    pub fn close() -> Self {
        Self::Close {
            v: PROTOCOL_VERSION,
        }
    }
    /// Ask the host to show the window.
    pub fn show() -> Self {
        Self::Show {
            v: PROTOCOL_VERSION,
        }
    }
    /// Ask the host to hide the window.
    pub fn hide() -> Self {
        Self::Hide {
            v: PROTOCOL_VERSION,
        }
    }

    /// The protocol version carried by this message.
    pub fn version(&self) -> u32 {
        match self {
            Self::Init { v, .. }
            | Self::Message { v, .. }
            | Self::Close { v }
            | Self::Show { v }
            | Self::Hide { v } => *v,
        }
    }
}

/// Messages a host process sends to the Tauri app, on its stdout.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum HostOutput {
    /// The host completed its first UI update/startup frame path.
    Ready { v: u32 },
    /// A user event emitted by the scene.
    Event {
        v: u32,
        name: String,
        data: serde_json::Value,
    },
    /// A fatal or protocol error, or a panic in scene code.
    Error { v: u32, message: String },
}

impl HostOutput {
    /// The host completed its startup UI update path.
    pub fn ready() -> Self {
        Self::Ready {
            v: PROTOCOL_VERSION,
        }
    }
    /// A named user event with JSON data.
    pub fn event(name: impl Into<String>, data: serde_json::Value) -> Self {
        Self::Event {
            v: PROTOCOL_VERSION,
            name: name.into(),
            data,
        }
    }
    /// An error description.
    pub fn error(message: impl Into<String>) -> Self {
        Self::Error {
            v: PROTOCOL_VERSION,
            message: message.into(),
        }
    }

    /// The protocol version carried by this message.
    pub fn version(&self) -> u32 {
        match self {
            Self::Ready { v } | Self::Event { v, .. } | Self::Error { v, .. } => *v,
        }
    }
}

/// Serializes `msg` as one JSON line (json + `\n`). serde_json escapes control
/// characters inside strings, so the output never contains a raw newline in the middle.
pub fn to_line<T: Serialize>(msg: &T) -> String {
    let mut s = serde_json::to_string(msg).expect("protocol types always serialize");
    s.push('\n');
    s
}

fn check_version(found: u32) -> Result<(), ProtocolError> {
    if found == PROTOCOL_VERSION {
        Ok(())
    } else {
        Err(ProtocolError::UnsupportedVersion {
            expected: PROTOCOL_VERSION,
            found,
        })
    }
}

/// Parses and validates one line as a message for the host.
pub fn parse_input(line: &str) -> Result<HostInput, ProtocolError> {
    let msg: HostInput =
        serde_json::from_str(line.trim_end()).map_err(ProtocolError::InvalidJson)?;
    check_version(msg.version())?;
    Ok(msg)
}

/// Parses and validates one line as a message from the host.
pub fn parse_output(line: &str) -> Result<HostOutput, ProtocolError> {
    let msg: HostOutput =
        serde_json::from_str(line.trim_end()).map_err(ProtocolError::InvalidJson)?;
    check_version(msg.version())?;
    Ok(msg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_round_trip() {
        let msg = HostInput::init("settings", serde_json::json!({"volume": 0.5}));
        let line = to_line(&msg);
        assert!(line.ends_with('\n'));
        assert!(
            !line[..line.len() - 1].contains('\n'),
            "one line per message"
        );
        assert!(line.contains("\"v\":1"));
        assert!(line.contains("\"type\":\"init\""));
        assert_eq!(parse_input(&line).unwrap(), msg);

        for m in [
            HostInput::message(serde_json::json!({"a": [1, 2, null, "x\ny"]})),
            HostInput::close(),
            HostInput::show(),
            HostInput::hide(),
        ] {
            assert_eq!(parse_input(&to_line(&m)).unwrap(), m);
        }
    }

    #[test]
    fn output_round_trip() {
        for m in [
            HostOutput::ready(),
            HostOutput::event("save", serde_json::json!({"volume": 1.0})),
            HostOutput::error("boom"),
        ] {
            let line = to_line(&m);
            assert!(line.contains("\"v\":1"));
            assert_eq!(parse_output(&line).unwrap(), m);
        }
    }

    #[test]
    fn parses_exact_spec_shapes() {
        // The exact wire format from the spec, written by hand:
        let init = r#"{"v":1,"type":"init","scene":"settings","payload":{"volume":0.5}}"#;
        match parse_input(init).unwrap() {
            HostInput::Init { v, scene, payload } => {
                assert_eq!(v, 1);
                assert_eq!(scene, "settings");
                assert_eq!(payload["volume"], 0.5);
            }
            other => panic!("wrong parse: {other:?}"),
        }
        let event = r#"{"v":1,"type":"event","name":"save","data":{"volume":1.0}}"#;
        match parse_output(event).unwrap() {
            HostOutput::Event { name, .. } => assert_eq!(name, "save"),
            other => panic!("wrong parse: {other:?}"),
        }
    }

    #[test]
    fn input_rejects_wrong_version() {
        let line = r#"{"v":2,"type":"close"}"#;
        assert!(parse_input(line).is_err());
    }

    #[test]
    fn output_rejects_wrong_version() {
        let line = r#"{"v":2,"type":"ready"}"#;
        assert!(parse_output(line).is_err());
    }
}
