//! The editable request block: method + URL line, header rows, body
//! summary row.

use crate::palette::{fg, MATA, OCRE, PALHA};

use super::super::app::{App, EditTarget, Focus, Mode};
use super::{boxed_row, editor_span, fit, focusable, RESET, REVERSE};

/// Method and URL share the first row; each is its own focus target.
pub(super) fn request_line(app: &App, width: usize) -> String {
    let method = focusable(
        app.request.method.as_str(),
        fg(OCRE),
        app.focus == Focus::Method && app.mode == Mode::Normal,
    );
    let url = match &app.mode {
        Mode::Edit {
            target: EditTarget::Url,
            editor,
        } => editor_span(editor),
        _ if app.request.url.is_empty() => {
            format!("{}(press i to type a url){RESET}", fg(MATA))
        }
        _ => focusable(
            &fit(&app.request.url, width.saturating_sub(14)),
            fg(PALHA),
            app.focus == Focus::Url && app.mode == Mode::Normal,
        ),
    };
    boxed_row(&format!("{method}  {url}"), width)
}

pub(super) fn header_row(app: &App, index: usize, width: usize) -> String {
    if let Mode::Edit {
        target: EditTarget::Header(editing),
        editor,
    } = &app.mode
    {
        if *editing == index {
            return boxed_row(&format!("  {}", editor_span(editor)), width);
        }
    }
    let (name, value) = &app.request.headers[index];
    let joined = fit(&format!("{name}: {value}"), width.saturating_sub(6));
    let focused = app.focus == Focus::Header(index) && app.mode == Mode::Normal;
    boxed_row(
        &format!("  {}", focusable(&joined, fg(PALHA), focused)),
        width,
    )
}

pub(super) fn body_row(app: &App, width: usize) -> String {
    let label = format!("{}body{RESET}", fg(MATA));
    let summary = if !app.request.method.allows_body() {
        format!(
            "{}(not sent for {}){RESET}",
            fg(MATA),
            app.request.method.as_str()
        )
    } else {
        match &app.request.body {
            None => format!("{}(press b to edit in $EDITOR){RESET}", fg(MATA)),
            Some(body) => {
                let first_line = body.lines().next().unwrap_or_default();
                format!(
                    "{}{} {}· {} B{RESET}",
                    fg(PALHA),
                    fit(first_line, width.saturating_sub(20)),
                    fg(MATA),
                    body.len()
                )
            }
        }
    };
    let focused = app.focus == Focus::Body && app.mode == Mode::Normal;
    let marker = if focused { REVERSE } else { "" };
    boxed_row(&format!("{marker}{label}{marker}  {summary}"), width)
}
