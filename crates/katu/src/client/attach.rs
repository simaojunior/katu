//! Bridges the local terminal to an attached session: raw mode, stdin
//! forwarding with prefix-key commands (detach, splits, windows), SIGWINCH
//! resize forwarding, and rendered output.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::Result;
use katu_core::config::{Bindings, Config};
use katu_core::keys::{self, KeyBinding};
use katu_core::protocol::{frame, Direction, SessionCommand};

/// Fallback prefix (Ctrl+Space) when the configured binding can't be parsed.
const DEFAULT_PREFIX: u8 = 0x00;

struct KeyMap {
    prefix: u8,
    detach: KeyBinding,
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
            bind(&bindings.agent_picker, Alt(b'u'), Cmd::ToggleAgentPicker);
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

pub fn bridge(stream: UnixStream, session_name: &str) -> Result<()> {
    let config = Config::load().unwrap_or_default();
    let keymap = KeyMap::from_bindings(&config.bindings);

    let detached = Arc::new(AtomicBool::new(false));
    let writer = Arc::new(Mutex::new(stream.try_clone()?));
    let mut reader = stream;

    let raw_mode = RawModeGuard::enable()?;

    {
        let writer = Arc::clone(&writer);
        let detached = Arc::clone(&detached);
        std::thread::spawn(move || forward_stdin(&writer, &detached, &keymap));
    }
    {
        let writer = Arc::clone(&writer);
        std::thread::spawn(move || forward_resizes(&writer));
    }

    // Server → stdout until the session ends or we detach.
    let mut stdout = std::io::stdout();
    let mut buf = [0u8; 8192];
    loop {
        match reader.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if stdout.write_all(&buf[..n]).is_err() {
                    break;
                }
                let _ = stdout.flush();
            }
        }
    }

    drop(raw_mode);
    if detached.load(Ordering::SeqCst) {
        println!("\n[katu] detached from '{session_name}'");
    } else {
        println!("\n[katu] session '{session_name}' ended");
    }
    Ok(())
}

/// What the input scanner decided to do with a span of stdin bytes,
/// in order.
#[derive(Debug, PartialEq, Eq)]
enum Action {
    Forward(Vec<u8>),
    Command(SessionCommand),
    Detach,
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

/// Forwards stdin to the server, intercepting prefix sequences and Alt
/// chords while passing terminal escape sequences through untouched.
fn forward_stdin(writer: &Mutex<UnixStream>, detached: &AtomicBool, keymap: &KeyMap) {
    let mut stdin = std::io::stdin();
    let mut buf = [0u8; 4096];
    let mut scanner = InputScanner::default();
    loop {
        let n = match stdin.read(&mut buf) {
            Ok(0) | Err(_) => return,
            Ok(n) => n,
        };
        for action in scanner.scan(keymap, &buf[..n]) {
            let sent = match action {
                Action::Forward(bytes) => send_frame(writer, &frame::encode(frame::STDIN, &bytes)),
                Action::Command(command) => match serde_json::to_vec(&command) {
                    Ok(payload) => send_frame(writer, &frame::encode(frame::COMMAND, &payload)),
                    Err(_) => Ok(()),
                },
                Action::Detach => {
                    detach(writer, detached);
                    return;
                }
            };
            if sent.is_err() {
                return;
            }
        }
    }
}

fn detach(writer: &Mutex<UnixStream>, detached: &AtomicBool) {
    detached.store(true, Ordering::SeqCst);
    let _ = send_frame(writer, &frame::encode(frame::DETACH, &[]));
    if let Ok(stream) = writer.lock() {
        let _ = stream.shutdown(std::net::Shutdown::Both);
    }
}

/// Forwards terminal resizes to the server on SIGWINCH.
fn forward_resizes(writer: &Mutex<UnixStream>) {
    let Ok(mut signals) = signal_hook::iterator::Signals::new([signal_hook::consts::SIGWINCH])
    else {
        return;
    };
    for _ in signals.forever() {
        if let Ok((cols, rows)) = crossterm::terminal::size() {
            if send_frame(writer, &frame::encode_resize(cols, rows)).is_err() {
                return;
            }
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
        assert_eq!(
            keymap.alt_command(b'u'),
            Some(SessionCommand::ToggleAgentPicker)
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
