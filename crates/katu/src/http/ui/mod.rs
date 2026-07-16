//! Rendering: builds one full ANSI frame as bytes, switcher-style. No
//! terminal calls here — geometry comes in, bytes go out, so tests can
//! assert on exactly what would hit the screen. `request` draws the
//! editable block, `response` the viewer; this module owns the frame
//! skeleton and the shared drawing helpers.

mod footer;
mod overlay;
mod request;
mod response;

use crate::palette::{fg, MATA, OCRE, PALHA};

use super::app::{App, Mode};
use super::editor::Editor;

/// Below this the frame degrades into a single notice line instead of
/// wrapping mid-glyph (same policy as the onboarding logo).
pub const MIN_COLS: u16 = 40;
pub const MIN_ROWS: u16 = 8;

pub(super) const CLEAR: &str = "\x1b[2J\x1b[H";
pub(super) const RESET: &str = "\x1b[0m";
pub(super) const REVERSE: &str = "\x1b[7m";

/// Rows the response block always claims: its separator and status row.
const RESPONSE_CHROME: usize = 2;

pub fn draw(app: &App, cols: u16, rows: u16) -> Vec<u8> {
    if cols < MIN_COLS || rows < MIN_ROWS {
        return format!("{CLEAR}{}katu http: terminal too small{RESET}", fg(OCRE)).into_bytes();
    }
    let width = cols as usize;
    let budget = rows as usize - 2;

    let mut request_rows = vec![
        request::method_row(app, width),
        request::url_row(app, width),
    ];
    for index in 0..app.request.headers.len() {
        request_rows.push(request::header_row(app, index, width));
    }
    request_rows.push(request::body_row(app, width));
    // Never let a tall header list squeeze the response out entirely.
    request_rows.truncate(budget.saturating_sub(RESPONSE_CHROME + 1));

    let avail = budget - request_rows.len() - RESPONSE_CHROME;
    let response_rows = response::body_rows(app, width, avail);

    let title = if app.active_env.is_empty() {
        " katu http ".to_owned()
    } else {
        format!(" katu http · env: {} ", app.active_env)
    };
    let mut frame = String::from(CLEAR);
    frame.push_str(&frame_top(&title, width));
    for row in &request_rows {
        frame.push_str(row);
    }
    frame.push_str(&response::separator(app, width));
    frame.push_str(&response::status_row(app, width));
    for row in &response_rows {
        frame.push_str(row);
    }
    for _ in response_rows.len()..avail {
        frame.push_str(&boxed_row("", width));
    }
    frame.push_str(&frame_bottom(
        &format!(" {} ", footer::hint(app)),
        width,
    ));
    if let Mode::Overlay(state) = &app.mode {
        frame.push_str(&overlay::draw_overlay(app, state, cols, rows));
    }
    frame.push_str(RESET);
    frame.into_bytes()
}

/// Paints `text` in `base`, or in the theme `accent` when it holds the
/// focus — a single differently-colored value is what marks focus now.
pub(super) fn focusable(text: &str, base: String, focused: bool, accent: (u8, u8, u8)) -> String {
    let color = if focused { fg(accent) } else { base };
    format!("{color}{text}{RESET}")
}

/// Live editor content with a reverse-video cursor cell.
pub(super) fn editor_span(editor: &Editor) -> String {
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
pub(super) fn boxed_row(content: &str, width: usize) -> String {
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

/// Like [`fit`], but SGR-aware: escape sequences pass through free of
/// charge, only visible cells count, and a cut always ends reset so a
/// half-open color can't bleed into the border.
pub(super) fn fit_ansi(text: &str, max: usize) -> String {
    if visible_width(text) <= max {
        return text.to_owned();
    }
    let mut out = String::new();
    let mut cells = 0;
    let mut in_escape = false;
    for ch in text.chars() {
        if in_escape {
            out.push(ch);
            in_escape = ch != 'm';
        } else if ch == '\x1b' {
            out.push(ch);
            in_escape = true;
        } else {
            if cells + 1 >= max {
                break;
            }
            out.push(ch);
            cells += 1;
        }
    }
    out.push_str(RESET);
    out.push('…');
    out
}

/// Truncates to `max` characters with a `…` marker.
pub(super) fn fit(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// Character-cell width of a string, ignoring SGR escape sequences.
pub(super) fn visible_width(text: &str) -> usize {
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
    use super::super::app::{App, Focus};
    use super::super::model::{Method, ResponseData};
    use crate::palette::URUCUM;
    use super::*;

    pub(crate) fn rendered(app: &App) -> String {
        String::from_utf8(draw(app, 80, 24)).expect("frames are valid UTF-8")
    }

    fn ok_response() -> ResponseData {
        ResponseData {
            status: 201,
            status_text: "Created".into(),
            headers: vec![("content-type".into(), "application/json".into())],
            body: b"{\"id\": 42}".to_vec(),
            truncated: false,
            duration_ms: 142,
        }
    }

    fn land(app: &mut App, response: ResponseData) {
        let generation = app.start_in_flight();
        app.apply_outcome(generation, Ok(response));
    }

    #[test]
    fn frame_shows_title_method_and_hint_line() {
        let text = rendered(&App::new());
        assert!(text.contains(" katu http "), "missing title: {text}");
        assert!(text.contains("GET"), "missing method: {text}");
        assert!(text.contains("s send"), "missing hints: {text}");
    }

    #[test]
    fn header_rows_render_name_and_value() {
        let mut app = App::new();
        app.request.headers = vec![("authorization".into(), "Bearer {{token}}".into())];
        let text = rendered(&app);
        assert!(text.contains("authorization: Bearer {{token}}"));
    }

    #[test]
    fn focused_field_takes_the_accent_color() {
        let mut app = App::new();
        app.focus = Focus::Method;
        let text = rendered(&app);
        assert!(
            text.contains(&format!("{}GET", fg(app.accent))),
            "focused method should take the accent: {text}"
        );
    }

    #[test]
    fn an_empty_focused_url_still_shows_focus() {
        let app = App::new();
        assert_eq!(app.focus, Focus::Url);
        assert!(app.request.url.is_empty());
        let text = rendered(&app);
        // The placeholder is painted in the accent, not the dim grey it
        // would fall back to when unfocused.
        assert!(
            text.contains(&format!("{}type a url", fg(app.accent))),
            "empty focused url must be visible: {text}"
        );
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
    fn notice_renders_in_urucum_on_the_status_row() {
        let mut app = App::new();
        app.notice = Some("unresolved: {{token}}".into());
        let text = rendered(&app);
        assert!(text.contains(&format!("{}unresolved: {{{{token}}}}", fg(URUCUM))));
    }

    #[test]
    fn a_landed_response_shows_status_timing_size_and_body() {
        let mut app = App::new();
        land(&mut app, ok_response());
        let text = rendered(&app);
        assert!(text.contains("201 Created"), "missing status: {text}");
        assert!(text.contains("142 ms"), "missing timing: {text}");
        assert!(text.contains("10 B"), "missing size: {text}");
        assert!(text.contains("\"id\""), "missing pretty body: {text}");
        assert!(text.contains("42"), "missing body value: {text}");
    }

    #[test]
    fn headers_view_lists_response_headers() {
        let mut app = App::new();
        land(&mut app, ok_response());
        app.response_view = super::super::app::ResponseView::Headers;
        let text = rendered(&app);
        assert!(text.contains("content-type"), "{text}");
        assert!(text.contains("application/json"), "{text}");
    }

    #[test]
    fn in_flight_shows_a_spinner() {
        let mut app = App::new();
        app.start_in_flight();
        let text = rendered(&app);
        assert!(text.contains("sending"), "missing spinner label: {text}");
    }

    #[test]
    fn scrolled_body_starts_at_the_scroll_line() {
        let mut app = App::new();
        let mut response = ok_response();
        response.headers = vec![("content-type".into(), "text/plain".into())];
        response.body = b"line-one\nline-two\nline-three".to_vec();
        land(&mut app, response);
        app.response_scroll = 2;
        let text = rendered(&app);
        assert!(text.contains("line-three"));
        assert!(!text.contains("line-one"), "scrolled-off line still shown");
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
