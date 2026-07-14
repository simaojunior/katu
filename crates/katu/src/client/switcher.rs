//! The session switcher: a bordered popup drawn directly by the client —
//! no session pane, no external picker binary. It exists because AI/agent
//! popups can be rendered *by the session* (the server composites them
//! into the same repaint as everything else), but switching sessions is a
//! client-connection concern the server can't help with, so this is the
//! one piece of katu's UI the client draws for itself.
//!
//! Type to filter, arrows/Ctrl-P/Ctrl-N to move, Enter to act on whatever
//! is highlighted, Esc/Ctrl-C to cancel. Whether Enter attaches to an
//! existing session or creates a new one is never a guess: "create" only
//! ever appears as its own explicit, selectable row, never as a silent
//! fallback — so a query that happens to match an existing session can't
//! be mistaken for making a fresh one.

use std::io::Write;

use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use katu_core::session::SessionInfo;
use katu_core::{timefmt, validate_session_name};

const MAX_VISIBLE_ROWS: usize = 10;

/// One selectable line in the picker.
enum Row<'a> {
    Existing(&'a SessionInfo),
    /// Explicit, visible "create a new session named this" option —
    /// never an implicit fallback.
    Create(String),
}

/// Runs the picker; `None` means cancelled. Raw mode must already be
/// enabled by the caller (it is, for the whole attached client lifetime).
pub fn pick(sessions: &[SessionInfo], current: &str) -> Option<String> {
    let mut query = String::new();
    let mut selected = 0usize;
    let mut stdout = std::io::stdout();

    loop {
        let rows = rows_for(sessions, &query);
        if selected >= rows.len() {
            selected = rows.len().saturating_sub(1);
        }
        draw(&mut stdout, &rows, selected, &query, current);

        let Ok(event) = event::read() else {
            return None;
        };
        let Event::Key(key) = event else { continue };
        if key.kind == KeyEventKind::Release {
            continue;
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Esc => return None,
            KeyCode::Char('c') if ctrl => return None,
            KeyCode::Char('u') if ctrl => {
                query.clear();
                selected = 0;
            }
            KeyCode::Enter => match rows.into_iter().nth(selected) {
                Some(Row::Existing(session)) => return Some(session.name.clone()),
                Some(Row::Create(name)) => return Some(name),
                None => {}
            },
            KeyCode::Up => selected = selected.saturating_sub(1),
            KeyCode::Char('p' | 'k') if ctrl => selected = selected.saturating_sub(1),
            KeyCode::Down if selected + 1 < rows.len() => selected += 1,
            KeyCode::Char('n' | 'j') if ctrl && selected + 1 < rows.len() => selected += 1,
            KeyCode::Backspace => {
                query.pop();
                selected = 0;
            }
            KeyCode::Char(c) if !ctrl => {
                query.push(c);
                selected = 0;
            }
            _ => {}
        }
    }
}

/// Sessions matching `query` (case-insensitive substring, most recently
/// used first), plus a trailing "create" row when `query` is a valid
/// session name that isn't an exact match for one already in the list —
/// so typing an existing name only ever offers to attach to it, never to
/// duplicate it.
fn rows_for<'a>(sessions: &'a [SessionInfo], query: &str) -> Vec<Row<'a>> {
    let lower = query.to_lowercase();
    let mut rows: Vec<Row<'a>> = sessions
        .iter()
        .filter(|s| lower.is_empty() || s.name.to_lowercase().contains(&lower))
        .map(Row::Existing)
        .collect();
    let exact_match = sessions.iter().any(|s| s.name.eq_ignore_ascii_case(query));
    if !query.is_empty() && !exact_match && validate_session_name(query).is_ok() {
        rows.push(Row::Create(query.to_string()));
    }
    rows
}

fn draw(stdout: &mut std::io::Stdout, rows: &[Row], selected: usize, query: &str, current: &str) {
    let (term_cols, term_rows) = crossterm::terminal::size().unwrap_or((80, 24));
    let width = term_cols.clamp(28, 70);
    let rows_shown = rows.len().clamp(1, MAX_VISIBLE_ROWS) as u16;
    let height = rows_shown + 4; // top border, query line, blank, bottom border
    let x = term_cols.saturating_sub(width) / 2;
    let y = term_rows.saturating_sub(height) / 2;
    let inner = (width - 2) as usize;

    let mut buf = Vec::with_capacity(1024);
    buf.extend_from_slice(b"\x1b[?25l\x1b[0m");

    frame_top(&mut buf, x, y, width, "switch session");
    for row in 0..rows_shown as usize {
        move_to(&mut buf, y + 1 + row as u16, x);
        let (text, is_create) = match rows.get(row) {
            Some(Row::Existing(session)) => {
                (session_line(session, session.name == current, inner), false)
            }
            Some(Row::Create(name)) => (create_line(name, inner), true),
            None => (empty_hint(query, inner), false),
        };
        match (row == selected, is_create) {
            (true, _) => buf.extend_from_slice(b"\x1b[7m"),
            (false, true) => buf.extend_from_slice(b"\x1b[2m"),
            (false, false) => {}
        }
        buf.extend_from_slice(format!("│{text}│").as_bytes());
        buf.extend_from_slice(b"\x1b[0m");
    }

    move_to(&mut buf, y + rows_shown + 1, x);
    buf.extend_from_slice(format!("│{:inner$}│", "").as_bytes());
    move_to(&mut buf, y + rows_shown + 2, x);
    let prompt = format!("> {query}");
    buf.extend_from_slice(format!("│{prompt:<inner$}│").as_bytes());
    frame_bottom(&mut buf, x, y + height - 1, width);

    // Real cursor, positioned right after the typed query.
    move_to(
        &mut buf,
        y + rows_shown + 2,
        x + 3 + query.chars().count() as u16,
    );
    buf.extend_from_slice(b"\x1b[?25h");

    let _ = stdout.write_all(&buf);
    let _ = stdout.flush();
}

fn session_line(session: &SessionInfo, is_current: bool, inner: usize) -> String {
    // By the time the picker draws, the session you switched from has
    // already detached server-side (attached_clients back to 0) — so
    // `is_current` has to count too, or "you are here" never shows filled.
    let marker = if session.attached_clients > 0 || is_current {
        '●'
    } else {
        '○'
    };
    let windows = if session.windows == 1 {
        "1 window".to_string()
    } else {
        format!("{} windows", session.windows)
    };
    let ai = if session.ai_context_active { "AI" } else { "" };
    let status = if is_current {
        "current".to_string()
    } else if session.attached_clients > 0 {
        "attached".to_string()
    } else {
        let idle = timefmt::now_unix().saturating_sub(session.last_activity_unix);
        format!("idle {}", timefmt::humanize_secs(idle))
    };
    let line = format!(
        " {marker} {name:<14} {windows:<10} {ai:<2} {status:>10} ",
        name = truncate(&session.name, 14),
    );
    fit(&line, inner)
}

fn create_line(name: &str, inner: usize) -> String {
    fit(&format!(" + create \"{name}\""), inner)
}

fn empty_hint(query: &str, inner: usize) -> String {
    let hint = if query.is_empty() {
        "type a name to create a session"
    } else {
        "invalid session name"
    };
    fit(&format!(" {hint}"), inner)
}

/// Pads or truncates to exactly `width` display columns.
fn fit(text: &str, width: usize) -> String {
    let mut line: String = text.chars().take(width).collect();
    let used = line.chars().count();
    if used < width {
        line.push_str(&" ".repeat(width - used));
    }
    line
}

fn truncate(name: &str, max: usize) -> String {
    if name.chars().count() <= max {
        name.to_string()
    } else {
        name.chars().take(max.saturating_sub(1)).collect::<String>() + "…"
    }
}

fn frame_top(buf: &mut Vec<u8>, x: u16, y: u16, width: u16, label: &str) {
    move_to(buf, y, x);
    buf.extend_from_slice(b"\x1b[1m");
    let inner = (width - 2) as usize;
    let label = format!(" {label} ");
    let dashes = inner.saturating_sub(label.chars().count() + 1);
    buf.extend_from_slice(format!("╭─{label}{}╮", "─".repeat(dashes)).as_bytes());
    buf.extend_from_slice(b"\x1b[0m");
}

fn frame_bottom(buf: &mut Vec<u8>, x: u16, y: u16, width: u16) {
    move_to(buf, y, x);
    buf.extend_from_slice(b"\x1b[1m");
    buf.extend_from_slice(format!("╰{}╯", "─".repeat((width - 2) as usize)).as_bytes());
    buf.extend_from_slice(b"\x1b[0m");
}

fn move_to(buf: &mut Vec<u8>, row: u16, col: u16) {
    buf.extend_from_slice(format!("\x1b[{};{}H", row + 1, col + 1).as_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(name: &str, attached: bool, ai: bool) -> SessionInfo {
        SessionInfo {
            name: name.to_string(),
            windows: 1,
            attached_clients: u32::from(attached),
            created_unix: 0,
            last_activity_unix: 0,
            ai_context_active: ai,
        }
    }

    fn names(rows: &[Row]) -> Vec<String> {
        rows.iter()
            .map(|r| match r {
                Row::Existing(s) => s.name.clone(),
                Row::Create(n) => format!("+{n}"),
            })
            .collect()
    }

    #[test]
    fn filter_matches_case_insensitively() {
        let sessions = vec![
            session("Backend", false, false),
            session("frontend", false, false),
        ];
        assert_eq!(
            names(&rows_for(&sessions, "BACK")),
            vec!["Backend", "+BACK"]
        );
    }

    #[test]
    fn empty_query_lists_everything_with_no_create_row() {
        let sessions = vec![session("a", false, false), session("b", false, false)];
        assert_eq!(names(&rows_for(&sessions, "")), vec!["a", "b"]);
    }

    #[test]
    fn exact_match_offers_no_duplicate_create_row() {
        // Regression: typing an existing session's exact name must only
        // ever offer to attach to it, never to "create" a duplicate.
        let sessions = vec![session("coding", false, false)];
        assert_eq!(names(&rows_for(&sessions, "coding")), vec!["coding"]);
        assert_eq!(names(&rows_for(&sessions, "Coding")), vec!["coding"]);
    }

    #[test]
    fn partial_match_still_offers_to_create_the_typed_name() {
        // "coding" doesn't exist yet, but "coding-v2" does and matches the
        // substring filter — both must be visible and distinct.
        let sessions = vec![session("coding-v2", false, false)];
        assert_eq!(
            names(&rows_for(&sessions, "coding")),
            vec!["coding-v2", "+coding"]
        );
    }

    #[test]
    fn invalid_names_never_get_a_create_row() {
        let sessions = vec![session("main", false, false)];
        assert_eq!(
            names(&rows_for(&sessions, "not valid!")),
            Vec::<String>::new()
        );
    }

    #[test]
    fn session_line_marks_current_and_fits_width() {
        let s = session("main", true, true);
        let line = session_line(&s, true, 50);
        assert!(line.contains('●'), "{line:?}");
        assert!(line.contains("current"), "{line:?}");
        assert!(line.contains("1 window"), "{line:?}");
        assert_eq!(line.chars().count(), 50);
    }

    #[test]
    fn current_session_shows_filled_even_though_it_just_detached() {
        // Regression: by the time the picker draws, the session you
        // switched from has already detached server-side (attached_clients
        // back to 0) — `is_current` alone must still fill the marker, or
        // "you are here" never shows.
        let s = session("main", false, false);
        let line = session_line(&s, true, 50);
        assert!(line.contains('●'), "{line:?}");
        assert!(!line.contains('○'), "{line:?}");
    }

    #[test]
    fn attached_non_current_session_shows_attached_not_idle() {
        let s = session("other", true, false);
        let line = session_line(&s, false, 50);
        assert!(line.contains("attached"), "{line:?}");
    }

    #[test]
    fn long_names_are_truncated() {
        assert_eq!(truncate("a-very-long-session-name", 10), "a-very-lo…");
        assert_eq!(truncate("short", 10), "short");
    }
}
