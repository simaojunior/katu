//! A single session: a shell running in a PTY, its scrollback, and the
//! channels bridging it to attached clients.

use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use katu_core::session::SessionInfo;
use katu_core::{timefmt, ENV_AI_CONTEXT, ENV_SESSION};
use portable_pty::{native_pty_system, ChildKiller, CommandBuilder, MasterPty, PtySize};
use tokio::sync::{broadcast, mpsc};
use tracing::debug;

/// Retained scrollback per session. Kept modest to honor the low-memory
/// goal (PRD §5.3); trimming may cut an escape sequence at the very start
/// of a replay, which the next full repaint corrects.
const SCROLLBACK_LIMIT: usize = 256 * 1024;

/// Buffered output chunks per attached client before it starts skipping.
const OUTPUT_CHANNEL_CAPACITY: usize = 256;

/// Scrollback and the broadcast sender live under one lock so subscribing
/// (snapshot + subscribe) is atomic with respect to the PTY reader thread.
struct Output {
    scrollback: Vec<u8>,
    /// Dropped (set to `None`) when the PTY reaches EOF, which closes every
    /// subscriber's receiver and ends their attach loops.
    tx: Option<broadcast::Sender<Vec<u8>>>,
}

pub struct Session {
    pub name: String,
    pub created_unix: u64,
    pub ai_context_path: PathBuf,
    last_activity_unix: AtomicU64,
    attached_clients: AtomicU32,
    output: Arc<Mutex<Output>>,
    input_tx: std::sync::mpsc::Sender<Vec<u8>>,
    master: Mutex<Box<dyn MasterPty + Send>>,
    killer: Mutex<Box<dyn ChildKiller + Send + Sync>>,
}

impl Session {
    /// Spawns the user's shell in a fresh PTY with the session's AI context
    /// exposed through `KATU_AI_CONTEXT` (PRD §4.3).
    pub fn spawn(
        name: &str,
        cwd: &str,
        cols: u16,
        rows: u16,
        ai_context_dir: &Path,
        exit_tx: mpsc::UnboundedSender<String>,
    ) -> Result<Arc<Self>> {
        let pty = native_pty_system();
        let pair = pty
            .openpty(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .context("failed to open pty")?;

        let ai_context_path = ai_context_dir.join(format!("{name}.json"));
        ensure_private_file(&ai_context_path)?;

        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".to_string());
        let mut cmd = CommandBuilder::new(&shell);
        if Path::new(cwd).is_dir() {
            cmd.cwd(cwd);
        }
        cmd.env(ENV_SESSION, name);
        cmd.env(ENV_AI_CONTEXT, &ai_context_path);

        let mut child = pair
            .slave
            .spawn_command(cmd)
            .with_context(|| format!("failed to spawn {shell}"))?;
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

        let (output_tx, _) = broadcast::channel(OUTPUT_CHANNEL_CAPACITY);
        let output = Arc::new(Mutex::new(Output {
            scrollback: Vec::new(),
            tx: Some(output_tx),
        }));

        // PTY output → scrollback + attached clients.
        {
            let output = Arc::clone(&output);
            let name = name.to_string();
            std::thread::spawn(move || {
                let mut buf = [0u8; 8192];
                loop {
                    match pty_reader.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            let mut out = output.lock().expect("output lock poisoned");
                            out.scrollback.extend_from_slice(&buf[..n]);
                            if out.scrollback.len() > SCROLLBACK_LIMIT {
                                let excess = out.scrollback.len() - SCROLLBACK_LIMIT;
                                out.scrollback.drain(..excess);
                            }
                            if let Some(tx) = &out.tx {
                                let _ = tx.send(buf[..n].to_vec());
                            }
                        }
                    }
                }
                output.lock().expect("output lock poisoned").tx = None;
                debug!(%name, "pty reader finished");
            });
        }

        // Client input → PTY.
        let (input_tx, input_rx) = std::sync::mpsc::channel::<Vec<u8>>();
        std::thread::spawn(move || {
            while let Ok(bytes) = input_rx.recv() {
                if pty_writer.write_all(&bytes).is_err() {
                    break;
                }
                let _ = pty_writer.flush();
            }
        });

        // Reap the shell and tell the server the session is gone.
        {
            let name = name.to_string();
            std::thread::spawn(move || {
                let _ = child.wait();
                let _ = exit_tx.send(name);
            });
        }

        let now = timefmt::now_unix();
        Ok(Arc::new(Self {
            name: name.to_string(),
            created_unix: now,
            ai_context_path,
            last_activity_unix: AtomicU64::new(now),
            attached_clients: AtomicU32::new(0),
            output,
            input_tx,
            master: Mutex::new(pair.master),
            killer: Mutex::new(killer),
        }))
    }

    /// Returns a live output receiver plus the scrollback accumulated so
    /// far, or `None` when the session has already ended.
    pub fn subscribe(&self) -> Option<(broadcast::Receiver<Vec<u8>>, Vec<u8>)> {
        let output = self.output.lock().expect("output lock poisoned");
        let rx = output.tx.as_ref()?.subscribe();
        Some((rx, output.scrollback.clone()))
    }

    pub fn capture(&self) -> String {
        let output = self.output.lock().expect("output lock poisoned");
        String::from_utf8_lossy(&output.scrollback).into_owned()
    }

    pub fn write_input(&self, bytes: Vec<u8>) {
        self.touch();
        let _ = self.input_tx.send(bytes);
    }

    pub fn resize(&self, cols: u16, rows: u16) {
        let master = self.master.lock().expect("master lock poisoned");
        let _ = master.resize(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        });
    }

    pub fn kill(&self) {
        let _ = self.killer.lock().expect("killer lock poisoned").kill();
    }

    pub fn client_attached(&self) {
        self.attached_clients.fetch_add(1, Ordering::SeqCst);
        self.touch();
    }

    pub fn client_detached(&self) {
        self.attached_clients.fetch_sub(1, Ordering::SeqCst);
        self.touch();
    }

    pub fn last_activity_unix(&self) -> u64 {
        self.last_activity_unix.load(Ordering::SeqCst)
    }

    pub fn info(&self) -> SessionInfo {
        SessionInfo {
            name: self.name.clone(),
            windows: 1,
            attached_clients: self.attached_clients.load(Ordering::SeqCst),
            created_unix: self.created_unix,
            last_activity_unix: self.last_activity_unix(),
            ai_context_active: std::fs::metadata(&self.ai_context_path)
                .map(|meta| meta.len() > 0)
                .unwrap_or(false),
        }
    }

    fn touch(&self) {
        self.last_activity_unix
            .store(timefmt::now_unix(), Ordering::SeqCst);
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
