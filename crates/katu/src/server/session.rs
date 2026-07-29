//! A session as an actor task: it owns the windows, panes, PTYs, and vt100
//! grids, and serializes every mutation through one message channel. Pane
//! reader threads, connection tasks, and CLI commands all talk to it via
//! [`SessionHandle`]; the actor renders after each message batch and
//! broadcasts the bytes to attached clients.

use std::collections::{HashMap, HashSet};
use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;

use anyhow::{Context, Result};
use katu_core::config::StatusBar;
use katu_core::protocol::{Direction, SessionCommand};
use katu_core::session::SessionInfo;
use katu_core::{timefmt, ENV_AI_CONTEXT, ENV_SESSION};
use portable_pty::{native_pty_system, ChildKiller, CommandBuilder, MasterPty, PtySize};
use tokio::sync::{broadcast, mpsc, oneshot};
use tracing::{debug, info, warn};

use super::copy;
use super::layout::{self, Node, PaneId, Rect, Removed, SplitDir};
use super::mouse;
use super::persist::{self, NodeSnapshot, SessionSnapshot, WindowSnapshot};
use super::render;
use super::status::{self, StatusTheme};

/// Buffered rendered chunks per attached client before it starts skipping.
const OUTPUT_CHANNEL_CAPACITY: usize = 256;

/// Messages handled per render pass; keeps bursts from starving clients.
const MSG_BATCH: usize = 64;

/// Smallest session size the server will honor; tiny grids make terminal
/// emulation degenerate (every character wraps).
const MIN_SIZE: (u16, u16) = (10, 3);

/// Scrollback lines retained per pane for the `alt+y` copy-mode view.
const SCROLLBACK_LINES: usize = 1000;

/// Wheel notches sent to a pane per `scroll_up`/`scroll_down` press.
const WHEEL_NOTCHES: u8 = 3;

/// Terminal-identity and graphics-protocol environment variables cleared
/// from every pane. `portable_pty::CommandBuilder` inherits the *server*
/// process's environment by default, not the currently attached client's —
/// since the server is a long-lived daemon, a pane can carry whatever
/// terminal it happened to be started from (e.g. `GHOSTTY_RESOURCES_DIR`)
/// indefinitely, regardless of which terminal is attached right now.
/// Katu renders every pane through its own plain-text vt100 grid, with no
/// way to relay Kitty/iTerm/Sixel image protocols, so a program that sees
/// one of these can be fooled into confidently sending image data that
/// silently vanishes into the grid — rendering as a blank/black box
/// instead of falling back to its own plain-text preview.
const GRAPHICS_ENV_VARS: &[&str] = &[
    "TERM_PROGRAM",
    "TERM_PROGRAM_VERSION",
    "TERMINAL",
    "KITTY_WINDOW_ID",
    "KITTY_PID",
    "KITTY_LISTEN_ON",
    "WEZTERM_EXECUTABLE",
    "WEZTERM_EXECUTABLE_DIR",
    "WEZTERM_PANE",
    "WEZTERM_UNIX_SOCKET",
    "WEZTERM_CONFIG_FILE",
    "ITERM_SESSION_ID",
    "ITERM_PROFILE",
    "GHOSTTY_RESOURCES_DIR",
    "GHOSTTY_BIN_DIR",
    "GHOSTTY_SHELL_FEATURES",
];

fn clamp_size(cols: u16, rows: u16) -> (u16, u16) {
    (cols.max(MIN_SIZE.0), rows.max(MIN_SIZE.1))
}

/// Metadata readable without going through the actor.
pub struct SharedMeta {
    pub id: u64,
    pub name: String,
    pub created_unix: u64,
    pub ai_context_path: PathBuf,
    last_activity_unix: AtomicU64,
    attached_clients: AtomicU32,
    windows: AtomicU32,
}

pub enum SessionMsg {
    PaneOutput(PaneId, Vec<u8>),
    PaneExited(PaneId),
    Input(Vec<u8>),
    Resize {
        cols: u16,
        rows: u16,
    },
    Command(SessionCommand),
    Attach {
        cols: u16,
        rows: u16,
        reply: oneshot::Sender<(broadcast::Receiver<Vec<u8>>, Vec<u8>)>,
    },
    Capture {
        pane: u32,
        reply: oneshot::Sender<Result<String, String>>,
    },
    /// Capture a pane addressed by (window, pane); window 0 is the popups.
    CaptureAt {
        window: u32,
        pane: u32,
        reply: oneshot::Sender<Result<String, String>>,
    },
    /// Every pane as (window, pane, shell pid), both indices 1-based.
    Panes {
        reply: oneshot::Sender<Vec<(u32, u32, Option<u32>)>>,
    },
    /// A snapshot of this session's windows/splits/pane cwds, for
    /// `katu resurrect`.
    Snapshot {
        reply: oneshot::Sender<SessionSnapshot>,
    },
    /// Applies a `katu reload`d config to this already-running session.
    ConfigChanged {
        status_bar: StatusBar,
        theme: StatusTheme,
        ai_command: String,
        notify: bool,
    },
    Kill,
}

#[derive(Clone)]
pub struct SessionHandle {
    pub shared: Arc<SharedMeta>,
    msg_tx: mpsc::UnboundedSender<SessionMsg>,
}

impl SessionHandle {
    /// Subscribes to session output; the byte payload is a full repaint of
    /// the current screen. `None` when the session has already ended.
    pub async fn attach(
        &self,
        cols: u16,
        rows: u16,
    ) -> Option<(broadcast::Receiver<Vec<u8>>, Vec<u8>)> {
        let (reply, rx) = oneshot::channel();
        self.msg_tx
            .send(SessionMsg::Attach { cols, rows, reply })
            .ok()?;
        rx.await.ok()
    }

    pub fn input(&self, bytes: Vec<u8>) {
        self.touch();
        let _ = self.msg_tx.send(SessionMsg::Input(bytes));
    }

    pub fn resize(&self, cols: u16, rows: u16) {
        let _ = self.msg_tx.send(SessionMsg::Resize { cols, rows });
    }

    pub fn command(&self, command: SessionCommand) {
        self.touch();
        let _ = self.msg_tx.send(SessionMsg::Command(command));
    }

    pub fn kill(&self) {
        let _ = self.msg_tx.send(SessionMsg::Kill);
    }

    /// Applies a reloaded config: new status bar visibility, status theme,
    /// AI command, and notification toggle, effective on the next render.
    pub fn reload(
        &self,
        status_bar: StatusBar,
        theme: StatusTheme,
        ai_command: String,
        notify: bool,
    ) {
        let _ = self.msg_tx.send(SessionMsg::ConfigChanged {
            status_bar,
            theme,
            ai_command,
            notify,
        });
    }

    /// False once the actor task has ended (or crashed); the server drops
    /// dead handles lazily.
    pub fn is_alive(&self) -> bool {
        !self.msg_tx.is_closed()
    }

    pub async fn capture(&self, pane: u32) -> Result<String, String> {
        let (reply, rx) = oneshot::channel();
        self.msg_tx
            .send(SessionMsg::Capture { pane, reply })
            .map_err(|_| "session has already ended".to_string())?;
        rx.await
            .map_err(|_| "session has already ended".to_string())?
    }

    /// Captures a pane by (window, pane) address (window 0 = popups), for
    /// the agent picker's preview.
    pub async fn capture_at(&self, window: u32, pane: u32) -> Result<String, String> {
        let (reply, rx) = oneshot::channel();
        self.msg_tx
            .send(SessionMsg::CaptureAt {
                window,
                pane,
                reply,
            })
            .map_err(|_| "session has already ended".to_string())?;
        rx.await
            .map_err(|_| "session has already ended".to_string())?
    }

    /// Every pane as (window, pane, shell pid), both indices 1-based.
    pub async fn panes(&self) -> Vec<(u32, u32, Option<u32>)> {
        let (reply, rx) = oneshot::channel();
        if self.msg_tx.send(SessionMsg::Panes { reply }).is_err() {
            return Vec::new();
        }
        rx.await.unwrap_or_default()
    }

    /// A snapshot of this session's windows/splits/pane cwds, for
    /// `katu resurrect`. `None` once the session has already ended.
    pub async fn snapshot(&self) -> Option<SessionSnapshot> {
        let (reply, rx) = oneshot::channel();
        self.msg_tx.send(SessionMsg::Snapshot { reply }).ok()?;
        rx.await.ok()
    }

    pub fn client_attached(&self) {
        self.shared.attached_clients.fetch_add(1, Ordering::SeqCst);
        self.touch();
    }

    pub fn client_detached(&self) {
        self.shared.attached_clients.fetch_sub(1, Ordering::SeqCst);
        self.touch();
    }

    pub fn last_activity_unix(&self) -> u64 {
        self.shared.last_activity_unix.load(Ordering::SeqCst)
    }

    pub fn info(&self) -> SessionInfo {
        SessionInfo {
            name: self.shared.name.clone(),
            windows: self.shared.windows.load(Ordering::SeqCst),
            attached_clients: self.shared.attached_clients.load(Ordering::SeqCst),
            created_unix: self.shared.created_unix,
            last_activity_unix: self.last_activity_unix(),
            ai_context_active: std::fs::metadata(&self.shared.ai_context_path)
                .map(|meta| meta.len() > 0)
                .unwrap_or(false),
        }
    }

    fn touch(&self) {
        self.shared
            .last_activity_unix
            .store(timefmt::now_unix(), Ordering::SeqCst);
    }
}

/// Spawns the session's first pane and starts the actor task.
#[allow(clippy::too_many_arguments)]
pub fn spawn(
    id: u64,
    name: &str,
    cwd: &str,
    cols: u16,
    rows: u16,
    ai_context_dir: &Path,
    status_bar: StatusBar,
    theme: StatusTheme,
    ai_command: String,
    agent_first: bool,
    notify: bool,
    exit_tx: mpsc::UnboundedSender<(String, u64)>,
) -> Result<SessionHandle> {
    let ai_context_path = ai_context_dir.join(format!("{name}.json"));
    ensure_private_file(&ai_context_path)?;

    let now = timefmt::now_unix();
    let shared = Arc::new(SharedMeta {
        id,
        name: name.to_string(),
        created_unix: now,
        ai_context_path,
        last_activity_unix: AtomicU64::new(now),
        attached_clients: AtomicU32::new(0),
        windows: AtomicU32::new(1),
    });

    let (msg_tx, msg_rx) = mpsc::unbounded_channel();
    let (output_tx, _) = broadcast::channel(OUTPUT_CHANNEL_CAPACITY);
    let mut actor = SessionActor {
        shared: Arc::clone(&shared),
        status_bar,
        theme,
        shell: std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".to_string()),
        ai_command,
        default_cwd: cwd.to_string(),
        size: clamp_size(cols, rows),
        windows: Vec::new(),
        active_window: 0,
        panes: HashMap::new(),
        next_pane_id: 1,
        scroll: None,
        popups: Vec::new(),
        popup_restore: None,
        popup_zoomed: false,
        output_tx,
        msg_tx: msg_tx.clone(),
        exit_tx,
        notify,
        agent_notify_state: HashMap::new(),
    };
    let area = actor.pane_area();
    let program = agent_first.then(|| actor.ai_command.clone());
    let first = actor.spawn_pane(area, cwd, program.as_deref(), agent_first)?;
    actor.windows.push(Window {
        root: Node::Leaf(first),
        active: first,
        zoomed: false,
    });
    tokio::spawn(actor.run(msg_rx));

    Ok(SessionHandle { shared, msg_tx })
}

/// Recreates a session from a saved [`SessionSnapshot`] (`katu resurrect`):
/// spawns one real pane per leaf via the same [`SessionActor::spawn_pane`]
/// used by live splits, then rebuilds the window/split tree around them.
#[allow(clippy::too_many_arguments)]
pub fn restore(
    id: u64,
    snapshot: SessionSnapshot,
    cols: u16,
    rows: u16,
    ai_context_dir: &Path,
    status_bar: StatusBar,
    theme: StatusTheme,
    ai_command: String,
    notify: bool,
    resume_flag: &str,
    exit_tx: mpsc::UnboundedSender<(String, u64)>,
) -> Result<SessionHandle> {
    let name = snapshot.name;
    let ai_context_path = ai_context_dir.join(format!("{name}.json"));
    ensure_private_file(&ai_context_path)?;

    let now = timefmt::now_unix();
    let shared = Arc::new(SharedMeta {
        id,
        name: name.clone(),
        created_unix: now,
        ai_context_path,
        last_activity_unix: AtomicU64::new(now),
        attached_clients: AtomicU32::new(0),
        windows: AtomicU32::new(0),
    });

    let (msg_tx, msg_rx) = mpsc::unbounded_channel();
    let (output_tx, _) = broadcast::channel(OUTPUT_CHANNEL_CAPACITY);
    // Only relevant if a *future* split's /proc lookup fails; restored
    // leaves already carry their own explicit cwd.
    let default_cwd = std::env::var("HOME").unwrap_or_else(|_| "/".to_string());
    let mut actor = SessionActor {
        shared: Arc::clone(&shared),
        status_bar,
        theme,
        shell: std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".to_string()),
        ai_command,
        default_cwd,
        size: clamp_size(cols, rows),
        windows: Vec::new(),
        active_window: 0,
        panes: HashMap::new(),
        next_pane_id: 1,
        scroll: None,
        popups: Vec::new(),
        popup_restore: None,
        popup_zoomed: false,
        output_tx,
        msg_tx: msg_tx.clone(),
        exit_tx,
        notify,
        agent_notify_state: HashMap::new(),
    };

    for window_snapshot in &snapshot.windows {
        let area = actor.pane_area();
        let root = actor.spawn_node(&window_snapshot.root, area, resume_flag)?;
        let active = layout::leaves(&root)[0];
        actor.windows.push(Window {
            root,
            active,
            zoomed: false,
        });
    }
    if actor.windows.is_empty() {
        let area = actor.pane_area();
        let cwd = actor.default_cwd.clone();
        let first = actor.spawn_pane(area, &cwd, None, false)?;
        actor.windows.push(Window {
            root: Node::Leaf(first),
            active: first,
            zoomed: false,
        });
    }
    actor.sync_window_count();
    actor.relayout();
    tokio::spawn(actor.run(msg_rx));

    Ok(SessionHandle { shared, msg_tx })
}

struct Window {
    root: Node,
    active: PaneId,
    /// When set, the active pane temporarily takes the whole window.
    zoomed: bool,
}

/// Copy-mode state for one pane: a cursor within the currently visible
/// screen, and a selection anchor once one is marked (`None` = browsing).
struct CopyMode {
    pane: PaneId,
    cursor: (u16, u16),
    anchor: Option<(u16, u16)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CopyKey {
    Up,
    Down,
    Left,
    Right,
    PageUp,
    PageDown,
    /// `g`: jump to the oldest line.
    Oldest,
    /// `G`: jump to the newest line.
    Newest,
    /// `v`: mark/clear the selection anchor.
    Mark,
    /// `y`: yank the selection and exit.
    Yank,
    /// `q`/Esc: exit outright.
    Quit,
    Other,
}

/// Recognizes one copy-mode key at the start of `bytes` (an arrow/page
/// escape sequence, or a single vim-style letter), returning it and how
/// many bytes it consumed. Always consumes at least 1 byte so callers
/// make progress even on unrecognized input.
fn parse_copy_key(bytes: &[u8]) -> (CopyKey, usize) {
    if bytes.starts_with(b"\x1b[A") {
        return (CopyKey::Up, 3);
    }
    if bytes.starts_with(b"\x1b[B") {
        return (CopyKey::Down, 3);
    }
    if bytes.starts_with(b"\x1b[C") {
        return (CopyKey::Right, 3);
    }
    if bytes.starts_with(b"\x1b[D") {
        return (CopyKey::Left, 3);
    }
    if bytes.starts_with(b"\x1b[5~") {
        return (CopyKey::PageUp, 4);
    }
    if bytes.starts_with(b"\x1b[6~") {
        return (CopyKey::PageDown, 4);
    }
    match bytes.first().copied() {
        Some(b'k') => (CopyKey::Up, 1),
        Some(b'j') => (CopyKey::Down, 1),
        Some(b'h') => (CopyKey::Left, 1),
        Some(b'l') => (CopyKey::Right, 1),
        Some(b'g') => (CopyKey::Oldest, 1),
        Some(b'G') => (CopyKey::Newest, 1),
        Some(b'v') => (CopyKey::Mark, 1),
        Some(b'y') => (CopyKey::Yank, 1),
        Some(b'q') | Some(0x1b) => (CopyKey::Quit, 1),
        Some(_) => (CopyKey::Other, 1),
        None => (CopyKey::Other, 0),
    }
}

/// A floating pane drawn over the active window. Shell/http/picker are
/// singletons; agents are one per working directory, so several can coexist
/// (one visible at a time) and `alt+a` reaches the agent for the directory
/// you're in.
struct Popup {
    kind: PopupKind,
    /// The directory the process runs in. Agents are keyed by it; for the
    /// singleton kinds it's just recorded, never matched on.
    cwd: String,
    pane: PaneId,
    visible: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum PopupKind {
    Shell,
    Agent,
    /// Transient `katu agents --pick`; removed when its process exits.
    Picker,
    /// `katu http` — the HTTP request tool (PRD §4.9).
    Http,
}

/// Stable ordering for listing popups and resolving jumps to them.
const POPUP_ORDER: [PopupKind; 4] = [
    PopupKind::Agent,
    PopupKind::Shell,
    PopupKind::Http,
    PopupKind::Picker,
];

impl PopupKind {
    fn label(self) -> &'static str {
        match self {
            Self::Shell => "shell",
            Self::Agent => "ai",
            Self::Picker => "agents",
            Self::Http => "http",
        }
    }
}

/// Frame title for a popup. Agents append their directory's basename, so
/// the per-project agents (`alt+a` in different directories) are told
/// apart at a glance instead of all reading "ai".
fn popup_title(popup: &Popup) -> String {
    match popup.kind {
        PopupKind::Agent => {
            let dir = std::path::Path::new(&popup.cwd)
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or(popup.cwd.as_str());
            format!("{} · {dir}", popup.kind.label())
        }
        PopupKind::Shell | PopupKind::Http | PopupKind::Picker => popup.kind.label().to_owned(),
    }
}

/// A popup's outer rectangle within `area`. Zoomed popups fill the area
/// so an agent or long response gets the whole screen; otherwise they sit
/// centered at 80% (but never below a usable floor on tiny terminals).
fn popup_frame_rect(area: Rect, zoomed: bool) -> Rect {
    if zoomed {
        return area;
    }
    let cols = (area.cols * 4 / 5).max(area.cols.min(20));
    let rows = (area.rows * 4 / 5).max(area.rows.min(6));
    Rect {
        x: area.x + (area.cols - cols) / 2,
        y: area.y + (area.rows - rows) / 2,
        cols,
        rows,
    }
}

/// Scrollback offset after paging `current` by `step` lines: further into
/// history when scrolling up, back toward live output (never past it) when
/// scrolling down.
fn paged_scrollback(current: usize, direction: mouse::ScrollDirection, step: usize) -> usize {
    match direction {
        mouse::ScrollDirection::Up => current.saturating_add(step),
        mouse::ScrollDirection::Down => current.saturating_sub(step),
    }
}

/// This binary's own path, for popups/windows that re-enter katu with a
/// subcommand. Note `spawn_pane` splits commands on whitespace, so an
/// install path containing spaces breaks these (pre-existing picker
/// limitation).
fn self_command(subcommand: &str) -> String {
    std::env::current_exe()
        .map(|exe| format!("{} {subcommand}", exe.display()))
        .unwrap_or_else(|_| format!("katu {subcommand}"))
}

struct Pane {
    parser: vt100::Parser,
    rows: u16,
    cols: u16,
    input_tx: std::sync::mpsc::Sender<Vec<u8>>,
    master: Box<dyn MasterPty + Send>,
    killer: Box<dyn ChildKiller + Send + Sync>,
    pid: Option<u32>,
    queries: QueryScanner,
    /// Whether this pane was spawned running the configured AI command,
    /// so a saved snapshot (`katu resurrect`) can restore it as an agent
    /// pane again rather than a plain shell.
    is_agent: bool,
}

impl Pane {
    /// Feeds PTY output into the grid. vt100 has arithmetic edge cases
    /// (e.g. wrap-after-shrink), and a parser panic must never take the
    /// whole session daemon down, so a crashed grid is rebuilt blank and
    /// repaired by the application's next repaint.
    ///
    /// Returns raw OSC queries (color introspection) that katu cannot
    /// answer itself; the actor forwards them to the attached terminal.
    fn process(&mut self, bytes: &[u8]) -> Vec<Vec<u8>> {
        let parser = &mut self.parser;
        let crashed =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| parser.process(bytes)))
                .is_err();
        if crashed {
            warn!("terminal parser crashed; resetting pane grid");
            self.parser = vt100::Parser::new(self.rows, self.cols, SCROLLBACK_LINES);
        }
        // The pane's terminal is katu's grid, so queries that applications
        // block on (fish probes DA at startup) must be answered here — the
        // real terminal never sees them.
        let mut passthrough = Vec::new();
        for query in self.queries.scan(bytes) {
            match query {
                TermQuery::OscColor(raw) => passthrough.push(raw),
                answered => {
                    let _ = self.input_tx.send(self.query_reply(&answered));
                }
            }
        }
        passthrough
    }

    fn query_reply(&self, query: &TermQuery) -> Vec<u8> {
        match query {
            // "VT102": honest about the feature set the grid emulates.
            TermQuery::PrimaryDeviceAttributes => b"\x1b[?6c".to_vec(),
            // "VT220 v1.0": a generic, uninteresting terminal identity.
            TermQuery::SecondaryDeviceAttributes => b"\x1b[>1;10;0c".to_vec(),
            TermQuery::DeviceStatus => b"\x1b[0n".to_vec(),
            TermQuery::CursorPosition => {
                let (row, col) = self.parser.screen().cursor_position();
                format!("\x1b[{};{}R", row + 1, col + 1).into_bytes()
            }
            TermQuery::CursorPositionDec => {
                let (row, col) = self.parser.screen().cursor_position();
                format!("\x1b[?{};{}R", row + 1, col + 1).into_bytes()
            }
            TermQuery::TerminalVersion => {
                format!("\x1bP>|katu {}\x1b\\", env!("CARGO_PKG_VERSION")).into_bytes()
            }
            // Forwarded by the actor, never answered here.
            TermQuery::OscColor(_) => Vec::new(),
        }
    }

    fn resize(&mut self, rows: u16, cols: u16) {
        self.rows = rows;
        self.cols = cols;
        let parser = &mut self.parser;
        let crashed =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| parser.set_size(rows, cols)))
                .is_err();
        if crashed {
            warn!("terminal parser crashed on resize; resetting pane grid");
            self.parser = vt100::Parser::new(rows, cols, SCROLLBACK_LINES);
        }
        let _ = self.master.resize(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        });
    }
}

#[derive(Default)]
struct RenderPlan {
    full: bool,
    panes: HashSet<PaneId>,
    /// An OSC 52 clipboard-set sequence to append to the next render,
    /// queued by a copy-mode yank.
    osc: Option<Vec<u8>>,
}

#[derive(PartialEq, Eq)]
enum Flow {
    Continue,
    End,
}

struct SessionActor {
    shared: Arc<SharedMeta>,
    status_bar: StatusBar,
    theme: StatusTheme,
    shell: String,
    /// Command launched by agent windows (`[ai] command`).
    ai_command: String,
    default_cwd: String,
    /// Rendered screen size (cols, rows); the most recent attach or
    /// resize wins.
    size: (u16, u16),
    windows: Vec<Window>,
    active_window: usize,
    panes: HashMap<PaneId, Pane>,
    next_pane_id: PaneId,
    /// Pane currently in copy mode (scrollback browsing + selection); its
    /// navigation keys are handled here instead of being forwarded to the
    /// shell.
    scroll: Option<CopyMode>,
    /// Floating popup panes: the shell/http/picker singletons plus one
    /// agent per working directory. At most one is visible at a time;
    /// hidden popups keep their process and grid alive.
    popups: Vec<Popup>,
    /// Pane of the popup to re-show once the transient picker closes.
    popup_restore: Option<PaneId>,
    /// Whether the visible popup is zoomed to fill the screen (`alt+z`).
    /// Reset whenever the popup is hidden, so each popup opens un-zoomed.
    popup_zoomed: bool,
    output_tx: broadcast::Sender<Vec<u8>>,
    msg_tx: mpsc::UnboundedSender<SessionMsg>,
    exit_tx: mpsc::UnboundedSender<(String, u64)>,
    /// Sends an OSC 9 notification when an agent transitions to waiting.
    notify: bool,
    /// Last known status per agent-hosting pane, for detecting that
    /// transition (see `check_agent_notifications`).
    agent_notify_state: HashMap<PaneId, crate::agents::AgentStatus>,
}

impl SessionActor {
    async fn run(mut self, mut rx: mpsc::UnboundedReceiver<SessionMsg>) {
        info!(name = %self.shared.name, "session started");
        // Keeps the themed status line's clock and process icons fresh.
        let mut clock = tokio::time::interval(std::time::Duration::from_secs(1));
        clock.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        'live: loop {
            tokio::select! {
                received = rx.recv() => {
                    let Some(first) = received else { break 'live };
                    let mut batch = vec![first];
                    while batch.len() < MSG_BATCH {
                        match rx.try_recv() {
                            Ok(msg) => batch.push(msg),
                            Err(_) => break,
                        }
                    }
                    let mut plan = RenderPlan::default();
                    for msg in batch {
                        if self.handle(msg, &mut plan) == Flow::End {
                            break 'live;
                        }
                    }
                    self.emit(&plan);
                }
                _ = clock.tick() => self.emit_status_refresh(),
            }
        }
        let _ = self
            .exit_tx
            .send((self.shared.name.clone(), self.shared.id));
        info!(name = %self.shared.name, "session ended");
    }

    /// Redraws just the status row (clock seconds, process changes) for
    /// the themed status line, and checks for agent status transitions
    /// worth a notification. The notification check runs regardless of
    /// whether the status bar itself is visible — a hidden/minimal bar
    /// shouldn't mean silently missing "your agent needs you."
    fn emit_status_refresh(&mut self) {
        if self.output_tx.receiver_count() == 0 {
            return;
        }
        let notification = self.check_agent_notifications();
        let redraw_bar = self.theme != StatusTheme::Minimal && self.status_visible();
        if !redraw_bar && notification.is_none() {
            return;
        }
        let mut buf = Vec::with_capacity(1024);
        if redraw_bar {
            buf.extend_from_slice(b"\x1b[?25l");
            self.draw_statusline(&mut buf);
            let regions = self.window_regions(&self.windows[self.active_window]);
            self.place_active_cursor(&mut buf, &regions);
        }
        if let Some(notification) = notification {
            buf.extend_from_slice(&notification);
        }
        let _ = self.output_tx.send(buf);
    }

    /// Compares every agent-hosting pane's current status (window leaves
    /// and popups — the same set `window_tabs`/`popup_agent_status`
    /// already draw from) against what was last seen; returns an OSC 9
    /// notification the first time one transitions into `Waiting` — the
    /// status "you want to see first" (see `agents::AgentStatus`).
    fn check_agent_notifications(&mut self) -> Option<Vec<u8>> {
        let mut fresh = HashMap::new();
        for window in &self.windows {
            for id in layout::leaves(&window.root) {
                if let Some(pid) = self.panes.get(&id).and_then(|pane| pane.pid) {
                    if let Some(status) = crate::agents::pane_agent_status(pid) {
                        fresh.insert(id, status);
                    }
                }
            }
        }
        for popup in &self.popups {
            if let Some(pid) = self.panes.get(&popup.pane).and_then(|pane| pane.pid) {
                if let Some(status) = crate::agents::pane_agent_status(pid) {
                    fresh.insert(popup.pane, status);
                }
            }
        }

        let newly_waiting = self.notify
            && fresh.iter().any(|(id, status)| {
                *status == crate::agents::AgentStatus::Waiting
                    && self.agent_notify_state.get(id) != Some(&crate::agents::AgentStatus::Waiting)
            });
        self.agent_notify_state = fresh;

        newly_waiting
            .then(|| render::osc9_notify(&format!("{}: agent needs your input", self.shared.name)))
    }

    fn handle(&mut self, msg: SessionMsg, plan: &mut RenderPlan) -> Flow {
        match msg {
            SessionMsg::PaneOutput(id, bytes) => {
                if let Some(pane) = self.panes.get_mut(&id) {
                    let passthrough = pane.process(&bytes);
                    let visible = match self.popups.iter().find(|popup| popup.pane == id) {
                        Some(popup) => popup.visible,
                        None => layout::contains(&self.windows[self.active_window].root, id),
                    };
                    if visible {
                        plan.panes.insert(id);
                        // Color queries go to the attached terminal; its
                        // reply returns via client stdin to this pane.
                        for query in passthrough {
                            if self.output_tx.receiver_count() > 0 {
                                let _ = self.output_tx.send(query);
                            }
                        }
                    }
                }
            }
            SessionMsg::PaneExited(id) => {
                if self.scroll.as_ref().is_some_and(|copy| copy.pane == id) {
                    self.scroll = None;
                }
                if self.remove_pane(id) {
                    return Flow::End;
                }
                plan.full = true;
            }
            SessionMsg::Input(bytes) => {
                if self.scroll.is_some() {
                    self.copy_input(&bytes, plan);
                } else {
                    // A visible popup grabs all input.
                    let target = self.active_target_pane();
                    if let Some(pane) = self.panes.get(&target) {
                        let _ = pane.input_tx.send(bytes);
                    }
                }
            }
            SessionMsg::Resize { cols, rows } => {
                let size = clamp_size(cols, rows);
                if size != self.size {
                    self.size = size;
                    self.relayout();
                    plan.full = true;
                }
            }
            SessionMsg::Command(command) => self.command(command, plan),
            SessionMsg::Attach { cols, rows, reply } => {
                let size = clamp_size(cols, rows);
                if size != self.size {
                    self.size = size;
                    self.relayout();
                    // Everyone already attached repaints at the new size.
                    plan.full = true;
                }
                let backlog = self.full_render();
                let _ = reply.send((self.output_tx.subscribe(), backlog));
            }
            SessionMsg::Capture { pane, reply } => {
                let _ = reply.send(self.capture(pane));
            }
            SessionMsg::CaptureAt {
                window,
                pane,
                reply,
            } => {
                let _ = reply.send(self.capture_at(window, pane));
            }
            SessionMsg::Panes { reply } => {
                let mut panes = Vec::new();
                // Popups are addressed as window 0, in a stable order.
                for (i, popup) in self.ordered_popups().into_iter().enumerate() {
                    panes.push((
                        0,
                        i as u32 + 1,
                        self.panes.get(&popup.pane).and_then(|pane| pane.pid),
                    ));
                }
                for (wi, window) in self.windows.iter().enumerate() {
                    for (pi, id) in layout::leaves(&window.root).iter().enumerate() {
                        panes.push((
                            wi as u32 + 1,
                            pi as u32 + 1,
                            self.panes.get(id).and_then(|pane| pane.pid),
                        ));
                    }
                }
                let _ = reply.send(panes);
            }
            SessionMsg::Snapshot { reply } => {
                let windows = self
                    .windows
                    .iter()
                    .map(|window| WindowSnapshot {
                        root: persist::from_layout_node(&window.root, &|id| {
                            (self.pane_cwd(id), self.pane_is_agent(id))
                        }),
                    })
                    .collect();
                let _ = reply.send(SessionSnapshot {
                    name: self.shared.name.clone(),
                    windows,
                });
            }
            SessionMsg::ConfigChanged {
                status_bar,
                theme,
                ai_command,
                notify,
            } => {
                self.status_bar = status_bar;
                self.theme = theme;
                self.ai_command = ai_command;
                self.notify = notify;
                plan.full = true;
            }
            SessionMsg::Kill => {
                for pane in self.panes.values_mut() {
                    let _ = pane.killer.kill();
                }
            }
        }
        Flow::Continue
    }

    fn command(&mut self, command: SessionCommand, plan: &mut RenderPlan) {
        // Any workspace command leaves copy mode first.
        if self.scroll.is_some() && command != SessionCommand::ScrollbackEnter {
            self.exit_copy_mode(plan);
        }
        // A visible popup owns the screen: the toggles hide or switch it,
        // alt+q kills it, a picker jump dismisses it, and everything else
        // is ignored until it goes away.
        if self.visible_popup().is_some() {
            match command {
                SessionCommand::TogglePopup => self.toggle_popup(PopupKind::Shell, plan),
                SessionCommand::ToggleAgentPopup => self.toggle_popup(PopupKind::Agent, plan),
                SessionCommand::ToggleAgentPicker => self.toggle_popup(PopupKind::Picker, plan),
                SessionCommand::ToggleHttpPopup => self.toggle_popup(PopupKind::Http, plan),
                // Zoom the popup to fill the screen (and back), so an agent
                // or a long HTTP response isn't boxed into the 80% frame.
                SessionCommand::ZoomToggle => {
                    self.popup_zoomed = !self.popup_zoomed;
                    self.relayout();
                    plan.full = true;
                }
                // Copy mode browses the popup's own pane, so its output can
                // be scrolled and yanked without dismissing it first.
                SessionCommand::ScrollbackEnter => self.enter_copy_mode(plan),
                // Scroll the popup's content: `alt+</>` and, since focus has
                // no meaning while a popup owns the screen, the vim-style
                // `alt+k`/`alt+j` (up/down) too. Left/right stay inert.
                SessionCommand::ScrollPaneUp
                | SessionCommand::FocusDirection {
                    direction: Direction::Up,
                } => self.scroll_popup(mouse::ScrollDirection::Up, plan),
                SessionCommand::ScrollPaneDown
                | SessionCommand::FocusDirection {
                    direction: Direction::Down,
                } => self.scroll_popup(mouse::ScrollDirection::Down, plan),
                SessionCommand::ClosePane => {
                    let pane = self.visible_popup().map(|popup| popup.pane);
                    if let Some(pane) = pane.and_then(|id| self.panes.get_mut(&id)) {
                        let _ = pane.killer.kill();
                    }
                }
                // A jump (from the agent picker) hides the popup and lands
                // on the target pane.
                SessionCommand::FocusPane { window, .. } if window > 0 => {
                    self.hide_visible_popup();
                    self.popup_restore = None;
                    self.command(command, plan);
                }
                _ => {}
            }
            return;
        }
        match command {
            SessionCommand::SplitVertical => self.split(SplitDir::Vertical, plan),
            SessionCommand::SplitHorizontal => self.split(SplitDir::Horizontal, plan),
            SessionCommand::NewWindow => self.open_window(None, false, plan),
            SessionCommand::NewAgentWindow => {
                let program = self.ai_command.clone();
                self.open_window(Some(program), true, plan);
            }
            SessionCommand::TogglePopup => self.toggle_popup(PopupKind::Shell, plan),
            SessionCommand::ToggleAgentPopup => self.toggle_popup(PopupKind::Agent, plan),
            SessionCommand::ToggleAgentPicker => self.toggle_popup(PopupKind::Picker, plan),
            SessionCommand::ToggleHttpPopup => self.toggle_popup(PopupKind::Http, plan),
            SessionCommand::NewHttpWindow => {
                let program = self_command("http --tui");
                self.open_window(Some(program), false, plan);
            }
            SessionCommand::NextWindow => {
                if self.windows.len() > 1 {
                    self.active_window = (self.active_window + 1) % self.windows.len();
                    plan.full = true;
                }
            }
            SessionCommand::PrevWindow => {
                if self.windows.len() > 1 {
                    self.active_window =
                        (self.active_window + self.windows.len() - 1) % self.windows.len();
                    plan.full = true;
                }
            }
            SessionCommand::SelectWindow { index } => {
                let idx = index.saturating_sub(1) as usize;
                if idx < self.windows.len() && idx != self.active_window {
                    self.active_window = idx;
                    plan.full = true;
                }
            }
            SessionCommand::FocusNextPane => {
                let window = &mut self.windows[self.active_window];
                let leaves = layout::leaves(&window.root);
                if leaves.len() > 1 {
                    let pos = leaves
                        .iter()
                        .position(|&id| id == window.active)
                        .unwrap_or(0);
                    window.active = leaves[(pos + 1) % leaves.len()];
                    if window.zoomed {
                        window.zoomed = false;
                        self.relayout();
                    }
                    plan.full = true;
                }
            }
            SessionCommand::ZoomToggle => {
                let window = &mut self.windows[self.active_window];
                if layout::leaves(&window.root).len() > 1 {
                    window.zoomed = !window.zoomed;
                    self.relayout();
                    plan.full = true;
                }
            }
            SessionCommand::ResizeGrow => self.resize_active_pane(layout::RESIZE_STEP, plan),
            SessionCommand::ResizeShrink => self.resize_active_pane(-layout::RESIZE_STEP, plan),
            SessionCommand::ScrollbackEnter => self.enter_copy_mode(plan),
            SessionCommand::ScrollPaneUp => self.scroll_pane(mouse::ScrollDirection::Up),
            SessionCommand::ScrollPaneDown => self.scroll_pane(mouse::ScrollDirection::Down),
            SessionCommand::FocusDirection { direction } => self.focus_direction(direction, plan),
            SessionCommand::FocusPane { window, pane } => {
                // Window 0 addresses the popups (see SessionMsg::Panes) by
                // 1-based slot; a bare toggle (pane 0) falls back to the
                // highest-priority popup.
                if window == 0 {
                    let ordered = self.ordered_popups();
                    let target = ordered
                        .get((pane.saturating_sub(1)) as usize)
                        .or_else(|| ordered.first())
                        .map(|popup| popup.pane);
                    if let Some(target) = target {
                        self.toggle_popup_pane(target, plan);
                    }
                    return;
                }
                let widx = window.saturating_sub(1) as usize;
                if widx < self.windows.len() {
                    self.active_window = widx;
                    let target = &mut self.windows[widx];
                    let leaves = layout::leaves(&target.root);
                    if let Some(&id) = leaves.get(pane.saturating_sub(1) as usize) {
                        target.active = id;
                    }
                    plan.full = true;
                }
            }
            SessionCommand::ResizeDivider { direction } => {
                let (dir, delta) = match direction {
                    Direction::Left => (SplitDir::Vertical, -layout::RESIZE_STEP),
                    Direction::Right => (SplitDir::Vertical, layout::RESIZE_STEP),
                    Direction::Up => (SplitDir::Horizontal, -layout::RESIZE_STEP),
                    Direction::Down => (SplitDir::Horizontal, layout::RESIZE_STEP),
                };
                let window = &mut self.windows[self.active_window];
                if !window.zoomed
                    && layout::resize_divider(&mut window.root, window.active, dir, delta)
                {
                    self.relayout();
                    plan.full = true;
                }
            }
            SessionCommand::ClosePane => {
                let active = self.windows[self.active_window].active;
                if let Some(pane) = self.panes.get_mut(&active) {
                    let _ = pane.killer.kill();
                }
            }
            SessionCommand::CloseWindow => {
                for id in layout::leaves(&self.windows[self.active_window].root) {
                    if let Some(pane) = self.panes.get_mut(&id) {
                        let _ = pane.killer.kill();
                    }
                }
            }
        }
    }

    /// The single visible popup, if any.
    fn visible_popup(&self) -> Option<&Popup> {
        self.popups.iter().find(|popup| popup.visible)
    }

    /// The pane in front right now — the visible popup's pane, or the
    /// active window pane. Keystrokes and copy mode both target it, so a
    /// popup can be scrolled without first dismissing it.
    fn active_target_pane(&self) -> PaneId {
        match self.visible_popup() {
            Some(popup) => popup.pane,
            None => self.windows[self.active_window].active,
        }
    }

    /// Feeds wheel events to the pane in front, so a full-screen app that
    /// tracks the mouse (less, htop) scrolls its own viewport. A no-op when
    /// the pane isn't tracking the mouse — a shell keeps copy mode (`alt+y`)
    /// instead of receiving stray bytes.
    fn scroll_pane(&self, direction: mouse::ScrollDirection) {
        let target = self.active_target_pane();
        let Some(pane) = self.panes.get(&target) else {
            return;
        };
        let screen = pane.parser.screen();
        if let Some(bytes) = mouse::wheel_input(
            screen.mouse_protocol_mode(),
            screen.mouse_protocol_encoding(),
            direction,
            WHEEL_NOTCHES,
        ) {
            let _ = pane.input_tx.send(bytes);
        }
    }

    /// Scrolls the visible popup a few lines. A mouse-tracking TUI (less,
    /// htop) scrolls its own viewport via a synthetic wheel event; an inline
    /// app like claude — which tracks no mouse and keeps its history in the
    /// pane's terminal scrollback — is scrolled by paging that scrollback
    /// and repainting the popup over it. This is what makes `alt+j`/`alt+k`
    /// read claude's output back without first entering copy mode.
    fn scroll_popup(&mut self, direction: mouse::ScrollDirection, plan: &mut RenderPlan) {
        let Some(pane_id) = self.visible_popup().map(|popup| popup.pane) else {
            return;
        };
        let Some(pane) = self.panes.get_mut(&pane_id) else {
            return;
        };
        let screen = pane.parser.screen();
        if let Some(bytes) = mouse::wheel_input(
            screen.mouse_protocol_mode(),
            screen.mouse_protocol_encoding(),
            direction,
            WHEEL_NOTCHES,
        ) {
            let _ = pane.input_tx.send(bytes);
            return;
        }
        let target = paged_scrollback(screen.scrollback(), direction, WHEEL_NOTCHES as usize);
        pane.parser.set_scrollback(target);
        plan.panes.insert(pane_id);
    }

    /// Screen rectangle the copy-mode pane occupies: the popup content
    /// area when browsing a visible popup, otherwise the pane's tile in
    /// the window layout.
    fn copy_pane_rect(&self, regions: &layout::Regions) -> Option<Rect> {
        let copy = self.scroll.as_ref()?;
        if let Some(popup) = self.visible_popup() {
            if popup.pane == copy.pane {
                return Some(self.popup_content_rect());
            }
        }
        regions
            .panes
            .iter()
            .find(|(pane, _)| *pane == copy.pane)
            .map(|(_, rect)| *rect)
    }

    fn hide_visible_popup(&mut self) {
        for popup in &mut self.popups {
            popup.visible = false;
            // Drop any scrollback offset left by `alt+j`/`alt+k` so the popup
            // reopens pinned to live output rather than mid-history.
            if let Some(pane) = self.panes.get_mut(&popup.pane) {
                pane.parser.set_scrollback(0);
            }
        }
        self.popup_zoomed = false;
    }

    /// Popups in a stable order — by kind priority (`POPUP_ORDER`), then
    /// creation order within a kind. This is the 1-based numbering the
    /// agent picker and `SessionMsg::Panes` address as window 0.
    fn ordered_popups(&self) -> Vec<&Popup> {
        let mut ordered = Vec::with_capacity(self.popups.len());
        for kind in POPUP_ORDER {
            ordered.extend(self.popups.iter().filter(|popup| popup.kind == kind));
        }
        ordered
    }

    /// Shows a specific popup (hiding any other), or hides it if it is
    /// already the visible one. Used by the picker jumping to a popup.
    fn toggle_popup_pane(&mut self, pane: PaneId, plan: &mut RenderPlan) {
        plan.full = true;
        let already_visible = self
            .popups
            .iter()
            .any(|popup| popup.pane == pane && popup.visible);
        self.hide_visible_popup();
        self.popup_restore = None;
        if !already_visible {
            if let Some(popup) = self.popups.iter_mut().find(|popup| popup.pane == pane) {
                popup.visible = true;
            }
        }
    }

    /// Toggles a popup kind: hides it when it is the visible one,
    /// otherwise shows it (switching away from any other visible popup and
    /// spawning its process on first use). Opening the picker over another
    /// popup remembers it, so it comes back when the picker closes.
    fn toggle_popup(&mut self, kind: PopupKind, plan: &mut RenderPlan) {
        plan.full = true;
        // Agents are addressed per directory — the working directory of
        // the active window pane, i.e. the project you're looking at. The
        // other kinds are singletons and ignore it.
        let cwd = self.pane_cwd(self.windows[self.active_window].active);
        let addresses =
            |popup: &Popup| popup.kind == kind && (kind != PopupKind::Agent || popup.cwd == cwd);

        // Already showing the addressed popup? Hide it.
        if let Some(popup) = self.popups.iter_mut().find(|p| addresses(p) && p.visible) {
            popup.visible = false;
            self.popup_restore = None;
            self.popup_zoomed = false;
            return;
        }
        let was_visible = self.visible_popup().map(|popup| popup.pane);
        self.hide_visible_popup();
        self.popup_restore = (kind == PopupKind::Picker).then_some(was_visible).flatten();

        // A hidden instance already exists? Bring it back.
        if let Some(popup) = self.popups.iter_mut().find(|p| addresses(p)) {
            popup.visible = true;
            return;
        }
        // Otherwise spawn a fresh one in the current directory.
        let rect = self.popup_content_rect();
        let program = match kind {
            PopupKind::Shell => None,
            PopupKind::Agent => Some(self.ai_command.clone()),
            // The picker exits after a choice, closing its popup with it.
            PopupKind::Picker => Some(self_command("agents --pick")),
            PopupKind::Http => Some(self_command("http --tui")),
        };
        match self.spawn_pane(rect, &cwd, program.as_deref(), kind == PopupKind::Agent) {
            Ok(pane) => self.popups.push(Popup {
                kind,
                cwd,
                pane,
                visible: true,
            }),
            Err(err) => warn!(%err, "failed to open popup"),
        }
    }

    /// The popup's outer rectangle (frame included): the whole pane area
    /// when zoomed (`alt+z`), otherwise centered at 80%.
    fn popup_rect(&self) -> Rect {
        popup_frame_rect(self.pane_area(), self.popup_zoomed)
    }

    /// The popup pane's content rectangle, inside the frame.
    fn popup_content_rect(&self) -> Rect {
        let rect = self.popup_rect();
        if rect.cols < 4 || rect.rows < 4 {
            return rect;
        }
        Rect {
            x: rect.x + 1,
            y: rect.y + 1,
            cols: rect.cols - 2,
            rows: rect.rows - 2,
        }
    }

    /// Opens a new window running `program` (or the shell) in the working
    /// directory of the current pane.
    fn open_window(&mut self, program: Option<String>, is_agent: bool, plan: &mut RenderPlan) {
        let cwd = self.pane_cwd(self.windows[self.active_window].active);
        let area = self.pane_area();
        match self.spawn_pane(area, &cwd, program.as_deref(), is_agent) {
            Ok(id) => {
                self.windows.push(Window {
                    root: Node::Leaf(id),
                    active: id,
                    zoomed: false,
                });
                self.active_window = self.windows.len() - 1;
                self.sync_window_count();
                // Opening window 2 can reveal the status line, which
                // shrinks every pane by a row.
                self.relayout();
                plan.full = true;
            }
            Err(err) => warn!(%err, "failed to open window"),
        }
    }

    /// Moves focus to the nearest pane in a direction, wezterm-style.
    fn focus_direction(&mut self, direction: Direction, plan: &mut RenderPlan) {
        let window = &self.windows[self.active_window];
        let regions = self.window_regions(window);
        let Some(&(_, active)) = regions.panes.iter().find(|(id, _)| *id == window.active) else {
            return;
        };
        let candidate = regions
            .panes
            .iter()
            .filter(|(id, _)| *id != window.active)
            .filter(|(_, r)| match direction {
                Direction::Left => r.x + r.cols <= active.x,
                Direction::Right => r.x >= active.x + active.cols,
                Direction::Up => r.y + r.rows <= active.y,
                Direction::Down => r.y >= active.y + active.rows,
            })
            .filter(|(_, r)| match direction {
                Direction::Left | Direction::Right => {
                    spans_overlap(r.y, r.rows, active.y, active.rows)
                }
                Direction::Up | Direction::Down => {
                    spans_overlap(r.x, r.cols, active.x, active.cols)
                }
            })
            .min_by_key(|(_, r)| match direction {
                Direction::Left => active.x - (r.x + r.cols),
                Direction::Right => r.x - (active.x + active.cols),
                Direction::Up => active.y - (r.y + r.rows),
                Direction::Down => r.y - (active.y + active.rows),
            })
            .map(|(id, _)| *id);
        if let Some(id) = candidate {
            self.windows[self.active_window].active = id;
            plan.full = true;
        }
    }

    fn resize_active_pane(&mut self, grow: i16, plan: &mut RenderPlan) {
        let window = &mut self.windows[self.active_window];
        if window.zoomed {
            return;
        }
        if layout::resize_split(&mut window.root, window.active, grow) {
            self.relayout();
            plan.full = true;
        }
    }

    /// Enters copy mode on whatever pane is in front — the visible popup's
    /// pane, or the active window pane — starting the cursor at that pane's
    /// own cursor. A no-op when already scrolling.
    fn enter_copy_mode(&mut self, plan: &mut RenderPlan) {
        if self.scroll.is_some() {
            return;
        }
        let target = self.active_target_pane();
        let cursor = self
            .panes
            .get(&target)
            .map(|pane| pane.parser.screen().cursor_position())
            .unwrap_or((0, 0));
        self.scroll = Some(CopyMode {
            pane: target,
            cursor,
            anchor: None,
        });
        plan.panes.insert(target);
    }

    fn exit_copy_mode(&mut self, plan: &mut RenderPlan) {
        if let Some(copy) = self.scroll.take() {
            if let Some(pane) = self.panes.get_mut(&copy.pane) {
                pane.parser.set_scrollback(0);
            }
            plan.panes.insert(copy.pane);
        }
    }

    /// Copy-mode key handling: `h`/`l` move the cursor's column; `j`/`k`/
    /// PgUp/PgDn move or page its row (see `move_copy_row`); `g`/`G` jump
    /// to the oldest/newest line (see `jump_copy_view`); `v` marks or
    /// clears the selection anchor; `y` yanks the selection to the system
    /// clipboard and exits; `q`/`Esc` exit outright.
    ///
    /// A stdin read can legitimately coalesce several keystrokes into one
    /// chunk (e.g. a human holding `l`, or — as hit while testing this —
    /// any fast automated input), so this tokenizes the whole chunk rather
    /// than matching it as a single unit; matching the chunk wholesale
    /// would silently drop every key in it whenever more than one arrived
    /// together.
    fn copy_input(&mut self, bytes: &[u8], plan: &mut RenderPlan) {
        let mut i = 0;
        while i < bytes.len() {
            let (key, len) = parse_copy_key(&bytes[i..]);
            i += len.max(1);
            self.handle_copy_key(key, plan);
            if self.scroll.is_none() {
                break; // copy mode ended; any trailing bytes are dropped
            }
        }
    }

    fn handle_copy_key(&mut self, key: CopyKey, plan: &mut RenderPlan) {
        let Some(copy) = &self.scroll else { return };
        let pane_id = copy.pane;
        match key {
            CopyKey::Quit => self.exit_copy_mode(plan),
            CopyKey::Yank => {
                self.yank_selection(plan);
                self.exit_copy_mode(plan);
            }
            CopyKey::Mark => {
                let copy = self.scroll.as_mut().expect("checked scroll is Some above");
                copy.anchor = if copy.anchor.is_some() {
                    None
                } else {
                    Some(copy.cursor)
                };
                plan.panes.insert(pane_id);
            }
            CopyKey::Left => {
                let copy = self.scroll.as_mut().expect("checked scroll is Some above");
                copy.cursor.1 = copy.cursor.1.saturating_sub(1);
                plan.panes.insert(pane_id);
            }
            CopyKey::Right => {
                let cols = self
                    .panes
                    .get(&pane_id)
                    .map(|pane| pane.parser.screen().size().1)
                    .unwrap_or(1);
                let copy = self.scroll.as_mut().expect("checked scroll is Some above");
                copy.cursor.1 = (copy.cursor.1 + 1).min(cols.saturating_sub(1));
                plan.panes.insert(pane_id);
            }
            CopyKey::Up => self.move_copy_row(1, plan),
            CopyKey::Down => self.move_copy_row(-1, plan),
            CopyKey::PageUp | CopyKey::PageDown => {
                let page = self
                    .panes
                    .get(&pane_id)
                    .map(|pane| i64::from(pane.parser.screen().size().0.saturating_sub(2).max(1)))
                    .unwrap_or(1);
                let delta = if key == CopyKey::PageUp { page } else { -page };
                self.move_copy_row(delta, plan);
            }
            CopyKey::Oldest => self.jump_copy_view(true, plan),
            CopyKey::Newest => self.jump_copy_view(false, plan),
            CopyKey::Other => {}
        }
    }

    /// Moves the copy-mode cursor's row by `delta_up` (positive = toward
    /// older lines), paging the viewport when the cursor would otherwise
    /// leave it. If a selection anchor is active, a page that would push
    /// the anchor outside the visible screen is rejected outright rather
    /// than applied partially — vt100's `Screen` only ever exposes the
    /// currently visible viewport, so keeping the anchor on-screen is what
    /// keeps the selection representable at all (see `copy::shift_anchor`).
    fn move_copy_row(&mut self, delta_up: i64, plan: &mut RenderPlan) {
        let Some(copy) = &self.scroll else { return };
        let pane_id = copy.pane;
        let old_col = copy.cursor.1;
        let old_row = i64::from(copy.cursor.0);
        let anchor = copy.anchor;

        let Some(pane) = self.panes.get_mut(&pane_id) else {
            self.scroll = None;
            return;
        };
        let (rows, _) = pane.parser.screen().size();
        let rows_max = i64::from(rows.saturating_sub(1));
        let old_scrollback = pane.parser.screen().scrollback() as i64;

        let mut new_row = old_row - delta_up;
        let mut delta_scrollback = 0i64;
        if new_row < 0 {
            delta_scrollback = -new_row;
            new_row = 0;
        } else if new_row > rows_max {
            delta_scrollback = rows_max - new_row;
            new_row = rows_max;
        }

        let mut actual_delta = 0i64;
        if delta_scrollback != 0 {
            pane.parser
                .set_scrollback(old_scrollback.saturating_add(delta_scrollback).max(0) as usize);
            let actual_scrollback = pane.parser.screen().scrollback() as i64;
            actual_delta = actual_scrollback - old_scrollback;
            // vt100 may have clamped further than requested (hit the
            // oldest or newest line); give back whatever it refused to
            // the row.
            new_row = new_row
                .saturating_add(delta_scrollback.saturating_sub(actual_delta))
                .clamp(0, rows_max);

            if let Some(anchor) = anchor {
                if copy::shift_anchor(anchor, actual_delta, rows).is_none() {
                    // Would push the anchor off-screen: reject this move
                    // entirely rather than losing track of the selection.
                    pane.parser.set_scrollback(old_scrollback.max(0) as usize);
                    return;
                }
            }
        }

        let copy = self.scroll.as_mut().expect("checked scroll is Some above");
        copy.cursor = (new_row as u16, old_col);
        if actual_delta != 0 {
            copy.anchor = copy
                .anchor
                .and_then(|a| copy::shift_anchor(a, actual_delta, rows));
        }
        plan.panes.insert(pane_id);
    }

    /// Jumps the copy-mode viewport to the oldest (`g`) or newest (`G`)
    /// line, same anchor-preserving rejection as `move_copy_row`.
    fn jump_copy_view(&mut self, to_oldest: bool, plan: &mut RenderPlan) {
        let Some(copy) = &self.scroll else { return };
        let pane_id = copy.pane;
        let anchor = copy.anchor;

        let Some(pane) = self.panes.get_mut(&pane_id) else {
            self.scroll = None;
            return;
        };
        let (rows, _) = pane.parser.screen().size();
        let old_scrollback = pane.parser.screen().scrollback() as i64;
        // SCROLLBACK_LINES bounds the real history; any large value gets
        // clamped by vt100 to whatever's actually available.
        let target = if to_oldest {
            SCROLLBACK_LINES as i64
        } else {
            0
        };
        pane.parser.set_scrollback(target.max(0) as usize);
        let actual_scrollback = pane.parser.screen().scrollback() as i64;
        let delta = actual_scrollback - old_scrollback;

        if let Some(anchor) = anchor {
            if copy::shift_anchor(anchor, delta, rows).is_none() {
                pane.parser.set_scrollback(old_scrollback.max(0) as usize);
                return;
            }
        }

        let new_row = if to_oldest { 0 } else { rows.saturating_sub(1) };
        let copy = self.scroll.as_mut().expect("checked scroll is Some above");
        copy.cursor.0 = new_row;
        if delta != 0 {
            copy.anchor = copy.anchor.and_then(|a| copy::shift_anchor(a, delta, rows));
        }
        plan.panes.insert(pane_id);
    }

    /// Copies the current selection (if any) to the system clipboard via
    /// OSC 52, queued onto the next render.
    fn yank_selection(&mut self, plan: &mut RenderPlan) {
        let Some(copy) = &self.scroll else { return };
        let Some(anchor) = copy.anchor else { return };
        let cursor = copy.cursor;
        let Some(pane) = self.panes.get(&copy.pane) else {
            return;
        };
        let (start_row, start_col, end_row, end_col) = copy::normalize(anchor, cursor);
        let text = pane
            .parser
            .screen()
            .contents_between(start_row, start_col, end_row, end_col);
        if !text.is_empty() {
            plan.osc = Some(copy::osc52_copy(&text));
        }
    }

    fn split(&mut self, dir: SplitDir, plan: &mut RenderPlan) {
        // Splitting always acts on the real layout, so leave zoom first.
        if self.windows[self.active_window].zoomed {
            self.windows[self.active_window].zoomed = false;
            self.relayout();
            plan.full = true;
        }
        let (target, rect) = {
            let window = &self.windows[self.active_window];
            let regions = self.window_regions(window);
            match regions.panes.iter().find(|(id, _)| *id == window.active) {
                Some(&(id, rect)) => (id, rect),
                None => return,
            }
        };
        if !layout::can_split(rect, dir) {
            debug!(name = %self.shared.name, "pane too small to split");
            return;
        }
        let cwd = self.pane_cwd(target);
        match self.spawn_pane(rect, &cwd, None, false) {
            Ok(new_pane) => {
                let window = &mut self.windows[self.active_window];
                layout::split_leaf(&mut window.root, target, dir, new_pane);
                window.active = new_pane;
                self.relayout();
                plan.full = true;
            }
            Err(err) => warn!(%err, "failed to split pane"),
        }
    }

    /// Removes a dead pane; returns true when the session is over.
    fn remove_pane(&mut self, id: PaneId) -> bool {
        if self.panes.remove(&id).is_none() {
            return false;
        }
        // Popups live outside the window layout.
        if let Some(pos) = self.popups.iter().position(|popup| popup.pane == id) {
            let kind = self.popups[pos].kind;
            self.popups.remove(pos);
            // A dying popup can't stay zoomed; the next one opens un-zoomed.
            self.popup_zoomed = false;
            // A closing picker restores the popup it covered.
            if kind == PopupKind::Picker {
                if let Some(restore) = self.popup_restore.take() {
                    if let Some(popup) = self.popups.iter_mut().find(|p| p.pane == restore) {
                        popup.visible = true;
                    }
                }
            }
            return false;
        }
        let Some(idx) = self
            .windows
            .iter()
            .position(|window| layout::contains(&window.root, id))
        else {
            return false;
        };
        match layout::remove_leaf(&mut self.windows[idx].root, id) {
            Removed::WholeWindow => {
                self.windows.remove(idx);
                self.sync_window_count();
                if self.windows.is_empty() {
                    return true;
                }
                if self.active_window >= self.windows.len() {
                    self.active_window = self.windows.len() - 1;
                }
            }
            Removed::Collapsed => {
                let window = &mut self.windows[idx];
                window.zoomed = false;
                if window.active == id {
                    window.active = layout::leaves(&window.root)[0];
                }
            }
            Removed::NotFound => {}
        }
        self.relayout();
        false
    }

    /// Pane rectangles for a window, honoring zoom.
    fn window_regions(&self, window: &Window) -> layout::Regions {
        let area = self.pane_area();
        if window.zoomed {
            layout::Regions {
                panes: vec![(window.active, area)],
                borders: Vec::new(),
            }
        } else {
            layout::regions(&window.root, area)
        }
    }

    /// Spawns a pane running `program` (whitespace-split command line) or
    /// the user's shell.
    fn spawn_pane(
        &mut self,
        rect: Rect,
        cwd: &str,
        program: Option<&str>,
        is_agent: bool,
    ) -> Result<PaneId> {
        let id = self.next_pane_id;
        self.next_pane_id += 1;

        let pty = native_pty_system();
        let pair = pty
            .openpty(PtySize {
                rows: rect.rows,
                cols: rect.cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .context("failed to open pty")?;

        let mut parts = program
            .unwrap_or(&self.shell)
            .split_whitespace()
            .map(str::to_string);
        let executable = parts.next().unwrap_or_else(|| self.shell.clone());
        let mut cmd = CommandBuilder::new(&executable);
        cmd.args(parts);
        if Path::new(cwd).is_dir() {
            cmd.cwd(cwd);
        }
        cmd.env(ENV_SESSION, &self.shared.name);
        cmd.env(ENV_AI_CONTEXT, &self.shared.ai_context_path);
        // The pane runs against katu's grid, not the user's terminal, so
        // advertise the feature set the grid actually emulates.
        cmd.env("TERM", "screen-256color");
        for var in GRAPHICS_ENV_VARS {
            cmd.env_remove(var);
        }

        let mut child = pair
            .slave
            .spawn_command(cmd)
            .with_context(|| format!("failed to spawn {executable}"))?;
        drop(pair.slave);

        let mut pty_reader = pair
            .master
            .try_clone_reader()
            .context("failed to clone pty reader")?;
        let mut pty_writer = pair
            .master
            .take_writer()
            .context("failed to take pty writer")?;
        let killer = child.clone_killer();
        let pid = child.process_id();

        // PTY output → actor.
        {
            let tx = self.msg_tx.clone();
            std::thread::spawn(move || {
                let mut buf = [0u8; 8192];
                loop {
                    match pty_reader.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            if tx
                                .send(SessionMsg::PaneOutput(id, buf[..n].to_vec()))
                                .is_err()
                            {
                                break;
                            }
                        }
                    }
                }
            });
        }

        // Actor → PTY input.
        let (input_tx, input_rx) = std::sync::mpsc::channel::<Vec<u8>>();
        std::thread::spawn(move || {
            while let Ok(bytes) = input_rx.recv() {
                if pty_writer.write_all(&bytes).is_err() {
                    break;
                }
                let _ = pty_writer.flush();
            }
        });

        // Reap the shell and tell the actor the pane is gone.
        {
            let tx = self.msg_tx.clone();
            std::thread::spawn(move || {
                let _ = child.wait();
                let _ = tx.send(SessionMsg::PaneExited(id));
            });
        }

        let parser = vt100::Parser::new(rect.rows, rect.cols, SCROLLBACK_LINES);
        self.panes.insert(
            id,
            Pane {
                parser,
                rows: rect.rows,
                cols: rect.cols,
                input_tx,
                master: pair.master,
                killer,
                pid,
                queries: QueryScanner::default(),
                is_agent,
            },
        );
        Ok(id)
    }

    /// Whether the pane was spawned running the AI command, for
    /// `katu resurrect` to restore it as an agent pane again.
    fn pane_is_agent(&self, id: PaneId) -> bool {
        self.panes.get(&id).is_some_and(|pane| pane.is_agent)
    }

    /// Rebuilds a layout subtree from a snapshot, spawning one real pane
    /// per leaf. `rect` only sizes each pane's initial PTY — `restore()`
    /// calls `relayout()` once every window is built, which resizes
    /// everything to its real position in the finished tree. An agent
    /// leaf always comes back running the AI command (never silently
    /// downgraded to a plain shell); `resume_flag`, if configured, is
    /// appended so e.g. Claude Code's `--continue` resumes the most
    /// recent conversation for the leaf's restored cwd.
    fn spawn_node(
        &mut self,
        snapshot: &NodeSnapshot,
        rect: Rect,
        resume_flag: &str,
    ) -> Result<Node> {
        match snapshot {
            NodeSnapshot::Leaf { cwd, agent } => {
                let program = agent.then(|| {
                    if resume_flag.is_empty() {
                        self.ai_command.clone()
                    } else {
                        format!("{} {resume_flag}", self.ai_command)
                    }
                });
                let id = self.spawn_pane(rect, cwd, program.as_deref(), *agent)?;
                Ok(Node::Leaf(id))
            }
            NodeSnapshot::Split {
                dir,
                ratio,
                first,
                second,
            } => Ok(Node::Split {
                dir: *dir,
                ratio: *ratio,
                first: Box::new(self.spawn_node(first, rect, resume_flag)?),
                second: Box::new(self.spawn_node(second, rect, resume_flag)?),
            }),
        }
    }

    /// The working directory for a new pane: the current directory of the
    /// pane it splits from (via /proc), or the session's original one.
    fn pane_cwd(&self, id: PaneId) -> String {
        if let Some(pid) = self.panes.get(&id).and_then(|pane| pane.pid) {
            if let Ok(path) = std::fs::read_link(format!("/proc/{pid}/cwd")) {
                return path.to_string_lossy().into_owned();
            }
        }
        self.default_cwd.clone()
    }

    fn status_visible(&self) -> bool {
        match self.status_bar {
            StatusBar::Visible => true,
            StatusBar::Hidden => false,
            StatusBar::Auto => self.windows.len() > 1,
        }
    }

    fn pane_area(&self) -> Rect {
        let (cols, rows) = self.size;
        let rows = if self.status_visible() {
            rows.saturating_sub(1)
        } else {
            rows
        };
        Rect {
            x: 0,
            y: 0,
            cols,
            rows: rows.max(1),
        }
    }

    /// Resizes every pane's PTY and grid to its current rectangle.
    fn relayout(&mut self) {
        let mut sized = Vec::new();
        for window in &self.windows {
            sized.extend(self.window_regions(window).panes);
        }
        for popup in &self.popups {
            sized.push((popup.pane, self.popup_content_rect()));
        }
        for (id, rect) in sized {
            if let Some(pane) = self.panes.get_mut(&id) {
                pane.resize(rect.rows, rect.cols);
            }
        }
    }

    fn sync_window_count(&self) {
        self.shared
            .windows
            .store(self.windows.len() as u32, Ordering::SeqCst);
    }

    fn emit(&self, plan: &RenderPlan) {
        if self.output_tx.receiver_count() == 0 {
            return;
        }
        let mut bytes = if plan.full {
            self.full_render()
        } else if !plan.panes.is_empty() {
            self.render_dirty(&plan.panes)
        } else if plan.osc.is_some() {
            Vec::new()
        } else {
            return;
        };
        if let Some(osc) = &plan.osc {
            bytes.extend_from_slice(osc);
        }
        let _ = self.output_tx.send(bytes);
    }

    fn full_render(&self) -> Vec<u8> {
        let mut buf = Vec::with_capacity(8192);
        render::begin_full(&mut buf);
        let window = &self.windows[self.active_window];
        let regions = self.window_regions(window);
        for (id, rect) in &regions.panes {
            if let Some(pane) = self.panes.get(id) {
                render::draw_pane(&mut buf, pane.parser.screen(), *rect);
            }
        }
        for border in &regions.borders {
            render::draw_border(&mut buf, border);
        }
        self.draw_statusline(&mut buf);
        // The popup paints before the copy overlays so that, when copy mode
        // is browsing the popup, its selection and badge land on top of the
        // popup rather than being covered by it.
        self.draw_popup(&mut buf);
        self.draw_copy_selection(&mut buf, &regions);
        self.draw_copy_badge(&mut buf, &regions);
        self.place_active_cursor(&mut buf, &regions);
        buf
    }

    fn render_dirty(&self, dirty: &HashSet<PaneId>) -> Vec<u8> {
        let mut buf = Vec::with_capacity(4096);
        buf.extend_from_slice(b"\x1b[?25l");
        let regions = self.window_regions(&self.windows[self.active_window]);
        for (id, rect) in &regions.panes {
            if dirty.contains(id) {
                if let Some(pane) = self.panes.get(id) {
                    render::draw_pane(&mut buf, pane.parser.screen(), *rect);
                }
            }
        }
        // Repaint the popup before the copy overlays so background updates
        // that overlap it can never leave holes, and so a popup being
        // browsed in copy mode keeps its selection and badge on top.
        self.draw_popup(&mut buf);
        self.draw_copy_selection(&mut buf, &regions);
        self.draw_copy_badge(&mut buf, &regions);
        self.place_active_cursor(&mut buf, &regions);
        buf
    }

    /// Paints the visible popup — frame, content, cursor — over everything.
    fn draw_popup(&self, buf: &mut Vec<u8>) {
        let Some(popup) = self.visible_popup() else {
            return;
        };
        render::draw_popup_frame(buf, self.popup_rect(), &popup_title(popup));
        if let Some(pane) = self.panes.get(&popup.pane) {
            render::draw_pane(buf, pane.parser.screen(), self.popup_content_rect());
        }
    }

    fn draw_statusline(&self, buf: &mut Vec<u8>) {
        if !self.status_visible() {
            return;
        }
        let row = self.size.1.saturating_sub(1);
        let window = &self.windows[self.active_window];
        match &self.theme {
            StatusTheme::Minimal => render::draw_status(
                buf,
                row,
                self.size.0,
                &self.shared.name,
                self.windows.len(),
                self.active_window,
                window.zoomed,
            ),
            StatusTheme::Katu => status::draw_katu(
                buf,
                row,
                self.size.0,
                &self.shared.name,
                &self.window_tabs(),
                self.popup_agent_status(),
            ),
            StatusTheme::Shugyo => status::draw_shugyo(
                buf,
                row,
                self.size.0,
                &self.shared.name,
                &self.window_tabs(),
                self.popup_agent_status(),
            ),
            StatusTheme::Craftzdog => {
                let (win, pane) = self.active_location();
                status::draw_craftzdog(
                    buf,
                    row,
                    self.size.0,
                    &self.shared.name,
                    win,
                    pane,
                    &self.window_tabs(),
                )
            }
            StatusTheme::Custom(custom) => status::draw_custom(
                buf,
                row,
                self.size.0,
                &status::BarInput {
                    session: &self.shared.name,
                    tabs: &self.window_tabs(),
                    popup_agent: self.popup_agent_status(),
                    location: self.active_location(),
                },
                custom,
            ),
        }
    }

    /// 1-based (window, pane) of the currently focused pane, for the
    /// `session:window.pane` segment in the craftzdog theme.
    fn active_location(&self) -> (u32, u32) {
        let window = &self.windows[self.active_window];
        let pane = layout::leaves(&window.root)
            .iter()
            .position(|&id| id == window.active)
            .map(|pos| pos as u32 + 1)
            .unwrap_or(1);
        (self.active_window as u32 + 1, pane)
    }

    /// Status of an AI agent living in the popup (visible or hidden), so
    /// the bar can flag it even when the popup is dismissed.
    fn popup_agent_status(&self) -> Option<crate::agents::AgentStatus> {
        self.popups
            .iter()
            .filter_map(|popup| self.panes.get(&popup.pane)?.pid)
            .filter_map(crate::agents::pane_agent_status)
            .max()
    }

    /// Tab info for the themed status line: the foreground process and
    /// working directory of each window's active pane, read from /proc.
    fn window_tabs(&self) -> Vec<status::WindowTab> {
        self.windows
            .iter()
            .enumerate()
            .map(|(i, window)| {
                let pane = self.panes.get(&window.active);
                let pid = pane
                    .and_then(|p| p.master.process_group_leader())
                    .map(|pid| pid as u32)
                    .or_else(|| pane.and_then(|p| p.pid));
                // The most urgent AI agent hosted by any pane of the window.
                let agent = layout::leaves(&window.root)
                    .iter()
                    .filter_map(|id| self.panes.get(id).and_then(|pane| pane.pid))
                    .filter_map(crate::agents::pane_agent_status)
                    .max();
                status::WindowTab {
                    process: pid.map(process_comm).unwrap_or_default(),
                    cwd: pid.map(cwd_basename).unwrap_or_else(|| "?".to_string()),
                    active: i == self.active_window,
                    zoomed: window.zoomed,
                    agent,
                }
            })
            .collect()
    }

    /// Paints the reverse-video selection overlay while copy mode has an
    /// active anchor.
    fn draw_copy_selection(&self, buf: &mut Vec<u8>, regions: &layout::Regions) {
        let Some(copy) = &self.scroll else { return };
        let Some(anchor) = copy.anchor else { return };
        let Some(rect) = self.copy_pane_rect(regions) else {
            return;
        };
        if let Some(pane) = self.panes.get(&copy.pane) {
            let (start_row, start_col, end_row, end_col) = copy::normalize(anchor, copy.cursor);
            render::draw_selection(
                buf,
                pane.parser.screen(),
                rect,
                start_row,
                start_col,
                end_row,
                end_col,
            );
        }
    }

    fn draw_copy_badge(&self, buf: &mut Vec<u8>, regions: &layout::Regions) {
        let Some(copy) = &self.scroll else { return };
        if let Some(rect) = self.copy_pane_rect(regions) {
            if let Some(pane) = self.panes.get(&copy.pane) {
                render::draw_copy_badge(
                    buf,
                    rect,
                    pane.parser.screen().scrollback(),
                    copy.anchor.is_some(),
                );
            }
        }
    }

    fn place_active_cursor(&self, buf: &mut Vec<u8>, regions: &layout::Regions) {
        // A visible popup owns the cursor.
        if let Some(popup) = self.visible_popup() {
            if let Some(pane) = self.panes.get(&popup.pane) {
                render::place_cursor(buf, pane.parser.screen(), self.popup_content_rect());
            }
            return;
        }
        // In copy mode, the real cursor shows where the copy-mode cursor
        // is (not the pane's own, now-frozen cursor) — so the user can
        // actually see where they are while browsing/selecting.
        if let Some(copy) = &self.scroll {
            if let Some((_, rect)) = regions.panes.iter().find(|(pane, _)| *pane == copy.pane) {
                render::move_to(buf, rect.y + copy.cursor.0, rect.x + copy.cursor.1);
                buf.extend_from_slice(b"\x1b[?25h");
                return;
            }
        }
        let window = &self.windows[self.active_window];
        if let Some((_, rect)) = regions.panes.iter().find(|(id, _)| *id == window.active) {
            if let Some(pane) = self.panes.get(&window.active) {
                render::place_cursor(buf, pane.parser.screen(), *rect);
            }
        }
    }

    /// Visible text of a pane, numbered 1-based in layout order within the
    /// active window.
    fn capture(&self, pane: u32) -> Result<String, String> {
        let window = &self.windows[self.active_window];
        let leaves = layout::leaves(&window.root);
        let id = pane
            .checked_sub(1)
            .and_then(|idx| leaves.get(idx as usize))
            .ok_or_else(|| {
                format!(
                    "pane {pane} does not exist; the active window has {} pane(s)",
                    leaves.len()
                )
            })?;
        Ok(self
            .panes
            .get(id)
            .map(|pane| pane.parser.screen().contents())
            .unwrap_or_default())
    }

    /// Captures a pane addressed by (window, pane) — window 0 is the popups
    /// (in `ordered_popups` order), any other is a 1-based window tab. Used
    /// by the agent picker's preview, which must reach agents in background
    /// windows and popups, not just the active window.
    fn capture_at(&self, window: u32, pane: u32) -> Result<String, String> {
        let id = if window == 0 {
            let ordered = self.ordered_popups();
            *ordered
                .get(pane.saturating_sub(1) as usize)
                .map(|popup| &popup.pane)
                .ok_or_else(|| format!("popup {pane} does not exist"))?
        } else {
            let target = self
                .windows
                .get(window.saturating_sub(1) as usize)
                .ok_or_else(|| format!("window {window} does not exist"))?;
            let leaves = layout::leaves(&target.root);
            *pane
                .checked_sub(1)
                .and_then(|idx| leaves.get(idx as usize))
                .ok_or_else(|| format!("pane {pane} does not exist in window {window}"))?
        };
        Ok(self
            .panes
            .get(&id)
            .map(|pane| pane.parser.screen().contents())
            .unwrap_or_default())
    }
}

/// Terminal queries that applications send and block on until answered.
#[derive(Debug, Clone, PartialEq, Eq)]
enum TermQuery {
    /// `CSI c` — fish waits up to 10s on this at startup.
    PrimaryDeviceAttributes,
    /// `CSI > c`
    SecondaryDeviceAttributes,
    /// `CSI 5 n`
    DeviceStatus,
    /// `CSI 6 n`
    CursorPosition,
    /// `CSI ? 6 n`
    CursorPositionDec,
    /// `CSI > q` (XTVERSION)
    TerminalVersion,
    /// `OSC 10/11 ;?` foreground/background color query, carried verbatim.
    /// Katu can't answer honestly (it doesn't know the palette), so it is
    /// forwarded to the attached terminal, whose reply flows back through
    /// client stdin into the asking pane.
    OscColor(Vec<u8>),
}

/// Recognizes terminal queries in a PTY output stream, correctly across
/// chunk boundaries. CSI queries are answered by katu; OSC 10/11 color
/// queries are forwarded. Everything else goes unanswered, which
/// applications treat as "unsupported" once the DA answer arrives.
#[derive(Default)]
struct QueryScanner {
    state: ScanState,
    params: Vec<u8>,
    has_intermediate: bool,
    osc_overflow: bool,
}

#[derive(Default, PartialEq)]
enum ScanState {
    #[default]
    Ground,
    Escape,
    Csi,
    Osc,
    OscEscape,
}

const MAX_OSC_PARAMS: usize = 32;

impl QueryScanner {
    fn scan(&mut self, bytes: &[u8]) -> Vec<TermQuery> {
        let mut found = Vec::new();
        for &byte in bytes {
            match self.state {
                ScanState::Ground => {
                    if byte == 0x1b {
                        self.state = ScanState::Escape;
                    }
                }
                ScanState::Escape => match byte {
                    b'[' => {
                        self.state = ScanState::Csi;
                        self.params.clear();
                        self.has_intermediate = false;
                    }
                    b']' => {
                        self.state = ScanState::Osc;
                        self.params.clear();
                        self.osc_overflow = false;
                    }
                    0x1b => {}
                    _ => self.state = ScanState::Ground,
                },
                ScanState::Csi => match byte {
                    // Parameter bytes, including the `>` / `?` markers.
                    0x30..=0x3f => {
                        if self.params.len() < 16 {
                            self.params.push(byte);
                        }
                    }
                    // Intermediates (e.g. the space in `CSI 6 SP q`,
                    // cursor-style) mean this is not a query.
                    0x20..=0x2f => self.has_intermediate = true,
                    0x1b => self.state = ScanState::Escape,
                    0x40..=0x7e => {
                        if !self.has_intermediate && self.params.len() < 16 {
                            if let Some(query) = classify_query(&self.params, byte) {
                                found.push(query);
                            }
                        }
                        self.state = ScanState::Ground;
                    }
                    _ => self.state = ScanState::Ground,
                },
                ScanState::Osc => match byte {
                    0x07 => {
                        if let Some(query) = self.finish_osc(b"\x07") {
                            found.push(query);
                        }
                        self.state = ScanState::Ground;
                    }
                    0x1b => self.state = ScanState::OscEscape,
                    _ => {
                        if self.params.len() < MAX_OSC_PARAMS {
                            self.params.push(byte);
                        } else {
                            self.osc_overflow = true;
                        }
                    }
                },
                ScanState::OscEscape => {
                    if byte == b'\\' {
                        if let Some(query) = self.finish_osc(b"\x1b\\") {
                            found.push(query);
                        }
                    }
                    self.state = ScanState::Ground;
                }
            }
        }
        found
    }

    fn finish_osc(&mut self, terminator: &[u8]) -> Option<TermQuery> {
        if self.osc_overflow || !matches!(self.params.as_slice(), b"10;?" | b"11;?") {
            return None;
        }
        let mut raw = Vec::with_capacity(2 + self.params.len() + terminator.len());
        raw.extend_from_slice(b"\x1b]");
        raw.extend_from_slice(&self.params);
        raw.extend_from_slice(terminator);
        Some(TermQuery::OscColor(raw))
    }
}

fn classify_query(params: &[u8], final_byte: u8) -> Option<TermQuery> {
    match (params, final_byte) {
        (b"" | b"0", b'c') => Some(TermQuery::PrimaryDeviceAttributes),
        (b">" | b">0", b'c') => Some(TermQuery::SecondaryDeviceAttributes),
        (b"5", b'n') => Some(TermQuery::DeviceStatus),
        (b"6", b'n') => Some(TermQuery::CursorPosition),
        (b"?6", b'n') => Some(TermQuery::CursorPositionDec),
        (b">" | b">0", b'q') => Some(TermQuery::TerminalVersion),
        _ => None,
    }
}

/// Whether two 1-D spans share at least one cell.
fn spans_overlap(a: u16, a_len: u16, b: u16, b_len: u16) -> bool {
    a.max(b) < (a + a_len).min(b + b_len)
}

/// Process name from /proc (what wezterm calls foreground_process_name).
fn process_comm(pid: u32) -> String {
    std::fs::read_to_string(format!("/proc/{pid}/comm"))
        .map(|comm| comm.trim().to_string())
        .unwrap_or_default()
}

/// Basename of a process's working directory, `~` for home itself.
fn cwd_basename(pid: u32) -> String {
    let Ok(path) = std::fs::read_link(format!("/proc/{pid}/cwd")) else {
        return "?".to_string();
    };
    if std::env::var_os("HOME").is_some_and(|home| Path::new(&home) == path) {
        return "~".to_string();
    }
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "/".to_string())
}

/// Creates the AI context file with owner-only permissions (PRD §5.3) so
/// external AI CLIs inherit a safe file no matter their umask.
fn ensure_private_file(path: &Path) -> Result<()> {
    if path.exists() {
        return Ok(());
    }
    OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)
        .with_context(|| format!("failed to create {}", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn popup_scroll_pages_history_and_pins_at_live() {
        use mouse::ScrollDirection::{Down, Up};
        // Up walks further into history; down walks back toward live output.
        assert_eq!(paged_scrollback(0, Up, 3), 3);
        assert_eq!(paged_scrollback(3, Up, 3), 6);
        assert_eq!(paged_scrollback(6, Down, 3), 3);
        // Scrolling down never underflows past the live tail.
        assert_eq!(paged_scrollback(2, Down, 3), 0, "clamps at live output");
        assert_eq!(paged_scrollback(0, Down, 3), 0);
    }

    #[test]
    fn recognizes_common_queries() {
        let mut scanner = QueryScanner::default();
        let found = scanner.scan(b"hello\x1b[c\x1b[>0c\x1b[5n\x1b[6n\x1b[>0q");
        assert_eq!(
            found,
            vec![
                TermQuery::PrimaryDeviceAttributes,
                TermQuery::SecondaryDeviceAttributes,
                TermQuery::DeviceStatus,
                TermQuery::CursorPosition,
                TermQuery::TerminalVersion,
            ]
        );
    }

    #[test]
    fn recognizes_queries_split_across_chunks() {
        let mut scanner = QueryScanner::default();
        let mut found = Vec::new();
        for byte in b"fish startup \x1b[0c done" {
            found.extend(scanner.scan(&[*byte]));
        }
        assert_eq!(found, vec![TermQuery::PrimaryDeviceAttributes]);
    }

    #[test]
    fn forwards_osc_color_queries_verbatim() {
        let mut scanner = QueryScanner::default();
        let found = scanner.scan(b"\x1b]11;?\x07\x1b]10;?\x1b\\\x1b]0;title\x07");
        assert_eq!(
            found,
            vec![
                TermQuery::OscColor(b"\x1b]11;?\x07".to_vec()),
                TermQuery::OscColor(b"\x1b]10;?\x1b\\".to_vec()),
            ]
        );
    }

    #[test]
    fn ignores_non_queries() {
        let mut scanner = QueryScanner::default();
        // Cursor movement, colors, cursor-style set (intermediate space),
        // kitty keyboard probe, and a plain DA-like final with params.
        let found = scanner.scan(b"\x1b[2J\x1b[1;31mred\x1b[6 q\x1b[?u\x1b[38;5;196mc");
        assert!(found.is_empty(), "{found:?}");
    }

    #[test]
    fn ignores_overlong_parameter_strings() {
        let mut scanner = QueryScanner::default();
        let found = scanner.scan(b"\x1b[0000000000000000000c");
        assert!(found.is_empty(), "{found:?}");
    }

    fn area() -> Rect {
        Rect {
            x: 0,
            y: 0,
            cols: 100,
            rows: 40,
        }
    }

    #[test]
    fn unzoomed_popup_is_centered_at_four_fifths() {
        let rect = popup_frame_rect(area(), false);
        assert_eq!(rect.cols, 80);
        assert_eq!(rect.rows, 32);
        assert_eq!(rect.x, 10);
        assert_eq!(rect.y, 4);
    }

    #[test]
    fn zoomed_popup_fills_the_whole_area() {
        assert_eq!(popup_frame_rect(area(), true), area());
    }

    #[test]
    fn zoom_never_shrinks_below_the_unzoomed_frame() {
        // On any size, zooming only ever grows the popup.
        for (cols, rows) in [(24u16, 8u16), (100, 40), (240, 60)] {
            let area = Rect {
                x: 0,
                y: 0,
                cols,
                rows,
            };
            let unzoomed = popup_frame_rect(area, false);
            let zoomed = popup_frame_rect(area, true);
            assert!(zoomed.cols >= unzoomed.cols, "{cols}x{rows}");
            assert!(zoomed.rows >= unzoomed.rows, "{cols}x{rows}");
        }
    }
}
