//! IPC protocol between the katu client and server.
//!
//! Each connection starts with one JSON-encoded [`Request`] line followed by
//! one JSON-encoded [`Response`] line. When the response is
//! [`Response::Attached`], the connection switches to streaming mode:
//!
//! * server → client: raw PTY output bytes, closed when the session ends
//! * client → server: length-prefixed [`frame`]s carrying stdin, resizes,
//!   and detach notifications

use serde::{Deserialize, Serialize};

use crate::session::SessionInfo;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Request {
    /// Create a new session. Attaches unless `detached` is set.
    Start {
        name: String,
        cwd: String,
        cols: u16,
        rows: u16,
        detached: bool,
    },
    /// Attach to an existing session; `None` picks the most recently used
    /// session or creates the default one (PRD §4.2).
    Attach {
        name: Option<String>,
        cwd: String,
        cols: u16,
        rows: u16,
    },
    List,
    /// Kill one session.
    Stop {
        name: Option<String>,
    },
    /// Kill every session and shut the server down.
    StopAll,
    /// Return the scrollback of a session's pane.
    Capture {
        name: String,
        pane: u32,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Response {
    Ok {
        message: String,
    },
    Error {
        message: String,
    },
    Sessions {
        sessions: Vec<SessionInfo>,
    },
    Capture {
        content: String,
    },
    /// The connection now streams the named session.
    Attached {
        name: String,
        created: bool,
    },
}

/// Client → server stream frames used while attached.
pub mod frame {
    pub const STDIN: u8 = 0;
    pub const RESIZE: u8 = 1;
    pub const DETACH: u8 = 2;

    /// Upper bound for a single frame payload; anything larger is a
    /// protocol violation and the connection is dropped.
    pub const MAX_PAYLOAD: u32 = 1024 * 1024;

    /// Encodes a frame as `[kind][len: u32 BE][payload]`.
    pub fn encode(kind: u8, payload: &[u8]) -> Vec<u8> {
        let mut buf = Vec::with_capacity(5 + payload.len());
        buf.push(kind);
        buf.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        buf.extend_from_slice(payload);
        buf
    }

    pub fn encode_resize(cols: u16, rows: u16) -> Vec<u8> {
        let mut payload = [0u8; 4];
        payload[..2].copy_from_slice(&cols.to_be_bytes());
        payload[2..].copy_from_slice(&rows.to_be_bytes());
        encode(RESIZE, &payload)
    }

    pub fn decode_resize(payload: &[u8]) -> Option<(u16, u16)> {
        let cols = u16::from_be_bytes(payload.get(..2)?.try_into().ok()?);
        let rows = u16::from_be_bytes(payload.get(2..4)?.try_into().ok()?);
        Some((cols, rows))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_roundtrip() {
        let req = Request::Attach {
            name: Some("backend-api".into()),
            cwd: "/tmp".into(),
            cols: 120,
            rows: 40,
        };
        let json = serde_json::to_string(&req).unwrap();
        assert_eq!(serde_json::from_str::<Request>(&json).unwrap(), req);
    }

    #[test]
    fn response_roundtrip() {
        let resp = Response::Attached {
            name: "main".into(),
            created: true,
        };
        let json = serde_json::to_string(&resp).unwrap();
        assert_eq!(serde_json::from_str::<Response>(&json).unwrap(), resp);
    }

    #[test]
    fn resize_frame_roundtrip() {
        let encoded = frame::encode_resize(203, 51);
        assert_eq!(encoded[0], frame::RESIZE);
        let len = u32::from_be_bytes(encoded[1..5].try_into().unwrap()) as usize;
        assert_eq!(frame::decode_resize(&encoded[5..5 + len]), Some((203, 51)));
    }
}
