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
use katu_core::protocol::SessionCommand;
use katu_core::session::SessionInfo;
use katu_core::{timefmt, ENV_AI_CONTEXT, ENV_SESSION};
use portable_pty::{native_pty_system, ChildKiller, CommandBuilder, MasterPty, PtySize};
use tokio::sync::{broadcast, mpsc, oneshot};
use tracing::{debug, info, warn};

use super::layout::{self, Node, PaneId, Rect, Removed, SplitDir};
use super::render;

/// Buffered rendered chunks per attached client before it starts skipping.
const OUTPUT_CHANNEL_CAPACITY: usize = 256;

/// Messages handled per render pass; keeps bursts from starving clients.
const MSG_BATCH: usize = 64;

/// Smallest session size the server will honor; tiny grids make terminal
/// emulation degenerate (every character wraps).
const MIN_SIZE: (u16, u16) = (10, 3);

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
        shell: std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".to_string()),
        default_cwd: cwd.to_string(),
        size: clamp_size(cols, rows),
        windows: Vec::new(),
        active_window: 0,
        panes: HashMap::new(),
        next_pane_id: 1,
        output_tx,
        msg_tx: msg_tx.clone(),
        exit_tx,
    };
    let area = actor.pane_area();
    let first = actor.spawn_pane(area, cwd)?;
    actor.windows.push(Window {
        root: Node::Leaf(first),
        active: first,
    });
    tokio::spawn(actor.run(msg_rx));

    Ok(SessionHandle { shared, msg_tx })
}

struct Window {
    root: Node,
    active: PaneId,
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
}

impl Pane {
    /// Feeds PTY output into the grid. vt100 has arithmetic edge cases
    /// (e.g. wrap-after-shrink), and a parser panic must never take the
    /// whole session daemon down, so a crashed grid is rebuilt blank and
    /// repaired by the application's next repaint.
    fn process(&mut self, bytes: &[u8]) {
        let parser = &mut self.parser;
        let crashed =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| parser.process(bytes)))
                .is_err();
        if crashed {
            warn!("terminal parser crashed; resetting pane grid");
            self.parser = vt100::Parser::new(self.rows, self.cols, 0);
        }
        // The pane's terminal is katu's grid, so queries that applications
        // block on (fish probes DA at startup) must be answered here — the
        // real terminal never sees them.
        for query in self.queries.scan(bytes) {
            let _ = self.input_tx.send(self.query_reply(query));
        }
    }

    fn query_reply(&self, query: TermQuery) -> Vec<u8> {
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
            self.parser = vt100::Parser::new(rows, cols, 0);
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
}

#[derive(PartialEq, Eq)]
enum Flow {
    Continue,
    End,
}

struct SessionActor {
    shared: Arc<SharedMeta>,
    status_bar: StatusBar,
    shell: String,
    default_cwd: String,
    /// Rendered screen size (cols, rows); the most recent attach or
    /// resize wins.
    size: (u16, u16),
    windows: Vec<Window>,
    active_window: usize,
    panes: HashMap<PaneId, Pane>,
    next_pane_id: PaneId,
    output_tx: broadcast::Sender<Vec<u8>>,
    msg_tx: mpsc::UnboundedSender<SessionMsg>,
    exit_tx: mpsc::UnboundedSender<(String, u64)>,
}

impl SessionActor {
    async fn run(mut self, mut rx: mpsc::UnboundedReceiver<SessionMsg>) {
        info!(name = %self.shared.name, "session started");
        'live: while let Some(first) = rx.recv().await {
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
        let _ = self
            .exit_tx
            .send((self.shared.name.clone(), self.shared.id));
        info!(name = %self.shared.name, "session ended");
    }

    fn handle(&mut self, msg: SessionMsg, plan: &mut RenderPlan) -> Flow {
        match msg {
            SessionMsg::PaneOutput(id, bytes) => {
                if let Some(pane) = self.panes.get_mut(&id) {
                    pane.process(&bytes);
                    if layout::contains(&self.windows[self.active_window].root, id) {
                        plan.panes.insert(id);
                    }
                }
            }
            SessionMsg::PaneExited(id) => {
                if self.remove_pane(id) {
                    return Flow::End;
                }
                plan.full = true;
            }
            SessionMsg::Input(bytes) => {
                let active = self.windows[self.active_window].active;
                if let Some(pane) = self.panes.get(&active) {
                    let _ = pane.input_tx.send(bytes);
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
            SessionMsg::Kill => {
                for pane in self.panes.values_mut() {
                    let _ = pane.killer.kill();
                }
            }
        }
        Flow::Continue
    }

    fn command(&mut self, command: SessionCommand, plan: &mut RenderPlan) {
        match command {
            SessionCommand::SplitVertical => self.split(SplitDir::Vertical, plan),
            SessionCommand::SplitHorizontal => self.split(SplitDir::Horizontal, plan),
            SessionCommand::NewWindow => {
                let cwd = self.pane_cwd(self.windows[self.active_window].active);
                let area = self.pane_area();
                match self.spawn_pane(area, &cwd) {
                    Ok(id) => {
                        self.windows.push(Window {
                            root: Node::Leaf(id),
                            active: id,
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
                    plan.full = true;
                }
            }
        }
    }

    fn split(&mut self, dir: SplitDir, plan: &mut RenderPlan) {
        let area = self.pane_area();
        let (target, rect) = {
            let window = &self.windows[self.active_window];
            let regions = layout::regions(&window.root, area);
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
        match self.spawn_pane(rect, &cwd) {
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
                if window.active == id {
                    window.active = layout::leaves(&window.root)[0];
                }
            }
            Removed::NotFound => {}
        }
        self.relayout();
        false
    }

    fn spawn_pane(&mut self, rect: Rect, cwd: &str) -> Result<PaneId> {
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

        let mut cmd = CommandBuilder::new(&self.shell);
        if Path::new(cwd).is_dir() {
            cmd.cwd(cwd);
        }
        cmd.env(ENV_SESSION, &self.shared.name);
        cmd.env(ENV_AI_CONTEXT, &self.shared.ai_context_path);
        // The pane runs against katu's grid, not the user's terminal, so
        // advertise the feature set the grid actually emulates.
        cmd.env("TERM", "screen-256color");

        let mut child = pair
            .slave
            .spawn_command(cmd)
            .with_context(|| format!("failed to spawn {}", self.shell))?;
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

        let parser = vt100::Parser::new(rect.rows, rect.cols, 0);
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
            },
        );
        Ok(id)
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
        let area = self.pane_area();
        for window in &self.windows {
            for (id, rect) in layout::regions(&window.root, area).panes {
                if let Some(pane) = self.panes.get_mut(&id) {
                    pane.resize(rect.rows, rect.cols);
                }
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
        let bytes = if plan.full {
            self.full_render()
        } else if !plan.panes.is_empty() {
            self.render_dirty(&plan.panes)
        } else {
            return;
        };
        let _ = self.output_tx.send(bytes);
    }

    fn full_render(&self) -> Vec<u8> {
        let mut buf = Vec::with_capacity(8192);
        render::begin_full(&mut buf);
        let area = self.pane_area();
        let regions = layout::regions(&self.windows[self.active_window].root, area);
        for (id, rect) in &regions.panes {
            if let Some(pane) = self.panes.get(id) {
                render::draw_pane(&mut buf, pane.parser.screen(), *rect);
            }
        }
        for border in &regions.borders {
            render::draw_border(&mut buf, border);
        }
        if self.status_visible() {
            render::draw_status(
                &mut buf,
                self.size.1.saturating_sub(1),
                self.size.0,
                &self.shared.name,
                self.windows.len(),
                self.active_window,
            );
        }
        self.place_active_cursor(&mut buf, &regions);
        buf
    }

    fn render_dirty(&self, dirty: &HashSet<PaneId>) -> Vec<u8> {
        let mut buf = Vec::with_capacity(4096);
        buf.extend_from_slice(b"\x1b[?25l");
        let area = self.pane_area();
        let regions = layout::regions(&self.windows[self.active_window].root, area);
        for (id, rect) in &regions.panes {
            if dirty.contains(id) {
                if let Some(pane) = self.panes.get(id) {
                    render::draw_pane(&mut buf, pane.parser.screen(), *rect);
                }
            }
        }
        self.place_active_cursor(&mut buf, &regions);
        buf
    }

    fn place_active_cursor(&self, buf: &mut Vec<u8>, regions: &layout::Regions) {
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
}

/// Terminal queries that applications send and block on until answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
}

/// Recognizes terminal queries in a PTY output stream, correctly across
/// chunk boundaries. Only CSI-style queries are handled; OSC/DCS queries
/// (color introspection, terminfo) go unanswered, which applications treat
/// as "unsupported" once the DA answer arrives.
#[derive(Default)]
struct QueryScanner {
    state: ScanState,
    params: Vec<u8>,
    has_intermediate: bool,
}

#[derive(Default, PartialEq)]
enum ScanState {
    #[default]
    Ground,
    Escape,
    Csi,
}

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
            }
        }
        found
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
}
