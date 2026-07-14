//! The session switcher: a bordered popup drawn directly by the client —
//! no session pane, no external picker binary. It exists because AI/agent
//! popups can be rendered *by the session* (the server composites them
//! into the same repaint as everything else), but switching sessions is a
//! client-connection concern the server can't help with, so this is the
//! one piece of katu's UI the client draws for itself. Type to filter,
//! arrows/Ctrl-P/Ctrl-N to move, Enter to pick (or create, if nothing
//! matches your query), Esc/Ctrl-C to cancel.

use std::io::Write;

use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use katu_core::session::SessionInfo;
use katu_core::{timefmt, validate_session_name};

const MAX_VISIBLE_ROWS: usize = 10;

/// Runs the picker; `None` means cancelled. Raw mode must already be
/// enabled by the caller (it is, for the whole attached client lifetime).
pub fn pick(sessions: &[SessionInfo], current: &str) -> Option<String> {
    let mut query = String::new();
    let mut selected = 0usize;
    let mut stdout = std::io::stdout();

    loop {
        let filtered = filter(sessions, &query);
        if selected >= filtered.len() {
            selected = filtered.len().saturating_sub(1);
        }
        draw(&mut stdout, &filtered, selected, &query, current);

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
            KeyCode::Enter => {
                if let Some(session) = filtered.get(selected) {
                    return Some(session.name.clone());
                }
                if !query.is_empty() && validate_session_name(&query).is_ok() {
                    return Some(query);
                }
            }
            KeyCode::Up => selected = selected.saturating_sub(1),
            KeyCode::Char('p') if ctrl => selected = selected.saturating_sub(1),
            KeyCode::Down if selected + 1 < filtered.len() => selected += 1,
            KeyCode::Char('n') if ctrl && selected + 1 < filtered.len() => selected += 1,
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

/// Sessions whose name contains `query` (case-insensitive), most
/// recently used first — `sessions` already arrives in that order.
fn filter<'a>(sessions: &'a [SessionInfo], query: &str) -> Vec<&'a SessionInfo> {
    let query = query.to_lowercase();
    sessions
        .iter()
        .filter(|s| query.is_empty() || s.name.to_lowercase().contains(&query))
        .collect()
}

fn draw(
    stdout: &mut std::io::Stdout,
    filtered: &[&SessionInfo],
    selected: usize,
    query: &str,
    current: &str,
) {
    let (term_cols, term_rows) = crossterm::terminal::size().unwrap_or((80, 24));
    let width = term_cols.clamp(24, 64);
    let rows_shown = filtered.len().clamp(1, MAX_VISIBLE_ROWS) as u16;
    let height = rows_shown + 4; // top border, query line, blank, bottom border
    let x = term_cols.saturating_sub(width) / 2;
    let y = term_rows.saturating_sub(height) / 2;
    let inner = (width - 2) as usize;

    let mut buf = Vec::with_capacity(1024);
    buf.extend_from_slice(b"\x1b[?25l\x1b[0m");

    frame_top(&mut buf, x, y, width, "switch session");
    for row in 0..rows_shown {
        move_to(&mut buf, y + 1 + row, x);
        let text = match filtered.get(row as usize) {
            Some(session) => session_line(session, session.name == current, inner),
            None => " ".repeat(inner),
        };
        if row as usize == selected && !filtered.is_empty() {
            buf.extend_from_slice(b"\x1b[7m");
        }
        buf.extend_from_slice(format!("│{text}│").as_bytes());
        buf.extend_from_slice(b"\x1b[0m");
    }
    if filtered.is_empty() {
        move_to(&mut buf, y + 1, x);
        let hint = "no match — enter creates it";
        buf.extend_from_slice(format!("│\x1b[2m{hint:<inner$}\x1b[0m│").as_bytes());
    }

    move_to(&mut buf, y + rows_shown + 1, x);
    buf.extend_from_slice(format!("│{:inner$}│", "").as_bytes());
    move_to(&mut buf, y + rows_shown + 2, x);
    let prompt = format!("> {query}");
    buf.extend_from_slice(format!("│{prompt:<inner$}│", inner = inner).as_bytes());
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
    let marker = if session.attached_clients > 0 {
        '●'
    } else {
        '○'
    };
    let ai = if session.ai_context_active {
        "AI"
    } else {
        "  "
    };
    let status = if is_current {
        "current".to_string()
    } else {
        let idle = timefmt::now_unix().saturating_sub(session.last_activity_unix);
        timefmt::humanize_secs(idle)
    };
    let line = format!(
        " {marker} {name:<14} {windows}w  {ai}  {status:>8} ",
        name = truncate(&session.name, 14),
        windows = session.windows,
    );
    let mut line: String = line.chars().take(inner).collect();
    let width = line.chars().count();
    if width < inner {
        line.push_str(&" ".repeat(inner - width));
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

    #[test]
    fn filter_matches_case_insensitively() {
        let sessions = vec![
            session("Backend", false, false),
            session("frontend", false, false),
        ];
        let hits = filter(&sessions, "BACK");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].name, "Backend");
    }

    #[test]
    fn empty_query_returns_everything_in_order() {
        let sessions = vec![session("a", false, false), session("b", false, false)];
        assert_eq!(filter(&sessions, "").len(), 2);
    }

    #[test]
    fn session_line_marks_current_and_fits_width() {
        let s = session("main", true, true);
        let line = session_line(&s, true, 40);
        assert!(line.contains('●'), "{line:?}");
        assert!(line.contains("current"), "{line:?}");
        assert_eq!(line.chars().count(), 40);
    }

    #[test]
    fn long_names_are_truncated() {
        assert_eq!(truncate("a-very-long-session-name", 10), "a-very-lo…");
        assert_eq!(truncate("short", 10), "short");
    }
}
