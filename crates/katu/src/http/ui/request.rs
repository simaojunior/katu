//! The editable request block: a labelled row per field (method, url,
//! each header, body). Each row is its own focus target; the focused
//! value is painted in the theme accent so focus is always visible —
//! even on an empty url, where a dim placeholder would otherwise hide it.

use crate::palette::{fg, MATA, OCRE, PALHA};

use super::super::app::{App, EditTarget, Focus, Mode};
use super::{boxed_row, editor_span, fit, focusable, RESET};

/// Width of the left label gutter; every value lines up past it.
const GUTTER: usize = 8;

/// `label   value` — the label dim in the gutter, the value already
/// colored by its caller.
fn field_row(label: &str, value: &str, width: usize) -> String {
    let pad = " ".repeat(GUTTER.saturating_sub(label.chars().count()));
    boxed_row(&format!("{}{label}{RESET}{pad}{value}", fg(MATA)), width)
}

pub(super) fn method_row(app: &App, width: usize) -> String {
    let focused = app.focus == Focus::Method && app.mode == Mode::Normal;
    let value = focusable(app.request.method.as_str(), fg(OCRE), focused, app.accent);
    field_row("method", &value, width)
}

pub(super) fn url_row(app: &App, width: usize) -> String {
    let focused = app.focus == Focus::Url && app.mode == Mode::Normal;
    let value = match &app.mode {
        Mode::Edit {
            target: EditTarget::Url,
            editor,
        } => editor_span(editor),
        _ if app.request.url.is_empty() => placeholder(app, "type a url", focused),
        _ => focusable(
            &fit(&app.request.url, width.saturating_sub(GUTTER + 6)),
            fg(PALHA),
            focused,
            app.accent,
        ),
    };
    field_row("url", &value, width)
}

pub(super) fn header_row(app: &App, index: usize, width: usize) -> String {
    if let Mode::Edit {
        target: EditTarget::Header(editing),
        editor,
    } = &app.mode
    {
        if *editing == index {
            return field_row("header", &editor_span(editor), width);
        }
    }
    let (name, value) = &app.request.headers[index];
    let joined = fit(
        &format!("{name}: {value}"),
        width.saturating_sub(GUTTER + 4),
    );
    let focused = app.focus == Focus::Header(index) && app.mode == Mode::Normal;
    field_row(
        "header",
        &focusable(&joined, fg(PALHA), focused, app.accent),
        width,
    )
}

pub(super) fn body_row(app: &App, width: usize) -> String {
    let focused = app.focus == Focus::Body && app.mode == Mode::Normal;
    // A greyed hint still has to show focus; take the accent when focused.
    let hint = if focused { fg(app.accent) } else { fg(MATA) };
    let summary = if !app.request.method.allows_body() {
        format!(
            "{hint}(not sent for {}){RESET}",
            app.request.method.as_str()
        )
    } else {
        match &app.request.body {
            None => format!("{hint}(press b to edit in $EDITOR){RESET}"),
            Some(body) => {
                let first_line = body.lines().next().unwrap_or_default();
                let text = focusable(
                    &fit(first_line, width.saturating_sub(GUTTER + 12)),
                    fg(PALHA),
                    focused,
                    app.accent,
                );
                format!("{text} {}· {} B{RESET}", fg(MATA), body.len())
            }
        }
    };
    field_row("body", &summary, width)
}

/// An empty field's hint. When focused it takes the accent, so focus is
/// visible even with no text to color; otherwise it stays dim.
fn placeholder(app: &App, text: &str, focused: bool) -> String {
    if focused {
        format!("{}{text}{RESET}", fg(app.accent))
    } else {
        format!("{}({text}){RESET}", fg(MATA))
    }
}
