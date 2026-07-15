//! `katu http` — an httpie-like mini TUI for testing API endpoints.
//!
//! Runs standalone in any terminal. Inside a session the same binary is
//! hosted by a popup pane (the server spawns `katu http`, exactly like
//! the agent picker), so hiding the popup keeps the process — and every
//! bit of in-progress request state — alive until it's summoned again.

mod app;
mod ui;

use std::io::Write;
use std::time::Duration;

use anyhow::Result;
use crossterm::event::{self, Event, KeyEventKind};

use app::App;

/// How often the loop wakes without input. Needed to notice responses
/// arriving from the send thread and to animate the in-flight spinner;
/// a blocking `event::read` would freeze both until the next keypress.
const POLL_INTERVAL: Duration = Duration::from_millis(100);

/// Runs the TUI in the current terminal until the user quits.
pub fn run() -> Result<()> {
    let mut app = App::new();
    let _guard = TermGuard::enter()?;
    let mut out = std::io::stdout();
    loop {
        let (cols, rows) = crossterm::terminal::size().unwrap_or((80, 24));
        out.write_all(&ui::draw(&app, cols, rows))?;
        out.flush()?;
        if event::poll(POLL_INTERVAL)? {
            match event::read()? {
                Event::Key(key) if key.kind != KeyEventKind::Release => {
                    app::handle_key(&mut app, key);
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

/// Owns the terminal for the TUI's lifetime: raw mode plus the alternate
/// screen, so quitting hands the caller's shell back exactly as it was.
/// (The attached client's RawModeGuard only needs raw mode; standalone
/// `katu http` also paints full frames, hence the alternate screen.)
struct TermGuard;

impl TermGuard {
    fn enter() -> Result<Self> {
        crossterm::terminal::enable_raw_mode()?;
        let mut out = std::io::stdout();
        // Alternate screen on, cursor hidden — the TUI draws its own focus.
        out.write_all(b"\x1b[?1049h\x1b[?25l")?;
        out.flush()?;
        Ok(Self)
    }
}

impl Drop for TermGuard {
    fn drop(&mut self) {
        let mut out = std::io::stdout();
        let _ = out.write_all(b"\x1b[?25h\x1b[?1049l");
        let _ = out.flush();
        let _ = crossterm::terminal::disable_raw_mode();
    }
}
