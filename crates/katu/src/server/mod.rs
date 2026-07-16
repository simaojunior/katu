//! The resilient background daemon: owns sessions (each an actor task with
//! its own windows and panes), accepts client connections on a Unix socket,
//! and streams rendered session output to attached clients. Exits
//! automatically when the last session ends.

mod copy;
mod layout;
mod persist;
mod render;
mod session;
mod status;

use std::collections::HashMap;
use std::fs::OpenOptions;
use std::os::unix::fs::OpenOptionsExt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use anyhow::{bail, Context, Result};
use katu_core::config::Config;
use katu_core::protocol::{frame, Request, Response, SessionCommand};
use katu_core::session::SessionInfo;
use katu_core::{paths, DEFAULT_SESSION_NAME};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::Notify;
use tokio::sync::{broadcast, mpsc};
use tracing::{error, info, warn};

use session::SessionHandle;

struct State {
    config: RwLock<Config>,
    sessions: Mutex<HashMap<String, SessionHandle>>,
    shutdown: Notify,
    exit_tx: mpsc::UnboundedSender<(String, u64)>,
    next_session_id: AtomicU64,
}

impl State {
    /// A cheap clone of the live config; used instead of holding the lock
    /// across a session-creation call.
    fn config(&self) -> Config {
        self.config.read().expect("config lock poisoned").clone()
    }
}

pub fn run() -> Result<()> {
    init_logging()?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("failed to start async runtime")?;
    runtime.block_on(serve())
}

fn init_logging() -> Result<()> {
    paths::create_private_dir(&paths::data_dir())?;
    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(paths::server_log_path())
        .context("failed to open server log")?;
    let filter = tracing_subscriber::EnvFilter::try_from_env("KATU_LOG")
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(Mutex::new(file))
        .with_ansi(false)
        .init();
    Ok(())
}

async fn serve() -> Result<()> {
    let config = Config::load().unwrap_or_else(|err| {
        warn!(%err, "invalid config; falling back to defaults");
        Config::default()
    });
    paths::create_private_dir(&paths::runtime_dir()).context("failed to create runtime dir")?;
    paths::create_private_dir(&config.ai_context_dir())
        .context("failed to create AI context dir")?;

    let socket = paths::socket_path();
    if std::os::unix::net::UnixStream::connect(&socket).is_ok() {
        bail!("another katu server is already running");
    }
    let _ = std::fs::remove_file(&socket); // stale socket from a dead server
    let listener = UnixListener::bind(&socket)
        .with_context(|| format!("failed to bind {}", socket.display()))?;
    paths::restrict_to_owner(&socket)?;

    let (exit_tx, mut exit_rx) = mpsc::unbounded_channel();
    let state = Arc::new(State {
        config: RwLock::new(config),
        sessions: Mutex::new(HashMap::new()),
        shutdown: Notify::new(),
        exit_tx,
        next_session_id: AtomicU64::new(1),
    });
    // Feeds the status line's per-window AI agent markers. Watches whatever
    // [ai] command was configured at startup; a later `katu reload` updates
    // sessions' own command but not this watcher's target (see `agents.rs`).
    crate::agents::spawn_watcher(&state.config().ai.command);
    info!(socket = %socket.display(), "katu server listening");

    let mut sigterm = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    loop {
        tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) => {
                    let state = Arc::clone(&state);
                    tokio::spawn(async move {
                        if let Err(err) = handle_connection(state, stream).await {
                            warn!(%err, "connection error");
                        }
                    });
                }
                Err(err) => error!(%err, "accept failed"),
            },
            exited = exit_rx.recv() => {
                if let Some((name, id)) = exited {
                    let mut sessions = state.sessions.lock().expect("sessions lock poisoned");
                    // Only forget the session if it is the same incarnation;
                    // the name may have been reused already.
                    if sessions.get(&name).is_some_and(|h| h.shared.id == id) {
                        sessions.remove(&name);
                        info!(%name, "session removed");
                    }
                    if sessions.is_empty() {
                        info!("last session ended; shutting down");
                        break;
                    }
                }
            },
            _ = state.shutdown.notified() => break,
            _ = sigterm.recv() => {
                info!("received SIGTERM");
                break;
            },
        }
    }

    let sessions: Vec<_> = {
        let mut map = state.sessions.lock().expect("sessions lock poisoned");
        map.drain().map(|(_, handle)| handle).collect()
    };
    let mut snapshots = Vec::with_capacity(sessions.len());
    for handle in &sessions {
        // Snapshot before kill: the request/reply round-trips through the
        // actor's FIFO message queue, so it's always answered before the
        // Kill sent right after.
        if let Some(snapshot) = handle.snapshot().await {
            snapshots.push(snapshot);
        }
        handle.kill();
    }
    if let Err(err) = persist::save(&persist::path(), snapshots) {
        warn!(%err, "failed to save session snapshot");
    }
    let _ = std::fs::remove_file(&socket);
    info!("katu server stopped");
    Ok(())
}

async fn handle_connection(state: Arc<State>, stream: UnixStream) -> Result<()> {
    let (read_half, mut writer) = stream.into_split();
    let mut reader = BufReader::new(read_half);
    let mut line = String::new();
    reader.read_line(&mut line).await?;
    let request: Request = match serde_json::from_str(line.trim()) {
        Ok(request) => request,
        Err(err) => {
            let message = format!("bad request: {err}");
            respond(&mut writer, &Response::Error { message }).await?;
            return Ok(());
        }
    };

    match request {
        Request::List => {
            let sessions = list_sessions(&state);
            respond(&mut writer, &Response::Sessions { sessions }).await
        }
        Request::StopAll => {
            respond(
                &mut writer,
                &Response::Ok {
                    message: "katu server stopping; all sessions killed".into(),
                },
            )
            .await?;
            state.shutdown.notify_one();
            Ok(())
        }
        Request::Stop { name } => {
            let response = stop_session(&state, name);
            respond(&mut writer, &response).await
        }
        Request::Capture { name, pane } => {
            let response = capture_session(&state, &name, pane).await;
            respond(&mut writer, &response).await
        }
        Request::CapturePane {
            name,
            window,
            pane,
        } => {
            let response = capture_pane_at(&state, &name, window, pane).await;
            respond(&mut writer, &response).await
        }
        Request::Reload => {
            let response = reload_config(&state);
            respond(&mut writer, &response).await
        }
        Request::Resurrect { cols, rows } => {
            let response = resurrect_sessions(&state, cols, rows).await;
            respond(&mut writer, &response).await
        }
        Request::Panes => {
            let handles: Vec<SessionHandle> = {
                let mut sessions = state.sessions.lock().expect("sessions lock poisoned");
                purge_dead(&mut sessions);
                sessions.values().cloned().collect()
            };
            let mut panes = Vec::new();
            for handle in handles {
                for (window, pane, pid) in handle.panes().await {
                    panes.push(katu_core::protocol::PaneRef {
                        session: handle.shared.name.clone(),
                        window,
                        pane,
                        pid,
                    });
                }
            }
            respond(&mut writer, &Response::Panes { panes }).await
        }
        Request::Command { name, command } => {
            let handle = lookup(&state, &name);
            let response = match handle {
                Some(handle) => {
                    handle.command(command);
                    Response::Ok {
                        message: String::new(),
                    }
                }
                None => Response::Error {
                    message: format!("no session named '{name}'"),
                },
            };
            respond(&mut writer, &response).await
        }
        Request::Start {
            name,
            cwd,
            cols,
            rows,
            detached,
            agent,
        } => {
            if lookup(&state, &name).is_some() {
                let message = format!("session '{name}' already exists; use `katu join {name}`");
                respond(&mut writer, &Response::Error { message }).await?;
                return Ok(());
            }
            let handle = match create_session(&state, &name, &cwd, cols, rows, agent) {
                Ok(handle) => handle,
                Err(err) => {
                    let message = format!("failed to start session '{name}': {err:#}");
                    respond(&mut writer, &Response::Error { message }).await?;
                    return Ok(());
                }
            };
            if detached {
                let message = format!("session '{name}' created (join with `katu join {name}`)");
                respond(&mut writer, &Response::Ok { message }).await
            } else {
                attach_session(handle, true, reader, writer, cols, rows).await
            }
        }
        Request::Attach {
            name,
            cwd,
            cols,
            rows,
        } => {
            let existing = {
                let mut sessions = state.sessions.lock().expect("sessions lock poisoned");
                purge_dead(&mut sessions);
                match &name {
                    Some(name) => sessions.get(name).cloned(),
                    // Smart default: most recently used session (PRD §4.2).
                    None => sessions
                        .values()
                        .max_by_key(|handle| handle.last_activity_unix())
                        .cloned(),
                }
            };
            let (handle, created) = match (existing, name) {
                (Some(handle), _) => (handle, false),
                (None, Some(name)) => {
                    let message =
                        format!("no session named '{name}'; start one with `katu start {name}`");
                    respond(&mut writer, &Response::Error { message }).await?;
                    return Ok(());
                }
                (None, None) => {
                    match create_session(&state, DEFAULT_SESSION_NAME, &cwd, cols, rows, false) {
                        Ok(handle) => (handle, true),
                        Err(err) => {
                            let message = format!("failed to create default session: {err:#}");
                            respond(&mut writer, &Response::Error { message }).await?;
                            return Ok(());
                        }
                    }
                }
            };
            attach_session(handle, created, reader, writer, cols, rows).await
        }
    }
}

fn lookup(state: &Arc<State>, name: &str) -> Option<SessionHandle> {
    let mut sessions = state.sessions.lock().expect("sessions lock poisoned");
    purge_dead(&mut sessions);
    sessions.get(name).cloned()
}

/// Drops handles whose actor task is gone. Normal removal happens through
/// exit events; this is a safety net so a crashed session can never leave
/// a ghost entry behind.
fn purge_dead(sessions: &mut HashMap<String, SessionHandle>) {
    sessions.retain(|name, handle| {
        let alive = handle.is_alive();
        if !alive {
            warn!(%name, "dropping dead session handle");
        }
        alive
    });
}

/// Re-reads `katu.toml` and applies it to the running server. A malformed
/// file is rejected outright, leaving the previous config (and every
/// running session) untouched — a bad edit can't take down a session.
/// Already-running sessions get their status bar, theme, and AI command
/// updated in place; keybindings are read by the client on next attach.
fn reload_config(state: &Arc<State>) -> Response {
    let new_config = match Config::load() {
        Ok(config) => config,
        Err(err) => {
            return Response::Error {
                message: format!("config not reloaded: {err}"),
            }
        }
    };
    let status_bar = new_config.ui.status_bar;
    let theme = status::StatusTheme::resolve(&new_config.ui.theme, &new_config.themes);
    let ai_command = new_config.ai.command.clone();
    let notify = new_config.ai.notify;
    *state.config.write().expect("config lock poisoned") = new_config;

    let handles: Vec<SessionHandle> = {
        let mut sessions = state.sessions.lock().expect("sessions lock poisoned");
        purge_dead(&mut sessions);
        sessions.values().cloned().collect()
    };
    for handle in &handles {
        handle.reload(status_bar, theme.clone(), ai_command.clone(), notify);
    }
    info!(sessions = handles.len(), "config reloaded");
    Response::Ok {
        message: format!("config reloaded ({} session(s) updated)", handles.len()),
    }
}

/// Recreates every session saved at the last clean shutdown. Sessions
/// already running under the same name are left untouched and reported
/// separately, so re-running `katu resurrect` is always safe.
async fn resurrect_sessions(state: &Arc<State>, cols: u16, rows: u16) -> Response {
    let snapshot = persist::load(&persist::path());
    if snapshot.sessions.is_empty() {
        return Response::Ok {
            message: "no saved sessions to resurrect".to_string(),
        };
    }
    let config = state.config();
    let mut restored = Vec::new();
    let mut skipped = Vec::new();
    for session_snapshot in snapshot.sessions {
        let name = session_snapshot.name.clone();
        if lookup(state, &name).is_some() {
            skipped.push(name);
            continue;
        }
        let id = state.next_session_id.fetch_add(1, Ordering::SeqCst);
        match session::restore(
            id,
            session_snapshot,
            cols,
            rows,
            &config.ai_context_dir(),
            config.ui.status_bar,
            status::StatusTheme::resolve(&config.ui.theme, &config.themes),
            config.ai.command.clone(),
            config.ai.notify,
            &config.ai.resume_flag,
            state.exit_tx.clone(),
        ) {
            Ok(handle) => {
                state
                    .sessions
                    .lock()
                    .expect("sessions lock poisoned")
                    .insert(name.clone(), handle);
                restored.push(name);
            }
            Err(err) => warn!(%name, %err, "failed to restore session"),
        }
    }
    info!(restored = restored.len(), skipped = skipped.len(), "sessions resurrected");
    let mut message = format!("resurrected {} session(s)", restored.len());
    if !skipped.is_empty() {
        message.push_str(&format!(
            "; {} already running: {}",
            skipped.len(),
            skipped.join(", ")
        ));
    }
    Response::Ok { message }
}

fn create_session(
    state: &Arc<State>,
    name: &str,
    cwd: &str,
    cols: u16,
    rows: u16,
    agent: bool,
) -> Result<SessionHandle> {
    katu_core::validate_session_name(name)?;
    let id = state.next_session_id.fetch_add(1, Ordering::SeqCst);
    let config = state.config();
    let handle = session::spawn(
        id,
        name,
        cwd,
        cols,
        rows,
        &config.ai_context_dir(),
        config.ui.status_bar,
        status::StatusTheme::resolve(&config.ui.theme, &config.themes),
        config.ai.command,
        agent,
        config.ai.notify,
        state.exit_tx.clone(),
    )?;
    state
        .sessions
        .lock()
        .expect("sessions lock poisoned")
        .insert(name.to_string(), handle.clone());
    info!(%name, "session created");
    Ok(handle)
}

fn stop_session(state: &Arc<State>, name: Option<String>) -> Response {
    let target = {
        let sessions = state.sessions.lock().expect("sessions lock poisoned");
        match name {
            Some(name) => sessions
                .get(&name)
                .cloned()
                .ok_or(format!("no session named '{name}'")),
            None => match sessions.len() {
                0 => Err("no sessions are running".to_string()),
                1 => Ok(sessions.values().next().cloned().expect("len checked")),
                _ => {
                    let mut names: Vec<_> = sessions.keys().cloned().collect();
                    names.sort();
                    Err(format!(
                        "multiple sessions are running; pick one of: {}",
                        names.join(", ")
                    ))
                }
            },
        }
    };
    match target {
        Ok(handle) => {
            handle.kill();
            state
                .sessions
                .lock()
                .expect("sessions lock poisoned")
                .remove(&handle.shared.name);
            info!(name = %handle.shared.name, "session stopped");
            Response::Ok {
                message: format!("session '{}' stopped", handle.shared.name),
            }
        }
        Err(message) => Response::Error { message },
    }
}

async fn capture_session(state: &Arc<State>, name: &str, pane: u32) -> Response {
    let Some(handle) = lookup(state, name) else {
        return Response::Error {
            message: format!("no session named '{name}'"),
        };
    };
    match handle.capture(pane).await {
        Ok(content) => Response::Capture { content },
        Err(message) => Response::Error { message },
    }
}

async fn capture_pane_at(state: &Arc<State>, name: &str, window: u32, pane: u32) -> Response {
    let Some(handle) = lookup(state, name) else {
        return Response::Error {
            message: format!("no session named '{name}'"),
        };
    };
    match handle.capture_at(window, pane).await {
        Ok(content) => Response::Capture { content },
        Err(message) => Response::Error { message },
    }
}

fn list_sessions(state: &Arc<State>) -> Vec<SessionInfo> {
    let mut sessions: Vec<_> = {
        let mut sessions = state.sessions.lock().expect("sessions lock poisoned");
        purge_dead(&mut sessions);
        sessions.values().map(|handle| handle.info()).collect()
    };
    sessions.sort_by_key(|session| std::cmp::Reverse(session.last_activity_unix));
    sessions
}

/// Streams a session to one client: rendered output goes out, stdin/resize/
/// command/detach frames come back in.
async fn attach_session(
    handle: SessionHandle,
    created: bool,
    reader: BufReader<OwnedReadHalf>,
    mut writer: OwnedWriteHalf,
    cols: u16,
    rows: u16,
) -> Result<()> {
    let Some((mut output_rx, backlog)) = handle.attach(cols, rows).await else {
        let message = format!("session '{}' has already ended", handle.shared.name);
        respond(&mut writer, &Response::Error { message }).await?;
        return Ok(());
    };
    handle.client_attached();
    let result = async {
        respond(
            &mut writer,
            &Response::Attached {
                name: handle.shared.name.clone(),
                created,
            },
        )
        .await?;
        // The backlog is a full repaint of the session's current screen.
        writer.write_all(&backlog).await?;

        // Frames are read in a dedicated task because partial frame reads
        // are not cancellation-safe inside select!.
        let (frame_tx, mut frame_rx) = mpsc::channel::<(u8, Vec<u8>)>(64);
        let mut reader = reader;
        tokio::spawn(async move {
            // Ends on client disconnect (EOF/error) or when the attach
            // loop below drops the receiver.
            while let Ok(Some(frame)) = read_frame(&mut reader).await {
                if frame_tx.send(frame).await.is_err() {
                    break;
                }
            }
        });

        loop {
            tokio::select! {
                chunk = output_rx.recv() => match chunk {
                    Ok(bytes) => writer.write_all(&bytes).await?,
                    // A slow client skips output rather than stalling the session.
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                },
                received = frame_rx.recv() => match received {
                    None | Some((frame::DETACH, _)) => break,
                    Some((frame::STDIN, payload)) => handle.input(payload),
                    Some((frame::RESIZE, payload)) => {
                        if let Some((cols, rows)) = frame::decode_resize(&payload) {
                            handle.resize(cols, rows);
                        }
                    }
                    Some((frame::COMMAND, payload)) => {
                        match serde_json::from_slice::<SessionCommand>(&payload) {
                            Ok(command) => handle.command(command),
                            Err(err) => {
                                warn!(%err, "bad command frame; dropping client");
                                break;
                            }
                        }
                    }
                    Some((kind, _)) => {
                        warn!(kind, "unknown frame kind; dropping client");
                        break;
                    }
                },
            }
        }
        Ok(())
    }
    .await;
    handle.client_detached();
    result
}

/// Reads one `[kind][len: u32 BE][payload]` frame; `None` on clean EOF.
async fn read_frame<R: AsyncRead + Unpin>(reader: &mut R) -> Result<Option<(u8, Vec<u8>)>> {
    let mut kind = [0u8; 1];
    match reader.read_exact(&mut kind).await {
        Ok(_) => {}
        Err(err) if err.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(err) => return Err(err.into()),
    }
    let mut len = [0u8; 4];
    reader.read_exact(&mut len).await?;
    let len = u32::from_be_bytes(len);
    if len > frame::MAX_PAYLOAD {
        bail!("frame payload too large: {len} bytes");
    }
    let mut payload = vec![0u8; len as usize];
    reader.read_exact(&mut payload).await?;
    Ok(Some((kind[0], payload)))
}

async fn respond(writer: &mut OwnedWriteHalf, response: &Response) -> Result<()> {
    let mut line = serde_json::to_vec(response)?;
    line.push(b'\n');
    writer.write_all(&line).await?;
    Ok(())
}
