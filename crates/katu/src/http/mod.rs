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
mod input;
mod model;
mod overlays;
mod store;
mod ui;
mod vars;

use std::io::Write;
use std::sync::mpsc::{Receiver, Sender};
use std::time::Duration;

use anyhow::Result;
use crossterm::event::{self, Event, KeyEventKind};
use katu_core::config::Config;
use katu_core::timefmt;

use app::{App, Effect};
use model::HistoryEntry;
use store::Store;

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
    // Focus is painted in the active theme's accent.
    app.accent = crate::palette::accent(&config.ui.theme, &config.themes);
    let store = Store::open(&std::env::current_dir().unwrap_or_default());
    app.active_env = store
        .active_env()
        .unwrap_or_else(|| config.http.environment.clone());
    let (outcomes_tx, outcomes_rx): (Sender<exec::Outcome>, Receiver<exec::Outcome>) =
        std::sync::mpsc::channel();
    // The request snapshot history records once its outcome lands.
    let mut in_flight: Option<model::RequestSpec> = None;

    let _guard = TermGuard::enter()?;
    let mut out = std::io::stdout();
    loop {
        while let Ok(outcome) = outcomes_rx.try_recv() {
            if let Some(request) = in_flight.take() {
                record_history(&store, request, &outcome, config.http.history_limit);
            }
            app.apply_outcome(outcome.generation, outcome.result);
        }
        let (cols, rows) = crossterm::terminal::size().unwrap_or((80, 24));
        out.write_all(&ui::draw(&app, cols, rows))?;
        out.flush()?;
        if event::poll(POLL_INTERVAL)? {
            match event::read()? {
                Event::Key(key) if key.kind != KeyEventKind::Release => {
                    if let Some(effect) = input::handle_key(&mut app, key) {
                        perform(
                            effect,
                            &mut app,
                            &store,
                            &outcomes_tx,
                            timeout,
                            &mut in_flight,
                        )?;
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

/// Runs one [`Effect`] — the terminal/network/disk work the pure state
/// machine asked for. Disk problems land in the notice line; only
/// terminal failures (broken stdout) abort the tool.
fn perform(
    effect: Effect,
    app: &mut App,
    store: &Store,
    outcomes: &Sender<exec::Outcome>,
    timeout: Duration,
    in_flight: &mut Option<model::RequestSpec>,
) -> Result<()> {
    match effect {
        Effect::EditBody => edit_body(app)?,
        Effect::Send => start_send(app, store, outcomes, timeout, in_flight),
        Effect::OpenHistory => match store.load_history(usize::MAX) {
            Ok(entries) => {
                app.history = entries;
                app.open_overlay(app::OverlayKind::History);
            }
            Err(error) => app.notice = Some(error.to_string()),
        },
        Effect::OpenCollections => match store.requests() {
            Ok(requests) => {
                app.collection = requests;
                app.open_overlay(app::OverlayKind::Collections);
            }
            Err(error) => app.notice = Some(error.to_string()),
        },
        Effect::OpenEnvPicker => match store.environments() {
            Ok(environments) if environments.is_empty() => {
                app.notice = Some(
                    "no environments: add [env.<name>] to ~/.katu/http/environments.toml \
                     or .katu/http.toml"
                        .to_owned(),
                );
            }
            Ok(environments) => {
                app.env_names = environments.into_keys().collect();
                app.open_overlay(app::OverlayKind::EnvPicker);
            }
            Err(error) => app.notice = Some(error.to_string()),
        },
        Effect::PersistEnv(name) => {
            if let Err(error) = store.set_active_env(&name) {
                app.notice = Some(error.to_string());
            } else {
                app.notice = Some(format!("environment: {name}"));
            }
        }
        Effect::SaveRequest(spec) => match store.save_request(&spec) {
            Ok(path) => app.notice = Some(format!("saved to {}", path.display())),
            Err(error) => app.notice = Some(error.to_string()),
        },
    }
    Ok(())
}

/// Resolves `{{vars}}` against the active environment and fires the
/// request on a background thread. Anything that stops the send
/// (missing vars, no URL) lands in the notice line without ever
/// leaving the client.
fn start_send(
    app: &mut App,
    store: &Store,
    outcomes: &Sender<exec::Outcome>,
    timeout: Duration,
    in_flight: &mut Option<model::RequestSpec>,
) {
    let env = if app.active_env.is_empty() {
        vars::Environment::new()
    } else {
        match store.environments() {
            Ok(mut environments) => environments.remove(&app.active_env).unwrap_or_default(),
            Err(error) => {
                app.notice = Some(error.to_string());
                return;
            }
        }
    };
    match exec::resolve(&app.request, &env) {
        Err(missing) => {
            let suffix = if app.active_env.is_empty() {
                " (no environment active — press e)".to_owned()
            } else {
                format!(" (env: {})", app.active_env)
            };
            app.notice = Some(format!("{missing}{suffix}"));
        }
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
            *in_flight = Some(app.request.clone());
            exec::send_in_background(resolved, timeout, generation, outcomes.clone());
        }
    }
}

/// One history line per completed send — the raw template request, so
/// resolved secrets never reach the file. Failures only surface in the
/// notice line; losing a history line must not interrupt anything.
fn record_history(
    store: &Store,
    request: model::RequestSpec,
    outcome: &exec::Outcome,
    limit: usize,
) {
    let entry = match &outcome.result {
        Ok(response) => HistoryEntry {
            ts_unix: timefmt::now_unix(),
            request,
            status: Some(response.status),
            duration_ms: Some(response.duration_ms),
            error: None,
        },
        Err(error) => HistoryEntry {
            ts_unix: timefmt::now_unix(),
            request,
            status: None,
            duration_ms: None,
            error: Some(error.to_string()),
        },
    };
    let _ = store.append_history(&entry, limit);
}

/// Hands the request body to `$VISUAL`/`$EDITOR` (fallback `nvim`) via a
/// mode-600 temp file under `~/.katu/http/` — bodies can carry secrets,
/// so no world-readable `/tmp`. The TUI suspends around the child and
/// keeps running on any failure, reporting it in the notice line.
fn edit_body(app: &mut App) -> Result<()> {
    let dir = katu_core::paths::data_dir().join("http");
    katu_core::paths::create_private_dir(&dir)?;
    let path = dir.join(format!("body-{}.tmp", std::process::id()));
    std::fs::write(&path, app.request.body.as_deref().unwrap_or(""))?;
    katu_core::paths::restrict_to_owner(&path)?;

    // Neovim is katu's default; $VISUAL/$EDITOR still win when set, the
    // way every other terminal tool resolves an editor.
    let command_line = std::env::var("VISUAL")
        .or_else(|_| std::env::var("EDITOR"))
        .unwrap_or_else(|_| "nvim".to_owned());
    let mut words = command_line.split_whitespace();
    let program = words.next().unwrap_or("nvim");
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
