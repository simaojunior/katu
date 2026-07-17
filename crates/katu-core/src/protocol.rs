//! IPC protocol between the katu client and server.
//!
//! Each connection starts with one JSON-encoded [`Request`] line followed by
//! one JSON-encoded [`Response`] line. When the response is
//! [`Response::Attached`], the connection switches to streaming mode:
//!
//! * server → client: rendered terminal output, closed when the session ends
//! * client → server: length-prefixed [`frame`]s carrying stdin, resizes,
//!   commands, and detach notifications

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
        /// Run the configured AI command in the first window instead of
        /// the shell (`katu ai`).
        #[serde(default)]
        agent: bool,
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
    /// Return the visible contents of one pane in a session's active window.
    Capture {
        name: String,
        pane: u32,
    },
    /// Return the visible contents of a pane addressed by (window, pane) —
    /// the same numbering as [`Response::Panes`], where window 0 is the
    /// session's floating popups. Lets the agent picker preview an agent's
    /// output regardless of which window (or popup) hosts it.
    CapturePane {
        name: String,
        window: u32,
        pane: u32,
    },
    /// Run a workspace command (split, new window, …) in a session.
    Command {
        name: String,
        command: SessionCommand,
    },
    /// List every pane across all sessions with its shell pid, so external
    /// processes (AI agents) can be mapped to the pane hosting them.
    Panes,
    /// Re-read `katu.toml` into the running server. A malformed file is
    /// rejected without touching the previous config or any session.
    Reload,
    /// Recreates every session saved at the last clean shutdown; sessions
    /// already running under the same name are left untouched.
    Resurrect {
        cols: u16,
        rows: u16,
    },
}

/// Workspace commands, sent either as a [`Request::Command`] from the CLI
/// or as a [`frame::COMMAND`] frame from an attached client's keybindings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum SessionCommand {
    /// Split the active pane with a vertical divider (panes side by side).
    SplitVertical,
    /// Split the active pane with a horizontal divider (panes stacked).
    SplitHorizontal,
    NewWindow,
    NextWindow,
    PrevWindow,
    /// Select a window by its 1-based tab number.
    SelectWindow {
        index: u32,
    },
    FocusNextPane,
    /// Toggle the active pane between its split size and the full window.
    ZoomToggle,
    /// Grow the active pane inside its parent split.
    ResizeGrow,
    /// Shrink the active pane inside its parent split.
    ResizeShrink,
    /// Enter scrollback view on the active pane; navigation keys are then
    /// handled by the server until exit (`q`/`Esc`).
    ScrollbackEnter,
    /// Scroll the focused pane up/down by feeding it mouse-wheel events —
    /// for full-screen apps (claude, less) that scroll their own viewport
    /// and keep no terminal scrollback for copy mode to browse.
    ScrollPaneUp,
    ScrollPaneDown,
    /// Move focus to the pane in a direction (alt+h/j/k/l by default).
    FocusDirection {
        direction: Direction,
    },
    /// Move the nearest split divider along an axis (alt+H/J/K/L).
    ResizeDivider {
        direction: Direction,
    },
    /// Kill the active pane's shell; the sibling takes over the space.
    ClosePane,
    /// Kill every pane in the active window.
    CloseWindow,
    /// Open a new window running the configured AI command (PRD §4.3).
    NewAgentWindow,
    /// Summon or hide the floating scratch-shell popup. The process keeps
    /// running while hidden; the popup closes when it exits.
    TogglePopup,
    /// Summon or hide the floating AI popup running `[ai] command`.
    ToggleAgentPopup,
    /// Summon the agent picker popup (`katu agents --pick` in a floating
    /// pane); it closes itself after a choice is made.
    ToggleAgentPicker,
    /// Summon or hide the floating HTTP request tool (`katu http` in a
    /// floating pane). The process keeps running while hidden, so the
    /// request being drafted survives the toggle.
    ToggleHttpPopup,
    /// Open a new window running the HTTP request tool.
    NewHttpWindow,
    /// Focus a specific window and pane (both 1-based), e.g. when jumping
    /// to an AI agent from the picker.
    FocusPane {
        window: u32,
        pane: u32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Left,
    Down,
    Up,
    Right,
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
    Panes {
        panes: Vec<PaneRef>,
    },
}

/// One pane's address and shell pid, for mapping external processes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaneRef {
    pub session: String,
    /// 1-based window tab number.
    pub window: u32,
    /// 1-based pane number in layout order.
    pub pane: u32,
    pub pid: Option<u32>,
}

/// Client → server stream frames used while attached.
pub mod frame {
    pub const STDIN: u8 = 0;
    pub const RESIZE: u8 = 1;
    pub const DETACH: u8 = 2;
    /// Payload is a JSON-encoded [`super::SessionCommand`].
    pub const COMMAND: u8 = 3;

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
    fn reload_and_panes_roundtrip() {
        for req in [
            Request::Reload,
            Request::Panes,
            Request::Resurrect { cols: 80, rows: 24 },
        ] {
            let json = serde_json::to_string(&req).unwrap();
            assert_eq!(serde_json::from_str::<Request>(&json).unwrap(), req);
        }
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
    fn command_roundtrip() {
        for cmd in [
            SessionCommand::SplitVertical,
            SessionCommand::NewWindow,
            SessionCommand::SelectWindow { index: 3 },
            SessionCommand::ToggleHttpPopup,
            SessionCommand::NewHttpWindow,
            SessionCommand::ScrollPaneUp,
            SessionCommand::ScrollPaneDown,
        ] {
            let json = serde_json::to_string(&cmd).unwrap();
            assert_eq!(serde_json::from_str::<SessionCommand>(&json).unwrap(), cmd);
        }
    }

    #[test]
    fn resize_frame_roundtrip() {
        let encoded = frame::encode_resize(203, 51);
        assert_eq!(encoded[0], frame::RESIZE);
        let len = u32::from_be_bytes(encoded[1..5].try_into().unwrap()) as usize;
        assert_eq!(frame::decode_resize(&encoded[5..5 + len]), Some((203, 51)));
    }
}
