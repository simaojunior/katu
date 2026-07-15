//! The response block: a separator, a one-line status summary (which
//! doubles as the spinner and error line), and the scrollable body or
//! header listing.

use crate::palette::{fg, MATA, OCRE, PALHA, URUCUM};

use super::super::app::{App, Focus, Mode, ResponseView};
use super::{boxed_row, fit, RESET, REVERSE};

const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

/// `├─ response ─…─┤`, with the label reversed while the pane has focus.
pub(super) fn separator(app: &App, width: usize) -> String {
    let label = " response ";
    let marker = if app.focus == Focus::Response {
        REVERSE
    } else {
        ""
    };
    let dashes = width.saturating_sub(label.chars().count() + 3);
    format!(
        "{}├─{}{marker}{label}{RESET}{}{}┤{RESET}\r\n",
        fg(MATA),
        fg(PALHA),
        fg(MATA),
        "─".repeat(dashes),
    )
}

/// One line that always tells the current story: an error notice, the
/// in-flight spinner, the landed status summary, or an idle hint.
pub(super) fn status_row(app: &App, width: usize) -> String {
    let content = if let Some(notice) = &app.notice {
        format!("{}{}{RESET}", fg(URUCUM), fit(notice, width - 4))
    } else if let Mode::InFlight { started } = &app.mode {
        let elapsed = started.elapsed();
        let frame = SPINNER[(elapsed.as_millis() / 100) as usize % SPINNER.len()];
        format!(
            "{}{frame} sending · {:.1}s {}· esc cancels{RESET}",
            fg(OCRE),
            elapsed.as_secs_f32(),
            fg(MATA),
        )
    } else if let Some(response) = &app.response {
        let color = match response.status {
            200..=299 => fg(MATA),
            300..=399 => fg(OCRE),
            _ => fg(URUCUM),
        };
        format!(
            "{color}{} {}{RESET} {}· {} ms · {}{}{RESET}",
            response.status,
            response.status_text,
            fg(MATA),
            response.duration_ms,
            response.size_label(),
            view_suffix(app.response_view),
        )
    } else {
        format!("{}(no response yet — press s to send){RESET}", fg(MATA))
    };
    boxed_row(&content, width)
}

fn view_suffix(view: ResponseView) -> &'static str {
    match view {
        ResponseView::Body => "",
        ResponseView::Headers => " · headers",
    }
}

/// The scrolled window of body (or header) lines that fits in `avail`.
pub(super) fn body_rows(app: &App, width: usize, avail: usize) -> Vec<String> {
    let Some(response) = &app.response else {
        return Vec::new();
    };
    let lines: Vec<String> = match app.response_view {
        ResponseView::Body => response
            .body_text()
            .lines()
            .map(|line| line.to_owned())
            .collect(),
        ResponseView::Headers => response
            .headers
            .iter()
            .map(|(name, value)| format!("{name}: {value}"))
            .collect(),
    };
    lines
        .iter()
        .skip(app.response_scroll)
        .take(avail)
        .map(|line| {
            boxed_row(
                &format!("{}{}{RESET}", fg(PALHA), fit(line, width.saturating_sub(4))),
                width,
            )
        })
        .collect()
}
