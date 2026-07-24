//! The Claude plan-usage popup: a bordered box the client draws itself, the
//! same native, dependency-free approach as the agent picker and switcher.
//! It shows each rate-limit window (5-hour, weekly, …) as a utilization bar,
//! or explains why the reading is unavailable, and dismisses on Esc / Enter /
//! q / Ctrl-C.

use std::io::Write;

use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};

use crate::claude_usage::{UsageError, UsageSnapshot};

const BAR_WIDTH: usize = 16;

/// Draws the popup and blocks until the user dismisses it. Raw mode and the
/// alternate screen are already active for the attached client's lifetime;
/// reattaching to the session afterwards repaints over the popup.
pub fn show(outcome: &Result<UsageSnapshot, UsageError>) {
    let mut stdout = std::io::stdout();
    loop {
        let (cols, rows) = crossterm::terminal::size().unwrap_or((80, 24));
        let buffer = render(outcome, cols, rows);
        let _ = stdout.write_all(&buffer);
        let _ = stdout.flush();

        let Ok(event) = event::read() else { return };
        let Event::Key(key) = event else { continue };
        if key.kind == KeyEventKind::Release {
            continue;
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q') => return,
            KeyCode::Char('c') if ctrl => return,
            _ => {}
        }
    }
}

/// Builds the popup's ANSI byte buffer, centered in a `cols`×`rows` terminal.
fn render(outcome: &Result<UsageSnapshot, UsageError>, cols: u16, rows: u16) -> Vec<u8> {
    let width = cols.clamp(40, 72);
    let inner = (width - 2) as usize;
    let lines = content_lines(outcome, inner);
    // top frame + body lines + footer + bottom frame.
    let height = lines.len() as u16 + 3;
    let x = cols.saturating_sub(width) / 2;
    let y = rows.saturating_sub(height) / 2;

    let mut buf = Vec::with_capacity(2048);
    buf.extend_from_slice(b"\x1b[?25l\x1b[0m");

    frame_top(&mut buf, x, y, width, "claude usage");
    for (row, line) in lines.iter().enumerate() {
        move_to(&mut buf, y + 1 + row as u16, x);
        buf.extend_from_slice(format!("│{line}│").as_bytes());
    }
    let footer_y = y + 1 + lines.len() as u16;
    move_to(&mut buf, footer_y, x);
    let footer = fit(" esc / q to close", inner);
    buf.extend_from_slice(format!("│\x1b[2m{footer}\x1b[0m│").as_bytes());
    frame_bottom(&mut buf, x, footer_y + 1, width);
    buf
}

fn content_lines(outcome: &Result<UsageSnapshot, UsageError>, inner: usize) -> Vec<String> {
    match outcome {
        Ok(snapshot) => snapshot_lines(snapshot, inner),
        Err(error) => error_lines(error, inner),
    }
}

fn snapshot_lines(snapshot: &UsageSnapshot, inner: usize) -> Vec<String> {
    let plan = snapshot.plan_label.as_deref().unwrap_or("Claude");
    let mut lines = vec![fit(&format!(" Plan: {plan}"), inner)];
    if snapshot.windows.is_empty() {
        lines.push(fit(" no active limits reported", inner));
        return lines;
    }
    for window in &snapshot.windows {
        lines.push(fit(&format!(" {}", window.label), inner));
        let mut detail = format!(
            "   {} {:>3.0}%",
            bar(window.used_percent),
            window.used_percent
        );
        if let Some(resets_at) = &window.resets_at {
            detail.push_str(&format!("  resets {resets_at}"));
        }
        lines.push(fit(&detail, inner));
    }
    lines
}

fn error_lines(error: &UsageError, inner: usize) -> Vec<String> {
    let mut lines = wrap(&error.to_string(), inner);
    // A specific next-step where one exists, else a generic retry nudge for
    // the transient failures.
    let follow_up = hint(error).or_else(|| {
        error
            .is_recoverable()
            .then_some("This is usually temporary — reopen the popup to retry.")
    });
    if let Some(follow_up) = follow_up {
        lines.push(fit("", inner));
        lines.extend(wrap(follow_up, inner));
    }
    lines
}

/// A next-step for the errors the user can act on; `None` for the transient
/// ones (rate limit, network, server, malformed) where "try again" is implied.
fn hint(error: &UsageError) -> Option<&'static str> {
    match error {
        UsageError::Disabled => {
            Some("Set usage_panel = true under [ai] in ~/.config/katu/katu.toml.")
        }
        UsageError::NotSignedIn | UsageError::TokenExpired | UsageError::Unauthorized => {
            Some("Run `claude` in a pane and sign in, then reopen this popup.")
        }
        UsageError::RateLimited
        | UsageError::Network(_)
        | UsageError::Server(_)
        | UsageError::Malformed => None,
    }
}

/// `▓` for the filled fraction, `░` for the rest; both are one column wide.
fn bar(percent: f64) -> String {
    let filled = ((percent.clamp(0.0, 100.0) / 100.0) * BAR_WIDTH as f64).round() as usize;
    let filled = filled.min(BAR_WIDTH);
    let mut bar = String::with_capacity(BAR_WIDTH * 3);
    bar.extend(std::iter::repeat_n('▓', filled));
    bar.extend(std::iter::repeat_n('░', BAR_WIDTH - filled));
    bar
}

/// Word-wraps `text` into `inner`-wide lines, each leading-space-indented and
/// padded, so an error message never spills past the frame.
fn wrap(text: &str, inner: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current = String::from(" ");
    for word in text.split_whitespace() {
        if current.chars().count() + word.chars().count() + 1 > inner && current.trim() != "" {
            lines.push(fit(&current, inner));
            current = String::from(" ");
        }
        current.push_str(word);
        current.push(' ');
    }
    if current.trim() != "" {
        lines.push(fit(&current, inner));
    }
    if lines.is_empty() {
        lines.push(fit("", inner));
    }
    lines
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
    use crate::claude_usage::UsageWindow;

    fn text(outcome: &Result<UsageSnapshot, UsageError>, cols: u16) -> String {
        String::from_utf8(render(outcome, cols, 24)).expect("valid utf-8")
    }

    #[test]
    fn renders_plan_windows_with_bars_percent_and_reset() {
        let snapshot = UsageSnapshot {
            plan_label: Some("Max".into()),
            windows: vec![UsageWindow {
                label: "5h limit".into(),
                used_percent: 42.0,
                resets_at: Some("2026-07-24T20:00:00Z".into()),
            }],
        };
        let out = text(&Ok(snapshot), 80);
        assert!(out.contains("Plan: Max"), "{out}");
        assert!(out.contains("5h limit"), "{out}");
        assert!(out.contains("42%"), "{out}");
        assert!(
            out.contains('▓') && out.contains('░'),
            "a bar is drawn: {out}"
        );
        assert!(out.contains("resets 2026-07-24T20:00:00Z"), "{out}");
        assert!(out.contains("esc / q to close"), "footer: {out}");
    }

    #[test]
    fn renders_the_no_limits_case() {
        let snapshot = UsageSnapshot {
            plan_label: None,
            windows: vec![],
        };
        let out = text(&Ok(snapshot), 80);
        assert!(out.contains("Plan: Claude"), "falls back to a generic plan");
        assert!(out.contains("no active limits reported"), "{out}");
    }

    #[test]
    fn error_shows_message_and_actionable_hint() {
        let out = text(&Err(UsageError::TokenExpired), 80);
        assert!(out.contains("expired"), "{out}");
        assert!(out.contains("Run `claude`"), "hint: {out}");
    }

    #[test]
    fn disabled_error_points_at_the_config_flag() {
        let out = text(&Err(UsageError::Disabled), 80);
        assert!(out.contains("usage_panel"), "{out}");
    }

    #[test]
    fn transient_error_offers_a_retry_nudge() {
        let out = text(&Err(UsageError::RateLimited), 80);
        assert!(out.contains("rate limiting"), "{out}");
        assert!(out.contains("reopen the popup to retry"), "{out}");
    }

    #[test]
    fn bar_fills_proportionally() {
        assert_eq!(bar(0.0).matches('▓').count(), 0);
        assert_eq!(bar(0.0).matches('░').count(), BAR_WIDTH);
        assert_eq!(bar(100.0).matches('▓').count(), BAR_WIDTH);
        assert_eq!(bar(100.0).matches('░').count(), 0);
        let half = bar(50.0);
        assert_eq!(half.matches('▓').count(), BAR_WIDTH / 2);
        assert_eq!(
            half.matches('▓').count() + half.matches('░').count(),
            BAR_WIDTH
        );
    }

    #[test]
    fn a_narrow_terminal_still_renders_without_panicking() {
        let snapshot = UsageSnapshot {
            plan_label: Some("Max".into()),
            windows: vec![UsageWindow {
                label: "Weekly (Opus)".into(),
                used_percent: 30.0,
                resets_at: Some("2026-07-28T00:00:00Z".into()),
            }],
        };
        // Degrade gracefully at the clamp floor rather than wrapping mid-glyph.
        let out = text(&Ok(snapshot), 20);
        assert!(out.contains("Plan: Max"), "{out}");
        assert!(out.contains('╭') && out.contains('╯'), "framed: {out}");
    }
}
