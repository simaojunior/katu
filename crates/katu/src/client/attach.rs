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
use katu_core::keys;
use katu_core::protocol::{frame, SessionCommand};

/// Fallback prefix (Ctrl+Space) when the configured binding can't be parsed.
const DEFAULT_PREFIX: u8 = 0x00;

struct KeyMap {
    prefix: u8,
    detach: u8,
    commands: HashMap<u8, SessionCommand>,
}

impl KeyMap {
    fn from_bindings(bindings: &Bindings) -> Self {
        let mut commands = HashMap::new();
        let mut bind = |binding: &str, fallback: u8, command: SessionCommand| {
            commands.insert(keys::binding_key(binding).unwrap_or(fallback), command);
        };
        bind(
            &bindings.split_vertical,
            b'v',
            SessionCommand::SplitVertical,
        );
        bind(
            &bindings.split_horizontal,
            b'h',
            SessionCommand::SplitHorizontal,
        );
        bind(&bindings.window_new, b'c', SessionCommand::NewWindow);
        bind(&bindings.window_next, b'n', SessionCommand::NextWindow);
        bind(&bindings.window_prev, b'p', SessionCommand::PrevWindow);
        bind(
            &bindings.pane_focus_next,
            b'o',
            SessionCommand::FocusNextPane,
        );
        bind(&bindings.pane_zoom, b'z', SessionCommand::ZoomToggle);
        bind(&bindings.pane_grow, b'=', SessionCommand::ResizeGrow);
        bind(&bindings.pane_shrink, b'-', SessionCommand::ResizeShrink);
        bind(&bindings.scrollback, b'[', SessionCommand::ScrollbackEnter);
        Self {
            prefix: keys::parse_prefix(&bindings.prefix).unwrap_or(DEFAULT_PREFIX),
            detach: keys::binding_key(&bindings.detach).unwrap_or(b'd'),
            commands,
        }
    }

    /// Resolves the key pressed after the prefix. Window tabs are always
    /// reachable as `prefix + 1..9`.
    fn command_for(&self, key: u8) -> Option<SessionCommand> {
        if key.is_ascii_digit() && key != b'0' {
            return Some(SessionCommand::SelectWindow {
                index: (key - b'0') as u32,
            });
        }
        self.commands.get(&key).copied()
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

/// Forwards stdin to the server, intercepting prefix-key sequences. The
/// prefix followed by an unbound key forwards both bytes unchanged.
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
        for &byte in &buf[..n] {
            if pending_prefix {
                pending_prefix = false;
                if byte == keymap.detach {
                    detached.store(true, Ordering::SeqCst);
                    let _ = send_frame(writer, &frame::encode(frame::DETACH, &[]));
                    if let Ok(stream) = writer.lock() {
                        let _ = stream.shutdown(std::net::Shutdown::Both);
                    }
                    return;
                }
                if let Some(command) = keymap.command_for(byte) {
                    if let Ok(payload) = serde_json::to_vec(&command) {
                        // Flush typed-ahead input first to keep key order.
                        if !out.is_empty() {
                            if send_frame(writer, &frame::encode(frame::STDIN, &out)).is_err() {
                                return;
                            }
                            out.clear();
                        }
                        if send_frame(writer, &frame::encode(frame::COMMAND, &payload)).is_err() {
                            return;
                        }
                    }
                } else {
                    out.push(keymap.prefix);
                    out.push(byte);
                }
            } else if byte == keymap.prefix {
                pending_prefix = true;
            } else {
                out.push(byte);
            }
        }
        if !out.is_empty() && send_frame(writer, &frame::encode(frame::STDIN, &out)).is_err() {
            return;
        }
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
    fn default_keymap_covers_all_commands() {
        let keymap = KeyMap::from_bindings(&Bindings::default());
        assert_eq!(keymap.prefix, 0x00);
        assert_eq!(keymap.detach, b'd');
        assert_eq!(
            keymap.command_for(b'v'),
            Some(SessionCommand::SplitVertical)
        );
        assert_eq!(
            keymap.command_for(b'h'),
            Some(SessionCommand::SplitHorizontal)
        );
        assert_eq!(keymap.command_for(b'c'), Some(SessionCommand::NewWindow));
        assert_eq!(keymap.command_for(b'n'), Some(SessionCommand::NextWindow));
        assert_eq!(keymap.command_for(b'p'), Some(SessionCommand::PrevWindow));
        assert_eq!(
            keymap.command_for(b'o'),
            Some(SessionCommand::FocusNextPane)
        );
        assert_eq!(
            keymap.command_for(b'3'),
            Some(SessionCommand::SelectWindow { index: 3 })
        );
        assert_eq!(keymap.command_for(b'z'), Some(SessionCommand::ZoomToggle));
        assert_eq!(keymap.command_for(b'='), Some(SessionCommand::ResizeGrow));
        assert_eq!(keymap.command_for(b'-'), Some(SessionCommand::ResizeShrink));
        assert_eq!(
            keymap.command_for(b'['),
            Some(SessionCommand::ScrollbackEnter)
        );
        assert_eq!(keymap.command_for(b'x'), None);
        assert_eq!(keymap.command_for(b'0'), None);
    }
}
