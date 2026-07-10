//! The resilient background daemon: owns PTY sessions, accepts client
//! connections on a Unix socket, and streams session output to attached
//! clients. Exits automatically when the last session ends.

mod session;

use std::collections::HashMap;
use std::fs::OpenOptions;
use std::os::unix::fs::OpenOptionsExt;
use std::sync::{Arc, Mutex};

use anyhow::{bail, Context, Result};
use katu_core::config::Config;
use katu_core::protocol::{frame, Request, Response};
use katu_core::session::SessionInfo;
use katu_core::{paths, DEFAULT_SESSION_NAME};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{broadcast, mpsc, Notify};
use tracing::{error, info, warn};

use session::Session;

struct State {
    config: Config,
    sessions: Mutex<HashMap<String, Arc<Session>>>,
    shutdown: Notify,
    exit_tx: mpsc::UnboundedSender<String>,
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
        config,
        sessions: Mutex::new(HashMap::new()),
        shutdown: Notify::new(),
        exit_tx,
    });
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
                if let Some(name) = exited {
                    info!(%name, "session exited");
                    let mut sessions = state.sessions.lock().expect("sessions lock poisoned");
                    sessions.remove(&name);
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
        map.drain().map(|(_, session)| session).collect()
    };
    for session in &sessions {
        session.kill();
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
            let response = capture_session(&state, &name, pane);
            respond(&mut writer, &response).await
        }
        Request::Start {
            name,
            cwd,
            cols,
            rows,
            detached,
        } => {
            if state
                .sessions
                .lock()
                .expect("sessions lock poisoned")
                .contains_key(&name)
            {
                let message = format!("session '{name}' already exists; use `katu join {name}`");
                respond(&mut writer, &Response::Error { message }).await?;
                return Ok(());
            }
            let session = match create_session(&state, &name, &cwd, cols, rows) {
                Ok(session) => session,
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
                attach_session(session, true, reader, writer, cols, rows).await
            }
        }
        Request::Attach {
            name,
            cwd,
            cols,
            rows,
        } => {
            let existing = {
                let sessions = state.sessions.lock().expect("sessions lock poisoned");
                match &name {
                    Some(name) => sessions.get(name).cloned(),
                    // Smart default: most recently used session (PRD §4.2).
                    None => sessions
                        .values()
                        .max_by_key(|s| s.last_activity_unix())
                        .cloned(),
                }
            };
            let (session, created) = match (existing, name) {
                (Some(session), _) => (session, false),
                (None, Some(name)) => {
                    let message =
                        format!("no session named '{name}'; start one with `katu start {name}`");
                    respond(&mut writer, &Response::Error { message }).await?;
                    return Ok(());
                }
                (None, None) => {
                    match create_session(&state, DEFAULT_SESSION_NAME, &cwd, cols, rows) {
                        Ok(session) => (session, true),
                        Err(err) => {
                            let message = format!("failed to create default session: {err:#}");
                            respond(&mut writer, &Response::Error { message }).await?;
                            return Ok(());
                        }
                    }
                }
            };
            attach_session(session, created, reader, writer, cols, rows).await
        }
    }
}

fn create_session(
    state: &Arc<State>,
    name: &str,
    cwd: &str,
    cols: u16,
    rows: u16,
) -> Result<Arc<Session>> {
    katu_core::validate_session_name(name)?;
    let session = Session::spawn(
        name,
        cwd,
        cols,
        rows,
        &state.config.ai_context_dir(),
        state.exit_tx.clone(),
    )?;
    state
        .sessions
        .lock()
        .expect("sessions lock poisoned")
        .insert(name.to_string(), Arc::clone(&session));
    info!(%name, "session created");
    Ok(session)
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
        Ok(session) => {
            session.kill();
            state
                .sessions
                .lock()
                .expect("sessions lock poisoned")
                .remove(&session.name);
            info!(name = %session.name, "session stopped");
            Response::Ok {
                message: format!("session '{}' stopped", session.name),
            }
        }
        Err(message) => Response::Error { message },
    }
}

fn capture_session(state: &Arc<State>, name: &str, pane: u32) -> Response {
    if pane != 1 {
        return Response::Error {
            message: "only pane 1 exists (splits are planned for v0.2)".into(),
        };
    }
    let session = state
        .sessions
        .lock()
        .expect("sessions lock poisoned")
        .get(name)
        .cloned();
    match session {
        Some(session) => Response::Capture {
            content: session.capture(),
        },
        None => Response::Error {
            message: format!("no session named '{name}'"),
        },
    }
}

fn list_sessions(state: &Arc<State>) -> Vec<SessionInfo> {
    let mut sessions: Vec<_> = state
        .sessions
        .lock()
        .expect("sessions lock poisoned")
        .values()
        .map(|session| session.info())
        .collect();
    sessions.sort_by_key(|session| std::cmp::Reverse(session.last_activity_unix));
    sessions
}

/// Streams a session to one client: PTY output goes out raw, stdin/resize/
/// detach frames come back in.
async fn attach_session(
    session: Arc<Session>,
    created: bool,
    reader: BufReader<OwnedReadHalf>,
    mut writer: OwnedWriteHalf,
    cols: u16,
    rows: u16,
) -> Result<()> {
    session.resize(cols, rows);
    let (mut output_rx, backlog) = match session.subscribe() {
        Some(subscription) => subscription,
        None => {
            let message = format!("session '{}' has already ended", session.name);
            respond(&mut writer, &Response::Error { message }).await?;
            return Ok(());
        }
    };
    session.client_attached();
    let result = async {
        respond(
            &mut writer,
            &Response::Attached {
                name: session.name.clone(),
                created,
            },
        )
        .await?;
        // Replay scrollback so the client repaints the session's screen.
        if !backlog.is_empty() {
            writer.write_all(&backlog).await?;
        }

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
                    Some((frame::STDIN, payload)) => session.write_input(payload),
                    Some((frame::RESIZE, payload)) => {
                        if let Some((cols, rows)) = frame::decode_resize(&payload) {
                            session.resize(cols, rows);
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
    session.client_detached();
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
