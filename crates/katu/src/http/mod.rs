//! `katu http` — an httpie-like mini TUI for testing API endpoints.
//!
//! Runs standalone in any terminal. Inside a session the same binary is
//! hosted by a popup pane (the server spawns `katu http`, exactly like
//! the agent picker), so hiding the popup keeps the process — and every
//! bit of in-progress request state — alive until it's summoned again.

mod app;
mod editor;
mod exec;
mod highlight;
mod model;
mod ui;
mod vars;

use std::io::Write;
use std::sync::mpsc::{Receiver, Sender};
use std::time::Duration;

use anyhow::Result;
use crossterm::event::{self, Event, KeyEventKind};
use katu_core::config::Config;

use app::{App, Effect};

/// How often the loop wakes without input. Needed to notice responses
/// arriving from the send thread and to animate the in-flight spinner;
/// a blocking `event::read` would freeze both until the next keypress.
const POLL_INTERVAL: Duration = Duration::from_millis(100);

/// Runs the TUI in the current terminal until the user quits.
pub fn run() -> Result<()> {
    let mut app = App::new();
    let config = match Config::load() {
        Ok(config) => config,
        Err(error) => {
            // A broken katu.toml shouldn't keep the tool from opening.
            app.notice = Some(format!("using defaults: {error}"));
            Config::default()
        }
    };
    let timeout = Duration::from_secs(config.http.timeout_secs);
    let (outcomes_tx, outcomes_rx): (Sender<exec::Outcome>, Receiver<exec::Outcome>) =
        std::sync::mpsc::channel();

    let _guard = TermGuard::enter()?;
    let mut out = std::io::stdout();
    loop {
        while let Ok(outcome) = outcomes_rx.try_recv() {
            app.apply_outcome(outcome.generation, outcome.result);
        }
        let (cols, rows) = crossterm::terminal::size().unwrap_or((80, 24));
        out.write_all(&ui::draw(&app, cols, rows))?;
        out.flush()?;
        if event::poll(POLL_INTERVAL)? {
            match event::read()? {
                Event::Key(key) if key.kind != KeyEventKind::Release => {
                    match app::handle_key(&mut app, key) {
                        Some(Effect::EditBody) => edit_body(&mut app)?,
                        Some(Effect::Send) => start_send(&mut app, &outcomes_tx, timeout),
                        None => {}
                    }
                }
                // The next loop iteration re-reads the size and redraws.
                _ => {}
            }
        }
        if app.quit {
            return Ok(());
        }
    }
}

/// Resolves `{{vars}}` and fires the request on a background thread.
/// Anything that stops the send (missing vars, no URL) lands in the
/// notice line without ever leaving the client.
fn start_send(app: &mut App, outcomes: &Sender<exec::Outcome>, timeout: Duration) {
    // The active environment arrives with collections/environments
    // support; until then every `{{var}}` is reported as unresolved.
    let env = vars::Environment::new();
    match exec::resolve(&app.request, &env) {
        Err(missing) => app.notice = Some(missing.to_string()),
        Ok(mut resolved) => {
            if resolved.url.is_empty() {
                app.notice = Some("nothing to send: the url is empty".to_owned());
                return;
            }
            // `localhost:8000/users` is what one actually types.
            if !resolved.url.contains("://") {
                resolved.url = format!("http://{}", resolved.url);
            }
            let generation = app.start_in_flight();
            exec::send_in_background(resolved, timeout, generation, outcomes.clone());
        }
    }
}

/// Hands the request body to `$VISUAL`/`$EDITOR` (fallback `vi`) via a
/// mode-600 temp file under `~/.katu/http/` — bodies can carry secrets,
/// so no world-readable `/tmp`. The TUI suspends around the child and
/// keeps running on any failure, reporting it in the notice line.
fn edit_body(app: &mut App) -> Result<()> {
    let dir = katu_core::paths::data_dir().join("http");
    katu_core::paths::create_private_dir(&dir)?;
    let path = dir.join(format!("body-{}.tmp", std::process::id()));
    std::fs::write(&path, app.request.body.as_deref().unwrap_or(""))?;
    katu_core::paths::restrict_to_owner(&path)?;

    let command_line = std::env::var("VISUAL")
        .or_else(|_| std::env::var("EDITOR"))
        .unwrap_or_else(|_| "vi".to_owned());
    let mut words = command_line.split_whitespace();
    let program = words.next().unwrap_or("vi");
    let args: Vec<&str> = words.collect();

    suspend_terminal()?;
    let status = std::process::Command::new(program)
        .args(&args)
        .arg(&path)
        .status();
    resume_terminal()?;

    match status {
        Ok(exit) if exit.success() => {
            let content = std::fs::read_to_string(&path)?;
            // Editors append a final newline; that's theirs, not the body's.
            let body = content.strip_suffix('\n').unwrap_or(&content);
            app.request.body = if body.is_empty() {
                None
            } else {
                Some(body.to_owned())
            };
        }
        Ok(exit) => app.notice = Some(format!("{program} exited with {exit}; body unchanged")),
        Err(error) => app.notice = Some(format!("couldn't launch {program}: {error}")),
    }
    std::fs::remove_file(&path)?;
    Ok(())
}

/// Owns the terminal for the TUI's lifetime: raw mode plus the alternate
/// screen, so quitting hands the caller's shell back exactly as it was.
/// (The attached client's RawModeGuard only needs raw mode; standalone
/// `katu http` also paints full frames, hence the alternate screen.)
struct TermGuard;

impl TermGuard {
    fn enter() -> Result<Self> {
        resume_terminal()?;
        Ok(Self)
    }
}

impl Drop for TermGuard {
    fn drop(&mut self) {
        let _ = suspend_terminal();
    }
}

/// Alternate screen on, cursor hidden — the TUI draws its own focus.
fn resume_terminal() -> Result<()> {
    crossterm::terminal::enable_raw_mode()?;
    let mut out = std::io::stdout();
    out.write_all(b"\x1b[?1049h\x1b[?25l")?;
    out.flush()?;
    Ok(())
}

/// Hands the terminal back (to `$EDITOR`, or to the shell on exit).
fn suspend_terminal() -> Result<()> {
    let mut out = std::io::stdout();
    out.write_all(b"\x1b[?25h\x1b[?1049l")?;
    out.flush()?;
    crossterm::terminal::disable_raw_mode()?;
    Ok(())
}
