//! The centered filterable list (history / collections / environment
//! picker), drawn *over* the main frame with absolute cursor moves —
//! the same technique as the session switcher.

use crate::palette::{fg, MATA, OCRE, PALHA};

use super::super::app::{App, OverlayKind, OverlayState};
use super::super::overlays;
use super::{fit, visible_width, RESET, REVERSE};

const MAX_WIDTH: usize = 72;
const MAX_VISIBLE: usize = 10;

pub(super) fn draw_overlay(app: &App, state: &OverlayState, cols: u16, rows: u16) -> String {
    let width = MAX_WIDTH.min(cols as usize - 4);
    let inner = width - 2;
    let items = overlays::items(app, state.kind);
    let filtered = overlays::filtered(app, state);
    let visible = MAX_VISIBLE.min(rows as usize - 6).max(1);
    // Keep the selection inside the window.
    let first = state.selected.saturating_sub(visible - 1);

    let height = visible + 3; // top border + filter row + items + bottom
    let top = (rows as usize - height) / 2;
    let left = (cols as usize - width) / 2 + 1;

    let mut out = String::new();
    let title = title(state.kind);
    out.push_str(&move_to(top, left));
    out.push_str(&format!(
        "{}╭─{}{title}{}{}╮{RESET}",
        fg(MATA),
        fg(PALHA),
        fg(MATA),
        "─".repeat(width.saturating_sub(title.chars().count() + 3)),
    ));
    out.push_str(&move_to(top + 1, left));
    out.push_str(&row(
        &format!("{}▸ {}{}{RESET}", fg(OCRE), fg(PALHA), state.filter),
        inner,
    ));
    for line in 0..visible {
        out.push_str(&move_to(top + 2 + line, left));
        let content = match filtered.get(first + line) {
            Some(&index) => {
                let marker = if first + line == state.selected {
                    REVERSE
                } else {
                    ""
                };
                format!(
                    "{}{marker}{}{RESET}",
                    fg(PALHA),
                    fit(&items[index], inner - 2),
                )
            }
            None if line == 0 && filtered.is_empty() => {
                format!("{}(nothing matches){RESET}", fg(MATA))
            }
            None => String::new(),
        };
        out.push_str(&row(&content, inner));
    }
    out.push_str(&move_to(top + 2 + visible, left));
    out.push_str(&format!(
        "{}╰{}╯{RESET}",
        fg(MATA),
        "─".repeat(width - 2),
    ));
    out
}

fn title(kind: OverlayKind) -> &'static str {
    match kind {
        OverlayKind::History => " history ",
        OverlayKind::Collections => " collections ",
        OverlayKind::EnvPicker => " environment ",
    }
}

fn row(content: &str, inner: usize) -> String {
    let pad = inner.saturating_sub(visible_width(content) + 1);
    format!(
        "{}│{RESET} {content}{}{}│{RESET}",
        fg(MATA),
        " ".repeat(pad),
        fg(MATA),
    )
}

fn move_to(top_row: usize, left_col: usize) -> String {
    format!("\x1b[{};{}H", top_row + 1, left_col)
}
