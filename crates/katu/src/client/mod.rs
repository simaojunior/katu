//! The stateless client: connects to the server socket, sends one request,
//! and either prints the response or bridges the terminal to a session.

mod agent_picker;
mod attach;
mod onboarding;
mod switcher;
mod usage_popup;

use std::io::{IsTerminal, Read, Write};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::time::Duration;

use crate::claude_usage;
use anyhow::{bail, Context, Result};
use katu_core::config::Config;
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
        agent: false,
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
        attach_flow(request, false)
    }
}

pub fn join(name: Option<String>) -> Result<()> {
    if let Some(name) = &name {
        validate_session_name(name)?;
    }
    // Onboarding only applies to the smart-default form (bare `katu` or
    // `katu join` with no name) — an explicit `katu join <name>` already
    // knows exactly what it wants and isn't a first-run scenario.
    let onboard = name.is_none() && Config::is_first_run();
    let (cols, rows) = terminal_size();
    attach_flow(
        Request::Attach {
            name,
            cwd: current_dir(),
            cols,
            rows,
        },
        onboard,
    )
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

/// Re-reads `katu.toml` into the running server. Keybindings apply on the
/// next attach (the client reads config fresh each time); status theme
/// and AI command apply immediately to every running session.
pub fn reload() -> Result<()> {
    let mut stream =
        UnixStream::connect(paths::socket_path()).context("the katu server is not running")?;
    send_request(&mut stream, &Request::Reload)?;
    match read_response(&mut stream)? {
        Response::Ok { message } => {
            println!("{message}");
            Ok(())
        }
        Response::Error { message } => bail!(message),
        _ => bail!("unexpected server response"),
    }
}

/// Recreates every session saved at the last clean shutdown. Starts the
/// server if it isn't already running — that's the whole point, since
/// resurrecting only ever matters after the server itself is gone.
pub fn resurrect() -> Result<()> {
    let mut stream = connect_or_spawn()?;
    let (cols, rows) = terminal_size();
    send_request(&mut stream, &Request::Resurrect { cols, rows })?;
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

/// Launches the HTTP request tool (PRD §4.9): inside a session, the
/// floating popup (or a window with `--window`); outside, the TUI runs
/// right here in the caller's terminal. `tui` forces the latter — the
/// popup/window pane runs `katu http --tui`, which must not dispatch
/// back to the server it was spawned by.
pub fn http(window: bool, tui: bool) -> Result<()> {
    if !tui && std::env::var_os(ENV_SESSION).is_some() {
        return command(if window {
            SessionCommand::NewHttpWindow
        } else {
            SessionCommand::ToggleHttpPopup
        });
    }
    crate::http::run()
}

/// Launches an AI agent (PRD §4.3): inside a session, a floating popup
/// (or a window with `--window`) running the configured AI command;
/// outside, a dedicated `ai-<dir>` session for the current directory.
pub fn ai(window: bool) -> Result<()> {
    if std::env::var_os(ENV_SESSION).is_some() {
        return command(if window {
            SessionCommand::NewAgentWindow
        } else {
            SessionCommand::ToggleAgentPopup
        });
    }
    let dir = std::env::current_dir().unwrap_or_default();
    let base: String = dir
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(56)
        .collect();
    let name = if base.is_empty() {
        "ai".to_string()
    } else {
        format!("ai-{base}")
    };
    let exists = {
        let Ok(mut stream) = UnixStream::connect(paths::socket_path()) else {
            // No server yet — Start will spawn it.
            return ai_start(name);
        };
        send_request(&mut stream, &Request::List)?;
        match read_response(&mut stream)? {
            Response::Sessions { sessions } => sessions.iter().any(|s| s.name == name),
            _ => false,
        }
    };
    if exists {
        join(Some(name))
    } else {
        ai_start(name)
    }
}

fn ai_start(name: String) -> Result<()> {
    let (cols, rows) = terminal_size();
    attach_flow(
        Request::Start {
            name,
            cwd: current_dir(),
            cols,
            rows,
            detached: false,
            agent: true,
        },
        false,
    )
}

/// Lists AI agents running inside katu sessions; `--pick` opens fzf and
/// jumps to the chosen one.
pub fn agents(pick: bool) -> Result<()> {
    let config = Config::load().unwrap_or_default();
    let ai_binary = config
        .ai
        .command
        .split_whitespace()
        .next()
        .unwrap_or("claude")
        .to_string();
    if !crate::agents::binary_exists(&ai_binary) {
        bail!("`{ai_binary}` is not installed (configure [ai] command in katu.toml)");
    }
    let discovered = crate::agents::discover(&ai_binary);
    if discovered.is_empty() {
        println!("No AI agents running.");
        pause_if_picking(pick);
        return Ok(());
    }
    let Ok(mut stream) = UnixStream::connect(paths::socket_path()) else {
        println!(
            "{} agent(s) running, but none inside katu (no server).",
            discovered.len()
        );
        return Ok(());
    };
    send_request(&mut stream, &Request::Panes)?;
    let panes = match read_response(&mut stream)? {
        Response::Panes { panes } => panes,
        Response::Error { message } => bail!(message),
        _ => bail!("unexpected server response"),
    };
    let by_pid: std::collections::HashMap<u32, &katu_core::protocol::PaneRef> = panes
        .iter()
        .filter_map(|pane| pane.pid.map(|pid| (pid, pane)))
        .collect();

    // An agent lives in the pane whose shell is among its ancestors.
    let mut rows: Vec<(crate::agents::Agent, &katu_core::protocol::PaneRef)> = discovered
        .into_iter()
        .filter_map(|agent| {
            crate::agents::ancestors(agent.pid)
                .iter()
                .find_map(|pid| by_pid.get(pid).copied())
                .map(|pane| (agent, pane))
        })
        .collect();
    if rows.is_empty() {
        println!("No AI agents running inside katu sessions.");
        pause_if_picking(pick);
        return Ok(());
    }
    // Most urgent first: waiting, then busy, then idle.
    rows.sort_by_key(|(agent, _)| std::cmp::Reverse(agent.status()));

    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let lines: Vec<String> = rows
        .iter()
        .map(|(agent, pane)| {
            let status = agent.status();
            let (color, marker) = match status {
                crate::agents::AgentStatus::Waiting => ("\x1b[33m", "●"),
                crate::agents::AgentStatus::Busy => ("\x1b[31m", "●"),
                crate::agents::AgentStatus::Idle => ("\x1b[32m", "○"),
            };
            let age = timefmt::humanize_secs(now_ms.saturating_sub(agent.started_at_ms) / 1000);
            let cwd = tilde(&agent.cwd);
            // Window 0 is the session's floating popup.
            let location = if pane.window == 0 {
                format!("{}:popup", pane.session)
            } else {
                format!("{}:{}.{}", pane.session, pane.window, pane.pane)
            };
            format!(
                "{}\t{}\t{}\t{color}{marker}\x1b[0m {:8} {:16} {age:>4}  {location}  {cwd}",
                pane.session,
                pane.window,
                pane.pane,
                status.label(),
                agent.name,
            )
        })
        .collect();

    if !pick {
        for line in &lines {
            // Drop the hidden jump-target columns for plain output.
            println!("{}", line.splitn(4, '\t').nth(3).unwrap_or(line));
        }
        return Ok(());
    }
    pick_and_jump(&lines)
}

/// Runs fzf over agent rows (three hidden tab-separated jump columns) and
/// focuses the selected pane.
fn pick_and_jump(lines: &[String]) -> Result<()> {
    let mut fzf = Command::new("fzf")
        .args(["--ansi", "--delimiter", "\t", "--with-nth", "4.."])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .context("fzf is required for --pick (run `katu agents` without it)")?;
    fzf.stdin
        .as_mut()
        .context("fzf stdin unavailable")?
        .write_all(lines.join("\n").as_bytes())?;
    let output = fzf.wait_with_output()?;
    if !output.status.success() {
        return Ok(()); // cancelled
    }
    let selection = String::from_utf8_lossy(&output.stdout);
    let mut fields = selection.trim_end().split('\t');
    let (Some(session), Some(window), Some(pane)) = (fields.next(), fields.next(), fields.next())
    else {
        return Ok(());
    };
    let window: u32 = window.parse().context("bad window in selection")?;
    let pane: u32 = pane.parse().context("bad pane in selection")?;

    // Focus server-side first, then bring a client there.
    let mut stream =
        UnixStream::connect(paths::socket_path()).context("the katu server is not running")?;
    send_request(
        &mut stream,
        &Request::Command {
            name: session.to_string(),
            command: SessionCommand::FocusPane { window, pane },
        },
    )?;
    read_response(&mut stream)?;

    match std::env::var(ENV_SESSION) {
        Ok(current) if current == session => Ok(()), // window switched in place
        Ok(_) => {
            println!(
                "Agent is in session '{session}'; detach (prefix+d), then `katu join {session}`."
            );
            // Give the message time to be read when running in the
            // picker popup, which closes as soon as we exit.
            std::thread::sleep(Duration::from_millis(2500));
            Ok(())
        }
        Err(_) => join(Some(session.to_string())),
    }
}

/// In the picker popup, the process exit closes the popup instantly;
/// linger so the message is readable.
fn pause_if_picking(pick: bool) {
    if pick {
        std::thread::sleep(Duration::from_millis(1500));
    }
}

fn tilde(path: &str) -> String {
    match std::env::var("HOME") {
        Ok(home) if path.starts_with(&home) => path.replacen(&home, "~", 1),
        _ => path.to_string(),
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
/// `onboard` shows the first-run banner right before bridging — only
/// once we know the attach actually succeeded, so it never fires on a
/// nested-session or non-interactive bail below.
fn attach_flow(request: Request, onboard: bool) -> Result<()> {
    if std::env::var_os(ENV_SESSION).is_some() {
        bail!(
            "already inside a katu session; press alt+s to switch (config: \
             [bindings] session_switcher), or detach first with prefix+d"
        );
    }
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        bail!("attaching requires an interactive terminal");
    }
    let mut stream = connect_or_spawn()?;
    send_request(&mut stream, &request)?;
    match read_response(&mut stream)? {
        Response::Attached { name, created } => {
            if onboard {
                onboarding::show(&name, created);
            }
            attach::bridge(stream, &name)
        }
        Response::Error { message } => bail!(message),
        _ => bail!("unexpected server response"),
    }
}

/// Full session info for the switcher popup; empty (not an error) when
/// the server isn't running, so the picker still offers "create a new
/// one."
/// Discovers every AI agent running inside a katu session, mapped to the
/// pane hosting it, sorted most-urgent-first. Returns empty on any miss
/// (no AI binary, no server, nothing running) so the picker just shows an
/// empty list rather than erroring.
fn fetch_agents() -> Vec<agent_picker::AgentEntry> {
    let config = Config::load().unwrap_or_default();
    let ai_binary = config
        .ai
        .command
        .split_whitespace()
        .next()
        .unwrap_or("claude")
        .to_string();
    if !crate::agents::binary_exists(&ai_binary) {
        return Vec::new();
    }
    let discovered = crate::agents::discover(&ai_binary);
    if discovered.is_empty() {
        return Vec::new();
    }
    let Ok(mut stream) = UnixStream::connect(paths::socket_path()) else {
        return Vec::new();
    };
    if send_request(&mut stream, &Request::Panes).is_err() {
        return Vec::new();
    }
    let panes = match read_response(&mut stream) {
        Ok(Response::Panes { panes }) => panes,
        _ => return Vec::new(),
    };
    let by_pid: std::collections::HashMap<u32, &katu_core::protocol::PaneRef> = panes
        .iter()
        .filter_map(|pane| pane.pid.map(|pid| (pid, pane)))
        .collect();
    // An agent lives in the pane whose shell is among its ancestors.
    let mut entries: Vec<agent_picker::AgentEntry> = discovered
        .into_iter()
        .filter_map(|agent| {
            crate::agents::ancestors(agent.pid)
                .iter()
                .find_map(|pid| by_pid.get(pid).copied())
                .map(|pane| agent_picker::AgentEntry {
                    session: pane.session.clone(),
                    window: pane.window,
                    pane: pane.pane,
                    status: agent.status(),
                    name: agent.name,
                    cwd: agent.cwd,
                    started_at_ms: agent.started_at_ms,
                })
        })
        .collect();
    // Most urgent first: waiting, then busy, then idle.
    entries.sort_by_key(|entry| std::cmp::Reverse(entry.status));
    entries
}

/// The plan-usage snapshot for the popup, gated on the `[ai] usage_panel`
/// opt-in. Client-side like [`fetch_agents`]: it reads the local Claude Code
/// token and talks to Anthropic directly, never through the katu server.
fn fetch_usage() -> Result<claude_usage::UsageSnapshot, claude_usage::UsageError> {
    if !Config::load().unwrap_or_default().ai.usage_panel {
        return Err(claude_usage::UsageError::Disabled);
    }
    claude_usage::fetch_snapshot()
}

/// Captures the visible output of the agent's pane, for the picker's
/// preview. Returns empty on any failure so the preview just shows blank.
fn capture_agent(entry: &agent_picker::AgentEntry) -> String {
    let Ok(mut stream) = UnixStream::connect(paths::socket_path()) else {
        return String::new();
    };
    let request = Request::CapturePane {
        name: entry.session.clone(),
        window: entry.window,
        pane: entry.pane,
    };
    if send_request(&mut stream, &request).is_err() {
        return String::new();
    }
    match read_response(&mut stream) {
        Ok(Response::Capture { content }) => content,
        _ => String::new(),
    }
}

/// Focuses a pane server-side (`FocusPane`), for the agent picker to jump
/// to a chosen agent before the client (re)attaches to its session.
fn focus_pane(session: &str, window: u32, pane: u32) {
    let Ok(mut stream) = UnixStream::connect(paths::socket_path()) else {
        return;
    };
    let _ = send_request(
        &mut stream,
        &Request::Command {
            name: session.to_string(),
            command: SessionCommand::FocusPane { window, pane },
        },
    );
    let _ = read_response(&mut stream);
}

fn fetch_sessions() -> Vec<SessionInfo> {
    let Ok(mut stream) = UnixStream::connect(paths::socket_path()) else {
        return Vec::new();
    };
    if send_request(&mut stream, &Request::List).is_err() {
        return Vec::new();
    }
    match read_response(&mut stream) {
        Ok(Response::Sessions { sessions }) => sessions,
        _ => Vec::new(),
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
