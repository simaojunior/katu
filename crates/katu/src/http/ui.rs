//! Rendering: builds one full ANSI frame as bytes, switcher-style. No
//! terminal calls here — geometry comes in, bytes go out, so tests can
//! assert on exactly what would hit the screen.

use crate::palette::{fg, MATA, OCRE, PALHA, URUCUM};

use super::app::{App, EditTarget, Focus, Mode};
use super::editor::Editor;

/// Below this the frame degrades into a single notice line instead of
/// wrapping mid-glyph (same policy as the onboarding logo).
pub const MIN_COLS: u16 = 40;
pub const MIN_ROWS: u16 = 8;

const CLEAR: &str = "\x1b[2J\x1b[H";
const RESET: &str = "\x1b[0m";
const REVERSE: &str = "\x1b[7m";

pub fn draw(app: &App, cols: u16, rows: u16) -> Vec<u8> {
    if cols < MIN_COLS || rows < MIN_ROWS {
        return format!("{CLEAR}{}katu http: terminal too small{RESET}", fg(OCRE)).into_bytes();
    }
    let width = cols as usize;
    let budget = rows as usize - 2;
    let mut lines = vec![request_line(app, width)];
    for index in 0..app.request.headers.len() {
        lines.push(header_row(app, index, width));
    }
    lines.push(body_row(app, width));
    lines.truncate(budget);
    let filler = budget - lines.len();

    let mut frame = String::from(CLEAR);
    frame.push_str(&frame_top(" katu http ", width));
    for line in &lines {
        frame.push_str(line);
    }
    for gap in 0..filler {
        // The notice sits on the last empty row, right above the hints.
        match app.notice.as_deref() {
            Some(notice) if gap == filler - 1 => {
                frame.push_str(&boxed_row(
                    &format!("{}{}{RESET}", fg(URUCUM), fit(notice, width - 4)),
                    width,
                ));
            }
            _ => frame.push_str(&boxed_row("", width)),
        }
    }
    frame.push_str(&frame_bottom(
        " j/k move · i edit · a header · d delete · b body · q quit ",
        width,
    ));
    frame.push_str(RESET);
    frame.into_bytes()
}

/// Method and URL share the first row; each is its own focus target.
fn request_line(app: &App, width: usize) -> String {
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

fn header_row(app: &App, index: usize, width: usize) -> String {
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
    boxed_row(&format!("  {}", focusable(&joined, fg(PALHA), focused)), width)
}

fn body_row(app: &App, width: usize) -> String {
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

/// Paints `text` in `color`, reverse-video when it holds the focus.
fn focusable(text: &str, color: String, focused: bool) -> String {
    if focused {
        format!("{color}{REVERSE}{text}{RESET}")
    } else {
        format!("{color}{text}{RESET}")
    }
}

/// Live editor content with a reverse-video cursor cell.
fn editor_span(editor: &Editor) -> String {
    let mut span = fg(PALHA);
    for (index, ch) in editor
        .buffer
        .chars()
        .chain(std::iter::once(' '))
        .enumerate()
    {
        if index == editor.cursor {
            span.push_str(REVERSE);
            span.push(ch);
            span.push_str(RESET);
            span.push_str(&fg(PALHA));
        } else {
            span.push(ch);
        }
    }
    span.push_str(RESET);
    span
}

/// Wraps content in the frame's side borders, padding to `width` cells.
fn boxed_row(content: &str, width: usize) -> String {
    let pad = width.saturating_sub(visible_width(content) + 4);
    format!(
        "{}│{RESET} {content}{}{}│{RESET}\r\n",
        fg(MATA),
        " ".repeat(pad + 1),
        fg(MATA),
    )
}

fn frame_top(title: &str, width: usize) -> String {
    let dashes = width.saturating_sub(title.chars().count() + 3);
    format!(
        "{}╭─{}{title}{}{}╮{RESET}\r\n",
        fg(MATA),
        fg(PALHA),
        fg(MATA),
        "─".repeat(dashes),
    )
}

fn frame_bottom(hint: &str, width: usize) -> String {
    let hint = fit(hint, width.saturating_sub(4));
    let dashes = width.saturating_sub(hint.chars().count() + 3);
    format!(
        "{}╰─{}{hint}{}{}╯{RESET}",
        fg(MATA),
        fg(OCRE),
        fg(MATA),
        "─".repeat(dashes),
    )
}

/// Truncates to `max` characters with a `…` marker.
fn fit(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// Character-cell width of a string, ignoring SGR escape sequences.
fn visible_width(text: &str) -> usize {
    let mut cells = 0;
    let mut in_escape = false;
    for ch in text.chars() {
        if in_escape {
            if ch == 'm' {
                in_escape = false;
            }
        } else if ch == '\x1b' {
            in_escape = true;
        } else {
            cells += 1;
        }
    }
    cells
}

#[cfg(test)]
mod tests {
    use super::super::app::App;
    use super::super::model::Method;
    use super::*;

    fn rendered(app: &App) -> String {
        String::from_utf8(draw(app, 80, 24)).expect("frames are valid UTF-8")
    }

    #[test]
    fn frame_shows_title_method_and_hint_line() {
        let text = rendered(&App::new());
        assert!(text.contains(" katu http "), "missing title: {text}");
        assert!(text.contains("GET"), "missing method: {text}");
        assert!(text.contains("j/k move"), "missing hints: {text}");
    }

    #[test]
    fn header_rows_render_name_and_value() {
        let mut app = App::new();
        app.request.headers = vec![("authorization".into(), "Bearer {{token}}".into())];
        let text = rendered(&app);
        assert!(text.contains("authorization: Bearer {{token}}"));
    }

    #[test]
    fn focused_method_renders_reverse_video() {
        let mut app = App::new();
        app.focus = Focus::Method;
        let text = rendered(&app);
        assert!(text.contains(&format!("{}{REVERSE}GET", fg(OCRE))));
    }

    #[test]
    fn body_row_greys_out_for_bodyless_methods() {
        let mut app = App::new();
        app.request.body = Some("{}".into());
        let text = rendered(&app);
        assert!(text.contains("(not sent for GET)"));
        app.request.method = Method::Post;
        let text = rendered(&app);
        assert!(text.contains("· 2 B"));
    }

    #[test]
    fn notice_renders_in_urucum_above_the_hints() {
        let mut app = App::new();
        app.notice = Some("unresolved: {{token}}".into());
        let text = rendered(&app);
        assert!(text.contains(&format!("{}unresolved: {{{{token}}}}", fg(URUCUM))));
    }

    #[test]
    fn tiny_terminal_degrades_to_a_notice() {
        let text = String::from_utf8(draw(&App::new(), 20, 5)).expect("valid UTF-8");
        assert!(text.contains("terminal too small"));
        assert!(!text.contains('│'), "no frame parts in the fallback");
    }

    #[test]
    fn long_urls_truncate_instead_of_wrapping() {
        let mut app = App::new();
        app.request.url = "x".repeat(200);
        let text = rendered(&app);
        assert!(text.contains('…'));
        for line in text.lines() {
            assert!(
                visible_width(line) <= 80,
                "line wider than the terminal: {line}"
            );
        }
    }
}
