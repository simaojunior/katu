//! The agent picker: a bordered popup the client draws itself — the same
//! native, dependency-free approach as the session switcher (no `fzf`, no
//! session-rendered popup pane). Type to filter across an agent's name,
//! session, and directory; arrows / Ctrl-P / Ctrl-N move; Enter jumps to
//! the chosen agent's pane; Esc / Ctrl-C cancels.
//!
//! Jumping is a client-connection concern (it may cross sessions), so like
//! the switcher this is drawn by the client rather than by the server.

use std::io::Write;

use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};

use katu_core::timefmt;

use crate::agents::AgentStatus;

/// Agent rows shown above the preview.
const MAX_VISIBLE_ROWS: usize = 8;
/// Lines of the highlighted agent's output shown in the preview.
const PREVIEW_ROWS: usize = 12;

/// One running agent, mapped to the pane hosting it.
pub struct AgentEntry {
    pub session: String,
    /// 1-based window tab; 0 addresses the session's floating popup.
    pub window: u32,
    pub pane: u32,
    pub name: String,
    pub status: AgentStatus,
    pub cwd: String,
    pub started_at_ms: u64,
}

/// Where a pick lands: the pane the chosen agent lives in.
pub struct AgentTarget {
    pub session: String,
    pub window: u32,
    pub pane: u32,
}

/// Runs the picker; `None` means cancelled. `capture` yields the visible
/// output of an agent's pane for the preview, fetched only when the
/// highlighted agent changes. Raw mode must already be enabled by the
/// caller (it is, for the whole attached client lifetime).
pub fn pick(agents: &[AgentEntry], capture: impl Fn(&AgentEntry) -> String) -> Option<AgentTarget> {
    let mut query = String::new();
    let mut selected = 0usize;
    let mut stdout = std::io::stdout();
    let mut preview = String::new();
    let mut preview_for: Option<usize> = None;

    loop {
        let rows = rows_for(agents, &query);
        if selected >= rows.len() {
            selected = rows.len().saturating_sub(1);
        }
        // Re-capture only when the highlighted agent actually changes, so
        // typing and moving don't hammer the server.
        let current = rows.get(selected).copied();
        if current != preview_for {
            preview = current
                .map(|index| capture(&agents[index]))
                .unwrap_or_default();
            preview_for = current;
        }
        draw(&mut stdout, agents, &rows, selected, &query, &preview);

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
                let &index = rows.get(selected)?;
                let agent = &agents[index];
                return Some(AgentTarget {
                    session: agent.session.clone(),
                    window: agent.window,
                    pane: agent.pane,
                });
            }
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

/// Indices of agents matching `query` (case-insensitive substring across
/// name, session, and directory), in the order given (already sorted by
/// urgency by the caller).
fn rows_for(agents: &[AgentEntry], query: &str) -> Vec<usize> {
    let lower = query.to_lowercase();
    agents
        .iter()
        .enumerate()
        .filter(|(_, agent)| {
            lower.is_empty()
                || agent.name.to_lowercase().contains(&lower)
                || agent.session.to_lowercase().contains(&lower)
                || agent.cwd.to_lowercase().contains(&lower)
        })
        .map(|(index, _)| index)
        .collect()
}

fn draw(
    stdout: &mut std::io::Stdout,
    agents: &[AgentEntry],
    rows: &[usize],
    selected: usize,
    query: &str,
    preview: &str,
) {
    let (term_cols, term_rows) = crossterm::terminal::size().unwrap_or((80, 24));
    let width = term_cols.clamp(50, 100);
    let inner = (width - 2) as usize;
    let list_shown = rows.len().clamp(1, MAX_VISIBLE_ROWS) as u16;
    let preview = preview_lines(preview, PREVIEW_ROWS, inner);
    let preview_shown = preview.len().max(1) as u16;
    let height = list_shown + preview_shown + 4;
    let x = term_cols.saturating_sub(width) / 2;
    let y = term_rows.saturating_sub(height) / 2;

    let mut buf = Vec::with_capacity(4096);
    buf.extend_from_slice(b"\x1b[?25l\x1b[0m");

    frame_top(&mut buf, x, y, width, "jump to agent");
    for row in 0..list_shown as usize {
        move_to(&mut buf, y + 1 + row as u16, x);
        let text = match rows.get(row) {
            Some(&index) => agent_line(&agents[index], inner),
            None if row == 0 => fit(" no agents running", inner),
            None => fit("", inner),
        };
        if row == selected && rows.get(row).is_some() {
            buf.extend_from_slice(b"\x1b[7m");
        }
        buf.extend_from_slice(format!("│{text}│").as_bytes());
        buf.extend_from_slice(b"\x1b[0m");
    }

    frame_divider(&mut buf, x, y + 1 + list_shown, width, "preview");
    for row in 0..preview_shown as usize {
        move_to(&mut buf, y + 2 + list_shown + row as u16, x);
        let text = preview.get(row).cloned().unwrap_or_else(|| fit("", inner));
        // Dim the preview so it reads as context, not a selectable row.
        buf.extend_from_slice(format!("│\x1b[2m{text}\x1b[0m│").as_bytes());
    }

    let query_y = y + 2 + list_shown + preview_shown;
    move_to(&mut buf, query_y, x);
    let prompt = format!("> {query}");
    buf.extend_from_slice(format!("│{prompt:<inner$}│").as_bytes());
    frame_bottom(&mut buf, x, y + height - 1, width);

    move_to(&mut buf, query_y, x + 3 + query.chars().count() as u16);
    buf.extend_from_slice(b"\x1b[?25h");

    let _ = stdout.write_all(&buf);
    let _ = stdout.flush();
}

/// The tail of a captured screen: its last `max_rows` non-blank-trailing
/// lines, each padded/truncated to `width`, so the preview hugs the most
/// recent output.
fn preview_lines(content: &str, max_rows: usize, width: usize) -> Vec<String> {
    let mut lines: Vec<&str> = content.lines().collect();
    while lines.last().is_some_and(|line| line.trim().is_empty()) {
        lines.pop();
    }
    let start = lines.len().saturating_sub(max_rows);
    lines[start..].iter().map(|line| fit(line, width)).collect()
}

/// `● name  status  session:window.pane  dir`, the marker colored by how
/// urgently the agent wants attention.
fn agent_line(agent: &AgentEntry, inner: usize) -> String {
    let (color, marker) = match agent.status {
        AgentStatus::Waiting => ("\x1b[33m", '●'),
        AgentStatus::Busy => ("\x1b[31m", '●'),
        AgentStatus::Idle => ("\x1b[32m", '○'),
    };
    let location = if agent.window == 0 {
        format!("{}:popup", agent.session)
    } else {
        format!("{}:{}.{}", agent.session, agent.window, agent.pane)
    };
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_millis() as u64)
        .unwrap_or(0);
    let age = timefmt::humanize_secs(now_ms.saturating_sub(agent.started_at_ms) / 1000);
    let line = format!(
        " {marker} {name:<14} {status:<8} {age:>4}  {location:<18} {cwd}",
        name = truncate(&agent.name, 14),
        status = agent.status.label(),
        cwd = tilde(&agent.cwd),
    );
    // The colored marker sits outside the width budget's plain fitting, so
    // color the leading marker and fit the rest to the inner width.
    format!(
        "{color}{}\x1b[0m{}",
        marker_prefix(&line),
        fit_rest(&line, inner)
    )
}

/// The " ● " prefix (space, marker, space) rendered in the status color.
fn marker_prefix(line: &str) -> String {
    line.chars().take(3).collect()
}

/// The line past its 3-char marker prefix, fit to the remaining width.
fn fit_rest(line: &str, inner: usize) -> String {
    let rest: String = line.chars().skip(3).collect();
    fit(&rest, inner.saturating_sub(3))
}

fn tilde(path: &str) -> String {
    match std::env::var("HOME") {
        Ok(home) if !home.is_empty() && path.starts_with(&home) => path.replacen(&home, "~", 1),
        _ => path.to_string(),
    }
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

/// A labelled divider between the agent list and the preview.
fn frame_divider(buf: &mut Vec<u8>, x: u16, y: u16, width: u16, label: &str) {
    move_to(buf, y, x);
    let inner = (width - 2) as usize;
    let label = format!(" {label} ");
    let dashes = inner.saturating_sub(label.chars().count() + 1);
    buf.extend_from_slice(format!("├─{label}{}┤", "─".repeat(dashes)).as_bytes());
}

fn move_to(buf: &mut Vec<u8>, row: u16, col: u16) {
    buf.extend_from_slice(format!("\x1b[{};{}H", row + 1, col + 1).as_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent(name: &str, session: &str, cwd: &str, status: AgentStatus) -> AgentEntry {
        AgentEntry {
            session: session.into(),
            window: 1,
            pane: 1,
            name: name.into(),
            status,
            cwd: cwd.into(),
            started_at_ms: 0,
        }
    }

    #[test]
    fn filter_matches_name_session_or_cwd() {
        let agents = vec![
            agent("claude", "backend", "/home/x/api", AgentStatus::Idle),
            agent("claude", "frontend", "/home/x/web", AgentStatus::Busy),
        ];
        assert_eq!(rows_for(&agents, "front"), vec![1], "by session");
        assert_eq!(rows_for(&agents, "api"), vec![0], "by cwd");
        assert_eq!(rows_for(&agents, "claude"), vec![0, 1], "by name");
        assert_eq!(rows_for(&agents, ""), vec![0, 1], "empty lists all");
    }

    #[test]
    fn agent_line_shows_marker_status_and_location() {
        let mut a = agent("claude", "backend", "/tmp/api", AgentStatus::Waiting);
        a.window = 2;
        a.pane = 1;
        let line = agent_line(&a, 60);
        assert!(line.contains('●'), "{line:?}");
        assert!(line.contains("\x1b[33m"), "waiting is yellow: {line:?}");
        assert!(line.contains("backend:2.1"), "location: {line:?}");
        assert!(line.contains("claude"), "{line:?}");
    }

    #[test]
    fn popup_agents_show_a_popup_location() {
        let mut a = agent("claude", "backend", "/tmp/api", AgentStatus::Idle);
        a.window = 0;
        let line = agent_line(&a, 60);
        assert!(line.contains("backend:popup"), "{line:?}");
    }

    #[test]
    fn preview_shows_the_tail_trimming_blank_lines() {
        let content = "line one\nline two\nlast\n\n\n";
        let lines = preview_lines(content, 2, 20);
        assert_eq!(lines.len(), 2, "capped to max_rows: {lines:?}");
        assert!(lines[0].starts_with("line two"), "{lines:?}");
        assert!(
            lines[1].starts_with("last"),
            "trailing blanks trimmed: {lines:?}"
        );
        assert_eq!(lines[0].chars().count(), 20, "padded to width");
    }

    #[test]
    fn preview_of_empty_output_is_empty() {
        assert!(preview_lines("", 10, 20).is_empty());
        assert!(preview_lines("\n\n  \n", 10, 20).is_empty());
    }
}
