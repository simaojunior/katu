//! Rendering: builds one full ANSI frame as bytes, switcher-style. No
//! terminal calls here — geometry comes in, bytes go out, so tests can
//! assert on exactly what would hit the screen.

use crate::palette::{fg, MATA, OCRE, PALHA, URUCUM};

use super::app::{App, Mode};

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
    let mut frame = String::new();
    frame.push_str(CLEAR);
    frame.push_str(&frame_top(" katu http ", width));
    frame.push_str(&url_row(app, width));
    for _ in 0..rows.saturating_sub(3) {
        frame.push_str(&empty_row(width));
    }
    frame.push_str(&frame_bottom(" i edit · enter commit · q quit ", width));
    // Reset last so styling never leaks past our frame.
    frame.push_str(RESET);
    frame.into_bytes()
}

/// The URL line: label plus either the committed value or the live
/// editor buffer with a reverse-video cursor cell.
fn url_row(app: &App, width: usize) -> String {
    let inner = width.saturating_sub(4);
    let content = match &app.mode {
        Mode::Normal => {
            if app.url.is_empty() {
                format!("{}url  {}(press i to type){RESET}", fg(PALHA), fg(MATA))
            } else {
                format!("{}url  {}{}{RESET}", fg(MATA), fg(PALHA), fit(&app.url, inner - 5))
            }
        }
        Mode::Edit(editor) => {
            let mut line = format!("{}url  {}", fg(URUCUM), fg(PALHA));
            for (index, ch) in editor.buffer.chars().chain(std::iter::once(' ')).enumerate() {
                if index == editor.cursor {
                    line.push_str(&format!("{REVERSE}{ch}{RESET}"));
                    line.push_str(&fg(PALHA));
                } else {
                    line.push(ch);
                }
            }
            line.push_str(RESET);
            line
        }
    };
    boxed_row(&content, visible_width(&content), width)
}

fn empty_row(width: usize) -> String {
    boxed_row("", 0, width)
}

/// Wraps content in the frame's side borders, padding to `width` cells.
/// `content_cells` is the content's *visible* width — the caller knows
/// it, and counting SGR-laden strings here would just re-derive it.
fn boxed_row(content: &str, content_cells: usize, width: usize) -> String {
    let pad = width.saturating_sub(content_cells + 4);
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
    use super::*;

    fn rendered(app: &App) -> String {
        String::from_utf8(draw(app, 80, 24)).expect("frames are valid UTF-8")
    }

    #[test]
    fn frame_shows_title_and_hint_line() {
        let text = rendered(&App::new());
        assert!(text.contains(" katu http "), "missing title: {text}");
        assert!(text.contains("i edit"), "missing hints: {text}");
    }

    #[test]
    fn empty_url_shows_a_prompt_in_mata() {
        let text = rendered(&App::new());
        assert!(text.contains("(press i to type)"));
        assert!(text.contains(&fg(MATA)));
    }

    #[test]
    fn committed_url_is_rendered_in_palha() {
        let mut app = App::new();
        app.url = "http://localhost:8000/users".into();
        let text = rendered(&app);
        assert!(text.contains("http://localhost:8000/users"));
        assert!(text.contains(&fg(PALHA)));
    }

    #[test]
    fn tiny_terminal_degrades_to_a_notice() {
        let bytes = draw(&App::new(), 20, 5);
        let text = String::from_utf8(bytes).expect("frames are valid UTF-8");
        assert!(text.contains("terminal too small"));
        assert!(!text.contains('│'), "no frame parts in the fallback");
    }

    #[test]
    fn long_urls_truncate_instead_of_wrapping() {
        let mut app = App::new();
        app.url = "x".repeat(200);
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
