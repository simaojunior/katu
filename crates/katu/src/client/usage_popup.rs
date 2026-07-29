//! The Claude plan-usage popup: a bordered box the client draws itself, the
//! same native, dependency-free approach as the agent picker and switcher.
//! It shows each rate-limit window (5-hour, weekly, …) as a utilization bar,
//! or explains why the reading is unavailable, and dismisses on Esc / Enter /
//! q / Ctrl-C.

use std::io::Write;

use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use katu_core::timefmt;

use crate::claude_usage::{UsageError, UsageSnapshot};

const BAR_WIDTH: usize = 16;

/// Draws the popup and blocks until the user dismisses it. Raw mode and the
/// alternate screen are already active for the attached client's lifetime;
/// reattaching to the session afterwards repaints over the popup.
pub fn show(outcome: &Result<UsageSnapshot, UsageError>) {
    let mut stdout = std::io::stdout();
    loop {
        let (cols, rows) = crossterm::terminal::size().unwrap_or((80, 24));
        let buffer = render(outcome, cols, rows, timefmt::now_unix());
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
/// `now` (Unix seconds) anchors the per-window reset countdowns.
fn render(outcome: &Result<UsageSnapshot, UsageError>, cols: u16, rows: u16, now: u64) -> Vec<u8> {
    let width = cols.clamp(40, 72);
    let inner = (width - 2) as usize;
    let lines = content_lines(outcome, inner, now);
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

fn content_lines(
    outcome: &Result<UsageSnapshot, UsageError>,
    inner: usize,
    now: u64,
) -> Vec<String> {
    match outcome {
        Ok(snapshot) => snapshot_lines(snapshot, inner, now),
        Err(error) => error_lines(error, inner),
    }
}

fn snapshot_lines(snapshot: &UsageSnapshot, inner: usize, now: u64) -> Vec<String> {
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
            if let Some(label) = reset_label(resets_at, now) {
                detail.push_str(&format!("  {label}"));
            }
        }
        lines.push(fit(&detail, inner));
    }
    lines
}

/// The reset column for a window: a countdown (`resets in 3h 20m`) when the
/// stamp parses and lies ahead, the raw stamp when it can't be parsed, and
/// nothing once the window has already reset (a live reading refetches).
fn reset_label(resets_at: &str, now: u64) -> Option<String> {
    match timefmt::parse_iso8601_to_unix(resets_at) {
        Some(instant) => {
            timefmt::humanize_until(instant, now).map(|left| format!("resets in {left}"))
        }
        None => Some(format!("resets {resets_at}")),
    }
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

    // A fixed "now" so the reset countdowns render deterministically:
    // 2026-07-24T18:00:00Z, two hours before the sample window resets.
    const NOW: u64 = 1_784_916_000;

    fn text(outcome: &Result<UsageSnapshot, UsageError>, cols: u16) -> String {
        String::from_utf8(render(outcome, cols, 24, NOW)).expect("valid utf-8")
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
        assert!(out.contains("resets in 2h"), "humanized countdown: {out}");
        assert!(out.contains("esc / q to close"), "footer: {out}");
    }

    #[test]
    fn reset_label_counts_down_parses_and_hides_the_stale() {
        // A future stamp becomes a countdown from `now`.
        assert_eq!(
            reset_label("2026-07-24T20:00:00Z", NOW).as_deref(),
            Some("resets in 2h")
        );
        // An already-elapsed window shows no reset column.
        assert_eq!(reset_label("2026-07-24T17:00:00Z", NOW), None);
        // An unparseable stamp falls back to the raw value.
        assert_eq!(
            reset_label("whenever", NOW).as_deref(),
            Some("resets whenever")
        );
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
