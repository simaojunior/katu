//! Bridges the local terminal to an attached session: raw mode, stdin
//! forwarding with prefix-key detach, SIGWINCH resize forwarding, and PTY
//! output rendering.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::Result;
use katu_core::config::Config;
use katu_core::keys;
use katu_core::protocol::frame;

/// Fallback prefix (Ctrl+Space) when the configured binding can't be parsed.
const DEFAULT_PREFIX: u8 = 0x00;

/// Key pressed after the prefix to detach.
const DETACH_KEY: u8 = b'd';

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
    let prefix = keys::parse_prefix(&config.bindings.prefix).unwrap_or(DEFAULT_PREFIX);

    let detached = Arc::new(AtomicBool::new(false));
    let writer = Arc::new(Mutex::new(stream.try_clone()?));
    let mut reader = stream;

    let raw_mode = RawModeGuard::enable()?;

    {
        let writer = Arc::clone(&writer);
        let detached = Arc::clone(&detached);
        std::thread::spawn(move || forward_stdin(&writer, &detached, prefix));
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

/// Forwards stdin to the server, intercepting `prefix` + `d` to detach.
/// The prefix followed by any other key forwards both bytes unchanged.
fn forward_stdin(writer: &Mutex<UnixStream>, detached: &AtomicBool, prefix: u8) {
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
                if byte == DETACH_KEY {
                    detached.store(true, Ordering::SeqCst);
                    let _ = send_frame(writer, &frame::encode(frame::DETACH, &[]));
                    if let Ok(stream) = writer.lock() {
                        let _ = stream.shutdown(std::net::Shutdown::Both);
                    }
                    return;
                }
                out.push(prefix);
                out.push(byte);
            } else if byte == prefix {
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
