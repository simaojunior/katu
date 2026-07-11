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

/// Forwards stdin to the server, intercepting prefix sequences and Alt
/// chords. Alt+key arrives as ESC+key in one read; a lone ESC at the end
/// of a read is a real Escape press and is forwarded untouched, so vim
/// stays responsive.
fn forward_stdin(writer: &Mutex<UnixStream>, detached: &AtomicBool, keymap: &KeyMap) {
    let mut stdin = std::io::stdin();
    let mut buf = [0u8; 4096];
    let mut pending_prefix = false;
    loop {
        let n = match stdin.read(&mut buf) {
            Ok(0) | Err(_) => return,
            Ok(n) => n,
        };
        let mut out = Vec::with_capacity(n + 1);
        let mut i = 0;
        while i < n {
            let byte = buf[i];
            if pending_prefix {
                pending_prefix = false;
                if keymap.detach == KeyBinding::Prefixed(byte) {
                    detach(writer, detached);
                    return;
                }
                if let Some(command) = keymap.prefixed_command(byte) {
                    if send_command(writer, &mut out, command).is_err() {
                        return;
                    }
                } else {
                    out.push(keymap.prefix);
                    out.push(byte);
                }
                i += 1;
                continue;
            }
            if byte == keymap.prefix {
                pending_prefix = true;
                i += 1;
                continue;
            }
            if byte == 0x1b && i + 1 < n {
                let next = buf[i + 1];
                if keymap.detach == KeyBinding::Alt(next) {
                    detach(writer, detached);
                    return;
                }
                if let Some(command) = keymap.alt_command(next) {
                    if send_command(writer, &mut out, command).is_err() {
                        return;
                    }
                    i += 2;
                    continue;
                }
            }
            out.push(byte);
            i += 1;
        }
        if !out.is_empty() && send_frame(writer, &frame::encode(frame::STDIN, &out)).is_err() {
            return;
        }
    }
}

/// Flushes typed-ahead input (to keep key order), then sends the command.
fn send_command(
    writer: &Mutex<UnixStream>,
    out: &mut Vec<u8>,
    command: SessionCommand,
) -> std::io::Result<()> {
    let Ok(payload) = serde_json::to_vec(&command) else {
        return Ok(());
    };
    if !out.is_empty() {
        send_frame(writer, &frame::encode(frame::STDIN, out))?;
        out.clear();
    }
    send_frame(writer, &frame::encode(frame::COMMAND, &payload))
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
