//! The stateless client: connects to the server socket, sends one request,
//! and either prints the response or bridges the terminal to a session.

mod attach;

use std::io::{IsTerminal, Read, Write};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use katu_core::protocol::{Request, Response, SessionCommand};
use katu_core::session::SessionInfo;
use katu_core::{paths, timefmt, validate_session_name, DEFAULT_SESSION_NAME, ENV_SESSION};

pub fn start(name: Option<String>, detached: bool) -> Result<()> {
    let name = name.unwrap_or_else(|| DEFAULT_SESSION_NAME.to_string());
    validate_session_name(&name)?;
    let (cols, rows) = terminal_size();
    let request = Request::Start {
        name,
        cwd: current_dir(),
        cols,
        rows,
        detached,
    };
    if detached {
        let mut stream = connect_or_spawn()?;
        send_request(&mut stream, &request)?;
        match read_response(&mut stream)? {
            Response::Ok { message } => {
                println!("{message}");
                Ok(())
            }
            Response::Error { message } => bail!(message),
            _ => bail!("unexpected server response"),
        }
    } else {
        attach_flow(request)
    }
}

pub fn join(name: Option<String>) -> Result<()> {
    if let Some(name) = &name {
        validate_session_name(name)?;
    }
    let (cols, rows) = terminal_size();
    attach_flow(Request::Attach {
        name,
        cwd: current_dir(),
        cols,
        rows,
    })
}

pub fn list() -> Result<()> {
    let Ok(mut stream) = UnixStream::connect(paths::socket_path()) else {
        println!("No sessions. Run `katu start` to create one.");
        return Ok(());
    };
    send_request(&mut stream, &Request::List)?;
    match read_response(&mut stream)? {
        Response::Sessions { sessions } => {
            print_sessions(&sessions);
            Ok(())
        }
        Response::Error { message } => bail!(message),
        _ => bail!("unexpected server response"),
    }
}

pub fn stop(name: Option<String>, all: bool) -> Result<()> {
    if let Some(name) = &name {
        validate_session_name(name)?;
    }
    let Ok(mut stream) = UnixStream::connect(paths::socket_path()) else {
        println!("The katu server is not running.");
        return Ok(());
    };
    let request = if all {
        Request::StopAll
    } else {
        Request::Stop { name }
    };
    send_request(&mut stream, &request)?;
    match read_response(&mut stream)? {
        Response::Ok { message } => {
            println!("{message}");
            Ok(())
        }
        Response::Error { message } => bail!(message),
        _ => bail!("unexpected server response"),
    }
}

pub fn capture(session: Option<String>, pane: u32) -> Result<()> {
    let name = session
        .or_else(|| std::env::var(ENV_SESSION).ok())
        .context("not inside a katu session; pass --session <name>")?;
    validate_session_name(&name)?;
    let mut stream =
        UnixStream::connect(paths::socket_path()).context("the katu server is not running")?;
    send_request(&mut stream, &Request::Capture { name, pane })?;
    match read_response(&mut stream)? {
        Response::Capture { content } => {
            std::io::stdout().write_all(content.as_bytes())?;
            Ok(())
        }
        Response::Error { message } => bail!(message),
        _ => bail!("unexpected server response"),
    }
}

/// Runs a workspace command (split, new window) in the current session.
pub fn command(command: SessionCommand) -> Result<()> {
    let name = std::env::var(ENV_SESSION)
        .context("not inside a katu session; workspace commands act on the current session")?;
    let mut stream =
        UnixStream::connect(paths::socket_path()).context("the katu server is not running")?;
    send_request(&mut stream, &Request::Command { name, command })?;
    match read_response(&mut stream)? {
        Response::Ok { .. } => Ok(()),
        Response::Error { message } => bail!(message),
        _ => bail!("unexpected server response"),
    }
}

/// Sends an attach-style request and bridges the terminal on success.
fn attach_flow(request: Request) -> Result<()> {
    if std::env::var_os(ENV_SESSION).is_some() {
        bail!("already inside a katu session; nested sessions are not supported");
    }
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        bail!("attaching requires an interactive terminal");
    }
    let mut stream = connect_or_spawn()?;
    send_request(&mut stream, &request)?;
    match read_response(&mut stream)? {
        Response::Attached { name, created: _ } => attach::bridge(stream, &name),
        Response::Error { message } => bail!(message),
        _ => bail!("unexpected server response"),
    }
}

fn print_sessions(sessions: &[SessionInfo]) {
    if sessions.is_empty() {
        println!("No sessions. Run `katu start` to create one.");
        return;
    }
    let name_width = sessions.iter().map(|s| s.name.len()).max().unwrap_or(0);
    let now = timefmt::now_unix();
    for session in sessions {
        let attached = session.attached_clients > 0;
        let marker = if attached { '●' } else { '○' };
        let windows = format!(
            "({} {})",
            session.windows,
            if session.windows == 1 {
                "window"
            } else {
                "windows"
            }
        );
        let ai = if session.ai_context_active {
            "[AI Context: Active]"
        } else {
            "[AI Context: Empty] "
        };
        let status = if attached {
            "Active now".to_string()
        } else {
            let idle = now.saturating_sub(session.last_activity_unix);
            format!("Inactive for {}", timefmt::humanize_secs(idle))
        };
        println!(
            "{marker} {name:name_width$}  {windows:12} {ai} - {status}",
            name = session.name,
        );
    }
}

fn connect_or_spawn() -> Result<UnixStream> {
    if let Ok(stream) = UnixStream::connect(paths::socket_path()) {
        return Ok(stream);
    }
    spawn_server()?;
    for _ in 0..100 {
        std::thread::sleep(Duration::from_millis(20));
        if let Ok(stream) = UnixStream::connect(paths::socket_path()) {
            return Ok(stream);
        }
    }
    bail!(
        "timed out waiting for the katu server (check {})",
        paths::server_log_path().display()
    )
}

/// Spawns the server as a detached background process of this same binary.
fn spawn_server() -> Result<()> {
    let exe = std::env::current_exe().context("cannot locate the katu binary")?;
    Command::new(exe)
        .arg("__server")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .context("failed to spawn the katu server")?;
    Ok(())
}

fn send_request(stream: &mut UnixStream, request: &Request) -> Result<()> {
    let mut line = serde_json::to_vec(request)?;
    line.push(b'\n');
    stream.write_all(&line)?;
    stream.flush()?;
    Ok(())
}

/// Reads the single response line without buffering past it, so the raw
/// PTY stream that may follow is left untouched on the socket.
fn read_response(stream: &mut UnixStream) -> Result<Response> {
    let mut line = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        if stream.read(&mut byte)? == 0 || byte[0] == b'\n' {
            break;
        }
        line.push(byte[0]);
        if line.len() > 1024 * 1024 {
            bail!("server response too large");
        }
    }
    if line.is_empty() {
        bail!("the server closed the connection unexpectedly");
    }
    serde_json::from_slice(&line).context("malformed server response")
}

fn terminal_size() -> (u16, u16) {
    // Some ptys report 0×0 (e.g. `script` without a controlling terminal);
    // treat that as unknown rather than creating a degenerate session.
    match crossterm::terminal::size() {
        Ok((cols, rows)) if cols > 0 && rows > 0 => (cols, rows),
        _ => (80, 24),
    }
}

fn current_dir() -> String {
    std::env::current_dir()
        .map(|dir| dir.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "/".to_string())
}
