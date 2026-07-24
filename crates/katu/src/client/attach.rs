//! Bridges the local terminal to an attached session: raw mode, stdin
//! forwarding with prefix-key commands (detach, splits, windows, session
//! switching), SIGWINCH resize forwarding, and rendered output.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex};
use std::thread::Thread;

use anyhow::{Context, Result};
use katu_core::config::{Bindings, Config};
use katu_core::keys::{self, KeyBinding};
use katu_core::protocol::{frame, Direction, Request, Response, SessionCommand};

/// Fallback prefix (Ctrl+Space) when the configured binding can't be parsed.
const DEFAULT_PREFIX: u8 = 0x00;

struct KeyMap {
    prefix: u8,
    detach: KeyBinding,
    session_switcher: KeyBinding,
    /// Like `session_switcher`, this opens a native client-drawn picker
    /// rather than sending a command to the server.
    agent_picker: KeyBinding,
    /// Opens the client-drawn Claude plan-usage popup.
    usage_popup: KeyBinding,
    prefixed: HashMap<u8, SessionCommand>,
    /// Alt+key chords; terminals send them as ESC followed by the key.
    alt: HashMap<u8, SessionCommand>,
}

impl KeyMap {
    fn from_bindings(bindings: &Bindings) -> Self {
        let mut prefixed = HashMap::new();
        let mut alt = HashMap::new();
        {
            let mut bind = |binding: &str, fallback: KeyBinding, command: SessionCommand| {
                match keys::parse_binding(binding).unwrap_or(fallback) {
                    KeyBinding::Prefixed(key) => prefixed.insert(key, command),
                    KeyBinding::Alt(key) => alt.insert(key, command),
                };
            };
            use KeyBinding::{Alt, Prefixed};
            use SessionCommand as Cmd;
            bind(&bindings.split_vertical, Alt(b'\\'), Cmd::SplitVertical);
            bind(&bindings.split_horizontal, Alt(b'-'), Cmd::SplitHorizontal);
            bind(&bindings.window_new, Alt(b'n'), Cmd::NewWindow);
            bind(&bindings.window_next, Prefixed(b'n'), Cmd::NextWindow);
            bind(&bindings.window_prev, Prefixed(b'p'), Cmd::PrevWindow);
            bind(&bindings.window_close, Alt(b'Q'), Cmd::CloseWindow);
            bind(
                &bindings.pane_focus_next,
                Prefixed(b'o'),
                Cmd::FocusNextPane,
            );
            bind(&bindings.pane_zoom, Alt(b'z'), Cmd::ZoomToggle);
            bind(&bindings.pane_close, Alt(b'q'), Cmd::ClosePane);
            bind(&bindings.pane_grow, Prefixed(b'='), Cmd::ResizeGrow);
            bind(&bindings.pane_shrink, Prefixed(b'-'), Cmd::ResizeShrink);
            bind(&bindings.scrollback, Alt(b'y'), Cmd::ScrollbackEnter);
            bind(&bindings.popup, Alt(b'p'), Cmd::TogglePopup);
            bind(&bindings.agent_popup, Alt(b'a'), Cmd::ToggleAgentPopup);
            bind(&bindings.http_popup, Alt(b'r'), Cmd::ToggleHttpPopup);
            bind(&bindings.scroll_up, Alt(b'<'), Cmd::ScrollPaneUp);
            bind(&bindings.scroll_down, Alt(b'>'), Cmd::ScrollPaneDown);
            for (binding, fallback, direction) in [
                (&bindings.pane_focus_left, b'h', Direction::Left),
                (&bindings.pane_focus_down, b'j', Direction::Down),
                (&bindings.pane_focus_up, b'k', Direction::Up),
                (&bindings.pane_focus_right, b'l', Direction::Right),
            ] {
                bind(binding, Alt(fallback), Cmd::FocusDirection { direction });
            }
            for (binding, fallback, direction) in [
                (&bindings.pane_resize_left, b'H', Direction::Left),
                (&bindings.pane_resize_down, b'J', Direction::Down),
                (&bindings.pane_resize_up, b'K', Direction::Up),
                (&bindings.pane_resize_right, b'L', Direction::Right),
            ] {
                bind(binding, Alt(fallback), Cmd::ResizeDivider { direction });
            }
        }
        Self {
            prefix: keys::parse_prefix(&bindings.prefix).unwrap_or(DEFAULT_PREFIX),
            detach: keys::parse_binding(&bindings.detach).unwrap_or(KeyBinding::Prefixed(b'd')),
            session_switcher: keys::parse_binding(&bindings.session_switcher)
                .unwrap_or(KeyBinding::Alt(b's')),
            agent_picker: keys::parse_binding(&bindings.agent_picker)
                .unwrap_or(KeyBinding::Alt(b'u')),
            usage_popup: keys::parse_binding(&bindings.usage_popup)
                .unwrap_or(KeyBinding::Alt(b'i')),
            prefixed,
            alt,
        }
    }

    /// Resolves the key pressed after the prefix. Window tabs are always
    /// reachable as `prefix + 1..9`.
    fn prefixed_command(&self, key: u8) -> Option<SessionCommand> {
        select_window(key).or_else(|| self.prefixed.get(&key).copied())
    }

    /// Resolves an Alt chord; `alt + 1..9` selects windows like wezterm.
    fn alt_command(&self, key: u8) -> Option<SessionCommand> {
        select_window(key).or_else(|| self.alt.get(&key).copied())
    }
}

fn select_window(key: u8) -> Option<SessionCommand> {
    if key.is_ascii_digit() && key != b'0' {
        Some(SessionCommand::SelectWindow {
            index: (key - b'0') as u32,
        })
    } else {
        None
    }
}

struct RawModeGuard;

impl RawModeGuard {
    fn enable() -> Result<Self> {
        crossterm::terminal::enable_raw_mode()?;
        Ok(Self)
    }
}

impl Drop for RawModeGuard {
    fn drop(&mut self) {
        let _ = crossterm::terminal::disable_raw_mode();
    }
}

/// Switches the terminal to its alternate screen for the lifetime of an
/// attachment, restoring the primary screen on drop. Without this katu
/// paints onto the primary screen, so every repainted frame piles up in
/// the terminal's own scrollback — and a mouse-wheel scroll browses those
/// stale frames instead of ever reaching katu (its panes and popups can
/// only be scrolled from copy mode). The alternate screen has no
/// scrollback of its own, which is exactly what keeps the wheel from
/// hijacking the view.
struct AltScreenGuard;

impl AltScreenGuard {
    fn enter() -> Result<Self> {
        let mut out = std::io::stdout();
        out.write_all(b"\x1b[?1049h")?;
        out.flush()?;
        Ok(Self)
    }
}

impl Drop for AltScreenGuard {
    fn drop(&mut self) {
        let mut out = std::io::stdout();
        let _ = out.write_all(b"\x1b[?1049l");
        let _ = out.flush();
    }
}

/// Why the current connection's read loop ended, set by `forward_stdin`
/// before it shuts the connection down, and consumed by the main loop in
/// [`bridge`] to decide what happens next.
enum EndReason {
    Detach,
    Switch,
    PickAgent,
    ShowUsage,
}

/// Bridges the terminal to a session, and to further sessions if the user
/// switches (§ `alt+s`) — the whole point of a switch is that it never
/// returns control to the shell the way a real detach does. The stdin and
/// resize threads are spawned once and outlive any number of switches:
/// they always send through whatever `writer` currently holds, so a
/// switch only needs to replace that socket and let the main loop start
/// reading the new one.
pub fn bridge(stream: UnixStream, session_name: &str) -> Result<()> {
    let config = Config::load().unwrap_or_default();
    let keymap = Arc::new(KeyMap::from_bindings(&config.bindings));
    let writer = Arc::new(Mutex::new(stream.try_clone()?));
    let end_reason: Arc<Mutex<Option<EndReason>>> = Arc::new(Mutex::new(None));
    let stdin_thread: Arc<Mutex<Option<Thread>>> = Arc::new(Mutex::new(None));

    {
        let writer = Arc::clone(&writer);
        let keymap = Arc::clone(&keymap);
        let end_reason = Arc::clone(&end_reason);
        let stdin_thread = Arc::clone(&stdin_thread);
        std::thread::spawn(move || forward_stdin(&writer, &keymap, &end_reason, &stdin_thread));
    }
    {
        let writer = Arc::clone(&writer);
        std::thread::spawn(move || forward_resizes(&writer));
    }

    // The exit line has to land on the primary screen, in cooked mode, so
    // both guards drop before it prints. Everything the user interacts with
    // happens inside this block, on the alternate screen.
    let farewell = {
        let _raw_mode = RawModeGuard::enable()?;
        let _alt_screen = AltScreenGuard::enter()?;

        let mut reader = stream;
        let mut current = session_name.to_string();
        loop {
            pump_output(&mut reader);
            let reason = end_reason.lock().expect("end reason lock poisoned").take();
            // Switch and the agent picker both resolve a session to
            // (re)attach to; cancelling either lands back on the current one.
            let target = match reason {
                None => break format!("[katu] session '{current}' ended"),
                Some(EndReason::Detach) => break format!("[katu] detached from '{current}'"),
                Some(EndReason::Switch) => {
                    let sessions = super::fetch_sessions();
                    super::switcher::pick(&sessions, &current).unwrap_or_else(|| current.clone())
                }
                Some(EndReason::PickAgent) => {
                    let agents = super::fetch_agents();
                    match super::agent_picker::pick(&agents, super::capture_agent) {
                        // Focus the pane server-side before attaching to its
                        // session, so the agent is already in view on arrival.
                        Some(pick) => {
                            super::focus_pane(&pick.session, pick.window, pick.pane);
                            pick.session
                        }
                        None => current.clone(),
                    }
                }
                // A read-only overlay: draw it, then reattach to the session
                // the user was already on.
                Some(EndReason::ShowUsage) => {
                    super::usage_popup::show(&super::fetch_usage());
                    current.clone()
                }
            };
            match reconnect(&target) {
                Ok(new_stream) => {
                    let Ok(clone) = new_stream.try_clone() else {
                        break format!("[katu] failed to attach to '{target}'");
                    };
                    *writer.lock().expect("writer lock poisoned") = clone;
                    reader = new_stream;
                    current = target;
                    if let Some(thread) = stdin_thread
                        .lock()
                        .expect("stdin thread lock poisoned")
                        .as_ref()
                    {
                        thread.unpark();
                    }
                }
                Err(err) => break format!("[katu] couldn't attach to '{target}': {err:#}"),
            }
        }
    };
    println!("\n{farewell}");
    Ok(())
}

/// Server → stdout until the connection ends (session over, detach, or a
/// switch shutting it down deliberately).
fn pump_output(reader: &mut UnixStream) {
    let mut stdout = std::io::stdout();
    let mut buf = [0u8; 8192];
    loop {
        match reader.read(&mut buf) {
            Ok(0) | Err(_) => return,
            Ok(n) => {
                if stdout.write_all(&buf[..n]).is_err() {
                    return;
                }
                let _ = stdout.flush();
            }
        }
    }
}

/// Connects to the server and attaches to `target`. `Request::Attach`
/// only ever creates the *default* session (a bare `katu`); a named
/// target that doesn't exist yet is rejected, so a picker pick of a
/// brand-new name falls back to `Request::Start` — same two-step the
/// picker's own "create" affordance implies.
fn reconnect(target: &str) -> Result<UnixStream> {
    let (cols, rows) = super::terminal_size();
    let cwd = super::current_dir();

    let mut stream = UnixStream::connect(katu_core::paths::socket_path())
        .context("the katu server is not running")?;
    let attach = Request::Attach {
        name: Some(target.to_string()),
        cwd: cwd.clone(),
        cols,
        rows,
    };
    super::send_request(&mut stream, &attach)?;
    match super::read_response(&mut stream)? {
        Response::Attached { .. } => return Ok(stream),
        Response::Error { .. } => {} // likely "no session named …"; try creating it
        _ => anyhow::bail!("unexpected server response"),
    }

    let mut stream = UnixStream::connect(katu_core::paths::socket_path())
        .context("the katu server is not running")?;
    let start = Request::Start {
        name: target.to_string(),
        cwd,
        cols,
        rows,
        detached: false,
        agent: false,
    };
    super::send_request(&mut stream, &start)?;
    match super::read_response(&mut stream)? {
        Response::Attached { .. } => Ok(stream),
        Response::Error { message } => anyhow::bail!(message),
        _ => anyhow::bail!("unexpected server response"),
    }
}

/// What the input scanner decided to do with a span of stdin bytes,
/// in order.
#[derive(Debug, PartialEq, Eq)]
enum Action {
    Forward(Vec<u8>),
    Command(SessionCommand),
    Detach,
    SwitchSession,
    PickAgent,
    ShowUsage,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum SeqState {
    #[default]
    Ground,
    /// Inside `ESC [ … final`.
    Csi,
    /// Inside `ESC ] … (BEL | ESC \)`.
    Osc,
    OscEsc,
    /// Inside `ESC P … ESC \`.
    Dcs,
    DcsEsc,
    /// `ESC O` + one byte.
    Ss3,
}

/// Scans stdin, separating real keystrokes from terminal-generated escape
/// sequences. This matters because terminal *replies* (e.g. the OSC color
/// answers katu forwards for panes) arrive on stdin and end with the
/// String Terminator `ESC \` — the same bytes as Alt+\. Bytes inside
/// CSI/OSC/DCS/SS3 sequences are forwarded verbatim and never match
/// chords. Sequence state persists across reads; a lone ESC at the end of
/// a read is a real Escape press and is flushed immediately.
#[derive(Default)]
struct InputScanner {
    pending_prefix: bool,
    seq: SeqState,
}

impl InputScanner {
    fn scan(&mut self, keymap: &KeyMap, chunk: &[u8]) -> Vec<Action> {
        let mut actions = Vec::new();
        let mut out: Vec<u8> = Vec::with_capacity(chunk.len() + 1);
        let command = |actions: &mut Vec<Action>, out: &mut Vec<u8>, cmd| {
            if !out.is_empty() {
                actions.push(Action::Forward(std::mem::take(out)));
            }
            actions.push(cmd);
        };
        let mut i = 0;
        while i < chunk.len() {
            let byte = chunk[i];

            // Inside an escape sequence: forward verbatim, track the end.
            if self.seq != SeqState::Ground {
                out.push(byte);
                self.seq = match (self.seq, byte) {
                    (SeqState::Csi, 0x40..=0x7e) => SeqState::Ground,
                    (SeqState::Csi, _) => SeqState::Csi,
                    (SeqState::Osc, 0x07) => SeqState::Ground,
                    (SeqState::Osc, 0x1b) => SeqState::OscEsc,
                    (SeqState::Osc, _) => SeqState::Osc,
                    (SeqState::OscEsc, b'\\') => SeqState::Ground,
                    (SeqState::OscEsc, _) => SeqState::Osc,
                    (SeqState::Dcs, 0x1b) => SeqState::DcsEsc,
                    (SeqState::Dcs, _) => SeqState::Dcs,
                    (SeqState::DcsEsc, b'\\') => SeqState::Ground,
                    (SeqState::DcsEsc, _) => SeqState::Dcs,
                    (SeqState::Ss3, _) => SeqState::Ground,
                    (SeqState::Ground, _) => unreachable!(),
                };
                i += 1;
                continue;
            }

            if self.pending_prefix {
                self.pending_prefix = false;
                if keymap.detach == KeyBinding::Prefixed(byte) {
                    command(&mut actions, &mut out, Action::Detach);
                } else if keymap.session_switcher == KeyBinding::Prefixed(byte) {
                    command(&mut actions, &mut out, Action::SwitchSession);
                } else if keymap.agent_picker == KeyBinding::Prefixed(byte) {
                    command(&mut actions, &mut out, Action::PickAgent);
                } else if keymap.usage_popup == KeyBinding::Prefixed(byte) {
                    command(&mut actions, &mut out, Action::ShowUsage);
                } else if let Some(cmd) = keymap.prefixed_command(byte) {
                    command(&mut actions, &mut out, Action::Command(cmd));
                } else {
                    out.push(keymap.prefix);
                    out.push(byte);
                }
                i += 1;
                continue;
            }
            if byte == keymap.prefix {
                self.pending_prefix = true;
                i += 1;
                continue;
            }
            if byte == 0x1b {
                let Some(&next) = chunk.get(i + 1) else {
                    // Lone trailing ESC: a real Escape press.
                    out.push(byte);
                    i += 1;
                    continue;
                };
                match next {
                    b'[' => {
                        out.extend_from_slice(&[byte, next]);
                        self.seq = SeqState::Csi;
                        i += 2;
                        continue;
                    }
                    b']' => {
                        out.extend_from_slice(&[byte, next]);
                        self.seq = SeqState::Osc;
                        i += 2;
                        continue;
                    }
                    b'P' => {
                        out.extend_from_slice(&[byte, next]);
                        self.seq = SeqState::Dcs;
                        i += 2;
                        continue;
                    }
                    b'O' => {
                        out.extend_from_slice(&[byte, next]);
                        self.seq = SeqState::Ss3;
                        i += 2;
                        continue;
                    }
                    0x1b => {
                        // ESC ESC: forward one, re-examine the second.
                        out.push(byte);
                        i += 1;
                        continue;
                    }
                    _ => {}
                }
                if keymap.detach == KeyBinding::Alt(next) {
                    command(&mut actions, &mut out, Action::Detach);
                    i += 2;
                    continue;
                }
                if keymap.session_switcher == KeyBinding::Alt(next) {
                    command(&mut actions, &mut out, Action::SwitchSession);
                    i += 2;
                    continue;
                }
                if keymap.agent_picker == KeyBinding::Alt(next) {
                    command(&mut actions, &mut out, Action::PickAgent);
                    i += 2;
                    continue;
                }
                if keymap.usage_popup == KeyBinding::Alt(next) {
                    command(&mut actions, &mut out, Action::ShowUsage);
                    i += 2;
                    continue;
                }
                if let Some(cmd) = keymap.alt_command(next) {
                    command(&mut actions, &mut out, Action::Command(cmd));
                    i += 2;
                    continue;
                }
                out.extend_from_slice(&[byte, next]);
                i += 2;
                continue;
            }
            out.push(byte);
            i += 1;
        }
        if !out.is_empty() {
            actions.push(Action::Forward(out));
        }
        actions
    }
}

/// Forwards stdin to the server, intercepting prefix sequences, Alt
/// chords, and the session switcher, while passing terminal escape
/// sequences through untouched. Runs for the whole client lifetime: a
/// switch parks this thread (not returns) until [`bridge`] has attached
/// the new session and unparks it, so no stdin bytes are lost or raced
/// between the old and new connections.
fn forward_stdin(
    writer: &Mutex<UnixStream>,
    keymap: &KeyMap,
    end_reason: &Mutex<Option<EndReason>>,
    stdin_thread: &Mutex<Option<Thread>>,
) {
    *stdin_thread.lock().expect("stdin thread lock poisoned") = Some(std::thread::current());
    let mut stdin = std::io::stdin();
    let mut buf = [0u8; 4096];
    let mut scanner = InputScanner::default();
    loop {
        let n = match stdin.read(&mut buf) {
            Ok(0) | Err(_) => return,
            Ok(n) => n,
        };
        let mut switching = false;
        for action in scanner.scan(keymap, &buf[..n]) {
            match action {
                // A dead writer (mid-switch, or the connection just ended)
                // isn't fatal here — only stdin itself closing is.
                Action::Forward(bytes) => {
                    let _ = send_frame(writer, &frame::encode(frame::STDIN, &bytes));
                }
                Action::Command(command) => {
                    if let Ok(payload) = serde_json::to_vec(&command) {
                        let _ = send_frame(writer, &frame::encode(frame::COMMAND, &payload));
                    }
                }
                Action::Detach => {
                    *end_reason.lock().expect("end reason lock poisoned") = Some(EndReason::Detach);
                    shutdown_writer(writer);
                    return;
                }
                Action::SwitchSession => {
                    *end_reason.lock().expect("end reason lock poisoned") = Some(EndReason::Switch);
                    shutdown_writer(writer);
                    switching = true;
                }
                Action::PickAgent => {
                    *end_reason.lock().expect("end reason lock poisoned") =
                        Some(EndReason::PickAgent);
                    shutdown_writer(writer);
                    switching = true;
                }
                // Like the picker, the popup tears the connection down so it
                // can draw full-screen, then the main loop reattaches to the
                // same session — repainting over it.
                Action::ShowUsage => {
                    *end_reason.lock().expect("end reason lock poisoned") =
                        Some(EndReason::ShowUsage);
                    shutdown_writer(writer);
                    switching = true;
                }
            }
            if switching {
                break; // any further actions in this chunk are dropped
            }
        }
        if switching {
            std::thread::park();
        }
    }
}

fn shutdown_writer(writer: &Mutex<UnixStream>) {
    if let Ok(stream) = writer.lock() {
        let _ = stream.shutdown(std::net::Shutdown::Both);
    }
}

/// Forwards terminal resizes to the server on SIGWINCH. Runs for the
/// whole client lifetime; a send failure (e.g. mid-switch, momentarily no
/// live connection) is not fatal — the next resize after reconnecting
/// will succeed.
fn forward_resizes(writer: &Mutex<UnixStream>) {
    let Ok(mut signals) = signal_hook::iterator::Signals::new([signal_hook::consts::SIGWINCH])
    else {
        return;
    };
    for _ in signals.forever() {
        if let Ok((cols, rows)) = crossterm::terminal::size() {
            let _ = send_frame(writer, &frame::encode_resize(cols, rows));
        }
    }
}

fn send_frame(writer: &Mutex<UnixStream>, bytes: &[u8]) -> std::io::Result<()> {
    let mut stream = writer.lock().expect("socket writer lock poisoned");
    stream.write_all(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_keymap_matches_the_wezterm_layout() {
        let keymap = KeyMap::from_bindings(&Bindings::default());
        assert_eq!(keymap.prefix, 0x00);
        assert_eq!(keymap.detach, KeyBinding::Prefixed(b'd'));
        assert_eq!(keymap.session_switcher, KeyBinding::Alt(b's'));
        // Alt chords (wezterm keys.lua).
        assert_eq!(
            keymap.alt_command(b'\\'),
            Some(SessionCommand::SplitVertical)
        );
        assert_eq!(
            keymap.alt_command(b'-'),
            Some(SessionCommand::SplitHorizontal)
        );
        assert_eq!(keymap.alt_command(b'n'), Some(SessionCommand::NewWindow));
        assert_eq!(keymap.alt_command(b'z'), Some(SessionCommand::ZoomToggle));
        assert_eq!(keymap.alt_command(b'q'), Some(SessionCommand::ClosePane));
        assert_eq!(keymap.alt_command(b'Q'), Some(SessionCommand::CloseWindow));
        assert_eq!(
            keymap.alt_command(b'y'),
            Some(SessionCommand::ScrollbackEnter)
        );
        assert_eq!(keymap.alt_command(b'p'), Some(SessionCommand::TogglePopup));
        assert_eq!(
            keymap.alt_command(b'a'),
            Some(SessionCommand::ToggleAgentPopup)
        );
        // alt+u opens the native agent picker client-side (like alt+s), so
        // it is a binding rather than a server command.
        assert_eq!(keymap.alt_command(b'u'), None);
        assert_eq!(keymap.agent_picker, KeyBinding::Alt(b'u'));
        // alt+i is a client-drawn popup too, not a server command.
        assert_eq!(keymap.alt_command(b'i'), None);
        assert_eq!(keymap.usage_popup, KeyBinding::Alt(b'i'));
        assert_eq!(
            keymap.alt_command(b'r'),
            Some(SessionCommand::ToggleHttpPopup)
        );
        assert_eq!(
            keymap.alt_command(b'h'),
            Some(SessionCommand::FocusDirection {
                direction: Direction::Left
            })
        );
        assert_eq!(
            keymap.alt_command(b'L'),
            Some(SessionCommand::ResizeDivider {
                direction: Direction::Right
            })
        );
        assert_eq!(
            keymap.alt_command(b'3'),
            Some(SessionCommand::SelectWindow { index: 3 })
        );
        // Prefix fallbacks still work.
        assert_eq!(
            keymap.prefixed_command(b'n'),
            Some(SessionCommand::NextWindow)
        );
        assert_eq!(
            keymap.prefixed_command(b'o'),
            Some(SessionCommand::FocusNextPane)
        );
        assert_eq!(
            keymap.prefixed_command(b'='),
            Some(SessionCommand::ResizeGrow)
        );
        assert_eq!(
            keymap.prefixed_command(b'3'),
            Some(SessionCommand::SelectWindow { index: 3 })
        );
        // Unbound keys fall through.
        assert_eq!(keymap.alt_command(b'x'), None);
        assert_eq!(keymap.prefixed_command(b'0'), None);
    }

    fn scan(scanner: &mut InputScanner, bytes: &[u8]) -> Vec<Action> {
        scanner.scan(&KeyMap::from_bindings(&Bindings::default()), bytes)
    }

    #[test]
    fn osc_color_reply_does_not_trigger_a_split() {
        // Regression: the terminal's OSC 11 reply ends with ST (ESC \),
        // the same bytes as Alt+\ — it must pass through, not split.
        let mut scanner = InputScanner::default();
        let reply = b"\x1b]11;rgb:1e1e/1e1e/2e2e\x1b\\";
        assert_eq!(
            scan(&mut scanner, reply),
            vec![Action::Forward(reply.to_vec())]
        );
    }

    #[test]
    fn dcs_reply_does_not_trigger_chords() {
        let mut scanner = InputScanner::default();
        let reply = b"\x1bP>|ghostty 1.3.1\x1b\\";
        assert_eq!(
            scan(&mut scanner, reply),
            vec![Action::Forward(reply.to_vec())]
        );
    }

    #[test]
    fn escape_sequences_split_across_reads_stay_verbatim() {
        let mut scanner = InputScanner::default();
        assert_eq!(
            scan(&mut scanner, b"\x1b]11;rgb:aa"),
            vec![Action::Forward(b"\x1b]11;rgb:aa".to_vec())]
        );
        // Still inside the OSC: the terminator must not become a chord.
        assert_eq!(
            scan(&mut scanner, b"aa/bbbb\x1b\\"),
            vec![Action::Forward(b"aa/bbbb\x1b\\".to_vec())]
        );
        // Back in ground state: a real Alt+\ chord works again.
        assert_eq!(
            scan(&mut scanner, b"\x1b\\"),
            vec![Action::Command(SessionCommand::SplitVertical)]
        );
    }

    #[test]
    fn arrow_keys_and_ss3_pass_through() {
        let mut scanner = InputScanner::default();
        assert_eq!(
            scan(&mut scanner, b"\x1b[A\x1bOB"),
            vec![Action::Forward(b"\x1b[A\x1bOB".to_vec())]
        );
    }

    #[test]
    fn alt_chords_still_fire_and_keep_input_order() {
        let mut scanner = InputScanner::default();
        assert_eq!(
            scan(&mut scanner, b"ls\x1bz"),
            vec![
                Action::Forward(b"ls".to_vec()),
                Action::Command(SessionCommand::ZoomToggle),
            ]
        );
    }

    #[test]
    fn lone_trailing_escape_is_flushed() {
        let mut scanner = InputScanner::default();
        assert_eq!(
            scan(&mut scanner, b"\x1b"),
            vec![Action::Forward(b"\x1b".to_vec())]
        );
        // The next read starts fresh — plain text stays plain.
        assert_eq!(
            scan(&mut scanner, b"x"),
            vec![Action::Forward(b"x".to_vec())]
        );
    }

    #[test]
    fn prefix_detach_still_works() {
        let mut scanner = InputScanner::default();
        assert_eq!(scan(&mut scanner, b"\x00d"), vec![Action::Detach]);
    }

    #[test]
    fn alt_s_triggers_session_switch() {
        let mut scanner = InputScanner::default();
        assert_eq!(scan(&mut scanner, b"\x1bs"), vec![Action::SwitchSession]);
    }

    #[test]
    fn alt_i_opens_the_usage_popup_after_flushing_input() {
        let mut scanner = InputScanner::default();
        assert_eq!(scan(&mut scanner, b"\x1bi"), vec![Action::ShowUsage]);
        assert_eq!(
            scan(&mut scanner, b"top\x1bi"),
            vec![Action::Forward(b"top".to_vec()), Action::ShowUsage],
        );
    }

    #[test]
    fn switch_action_flushes_typed_ahead_input_first() {
        let mut scanner = InputScanner::default();
        assert_eq!(
            scan(&mut scanner, b"echo hi\x1bs"),
            vec![Action::Forward(b"echo hi".to_vec()), Action::SwitchSession,]
        );
    }

    #[test]
    fn prefix_session_switcher_also_works() {
        let bindings = Bindings {
            session_switcher: "prefix + s".into(),
            ..Bindings::default()
        };
        let keymap = KeyMap::from_bindings(&bindings);
        let mut scanner = InputScanner::default();
        assert_eq!(scanner.scan(&keymap, b"\x00s"), vec![Action::SwitchSession]);
    }

    #[test]
    fn alt_y_then_pgup_coalesced_enters_scrollback_then_forwards_pgup() {
        let mut scanner = InputScanner::default();
        // alt+y and PgUp arriving as one chunk (fast key presses coalesce):
        // the scrollback toggle must not swallow the PgUp that follows it.
        assert_eq!(
            scan(&mut scanner, b"\x1by\x1b[5~"),
            vec![
                Action::Command(SessionCommand::ScrollbackEnter),
                Action::Forward(b"\x1b[5~".to_vec()),
            ]
        );
    }

    #[test]
    fn alt_y_then_pgup_in_separate_reads() {
        let mut scanner = InputScanner::default();
        assert_eq!(
            scan(&mut scanner, b"\x1by"),
            vec![Action::Command(SessionCommand::ScrollbackEnter)]
        );
        assert_eq!(
            scan(&mut scanner, b"\x1b[5~"),
            vec![Action::Forward(b"\x1b[5~".to_vec())]
        );
    }

    #[test]
    fn alt_angle_brackets_scroll_the_pane() {
        let mut scanner = InputScanner::default();
        assert_eq!(
            scan(&mut scanner, b"\x1b<"),
            vec![Action::Command(SessionCommand::ScrollPaneUp)]
        );
        assert_eq!(
            scan(&mut scanner, b"\x1b>"),
            vec![Action::Command(SessionCommand::ScrollPaneDown)]
        );
    }

    #[test]
    fn user_overrides_replace_defaults() {
        let bindings = Bindings {
            pane_zoom: "prefix + f".into(),
            split_vertical: "prefix + v".into(),
            ..Bindings::default()
        };
        let keymap = KeyMap::from_bindings(&bindings);
        assert_eq!(
            keymap.prefixed_command(b'f'),
            Some(SessionCommand::ZoomToggle)
        );
        assert_eq!(
            keymap.prefixed_command(b'v'),
            Some(SessionCommand::SplitVertical)
        );
        assert_eq!(keymap.alt_command(b'z'), None);
    }
}
