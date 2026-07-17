//! Server-side compositing: paints pane grids, borders, and the status
//! line as escape sequences addressed to the client's full screen.

use vt100::Screen;

use super::layout::{Border, Rect, SplitDir};

/// Moves the terminal cursor to a 0-based (row, col) position.
pub fn move_to(buf: &mut Vec<u8>, row: u16, col: u16) {
    buf.extend_from_slice(format!("\x1b[{};{}H", row + 1, col + 1).as_bytes());
}

/// Starts a full repaint: reset attributes, hide the cursor, clear.
pub fn begin_full(buf: &mut Vec<u8>) {
    buf.extend_from_slice(b"\x1b[0m\x1b[?25l\x1b[2J");
}

/// Paints one pane's grid into its rectangle. Each row is erased first so
/// stale cells never leak between panes.
pub fn draw_pane(buf: &mut Vec<u8>, screen: &Screen, rect: Rect) {
    for (i, row) in screen.rows_formatted(0, rect.cols).enumerate() {
        if i as u16 >= rect.rows {
            break;
        }
        move_to(buf, rect.y + i as u16, rect.x);
        buf.extend_from_slice(b"\x1b[0m");
        buf.extend_from_slice(format!("\x1b[{}X", rect.cols).as_bytes());
        buf.extend_from_slice(&row);
    }
}

/// Draws a dim border line between sibling panes.
pub fn draw_border(buf: &mut Vec<u8>, border: &Border) {
    buf.extend_from_slice(b"\x1b[0m\x1b[2m");
    match border.dir {
        SplitDir::Vertical => {
            for i in 0..border.len {
                move_to(buf, border.y + i, border.x);
                buf.extend_from_slice("│".as_bytes());
            }
        }
        SplitDir::Horizontal => {
            move_to(buf, border.y, border.x);
            for _ in 0..border.len {
                buf.extend_from_slice("─".as_bytes());
            }
        }
    }
    buf.extend_from_slice(b"\x1b[0m");
}

/// Draws the status line: session name on the left, window tabs after it,
/// the active window marked with `*` (`*Z` while its pane is zoomed).
pub fn draw_status(
    buf: &mut Vec<u8>,
    row: u16,
    cols: u16,
    session: &str,
    windows: usize,
    active: usize,
    zoomed: bool,
) {
    let mut text = format!(" {session} ");
    for i in 0..windows {
        let marker = match (i == active, zoomed) {
            (true, true) => "*Z",
            (true, false) => "*",
            (false, _) => "",
        };
        text.push_str(&format!(" {}{}", i + 1, marker));
    }
    let mut visible: String = text.chars().take(cols as usize).collect();
    let used = visible.chars().count();
    visible.extend(std::iter::repeat_n(
        ' ',
        (cols as usize).saturating_sub(used),
    ));
    move_to(buf, row, 0);
    buf.extend_from_slice(b"\x1b[0m\x1b[7m");
    buf.extend_from_slice(visible.as_bytes());
    buf.extend_from_slice(b"\x1b[0m");
}

/// Draws a popup's frame (the rectangle *around* the content rect) with a
/// label on the top border, e.g. `╭─ ai ────╮`.
pub fn draw_popup_frame(buf: &mut Vec<u8>, rect: Rect, label: &str) {
    if rect.cols < 2 || rect.rows < 2 {
        return;
    }
    buf.extend_from_slice(b"\x1b[0m\x1b[1m");
    let inner = rect.cols - 2;
    let label: String = format!(" {label} ").chars().take(inner as usize).collect();
    let label_len = label.chars().count() as u16;

    move_to(buf, rect.y, rect.x);
    buf.extend_from_slice("╭─".as_bytes());
    buf.extend_from_slice(label.as_bytes());
    for _ in 0..inner.saturating_sub(label_len + 1) {
        buf.extend_from_slice("─".as_bytes());
    }
    buf.extend_from_slice("╮".as_bytes());

    for row in 1..rect.rows.saturating_sub(1) {
        move_to(buf, rect.y + row, rect.x);
        buf.extend_from_slice("│".as_bytes());
        move_to(buf, rect.y + row, rect.x + rect.cols - 1);
        buf.extend_from_slice("│".as_bytes());
    }

    move_to(buf, rect.y + rect.rows - 1, rect.x);
    buf.extend_from_slice("╰".as_bytes());
    for _ in 0..inner {
        buf.extend_from_slice("─".as_bytes());
    }
    buf.extend_from_slice("╯".as_bytes());
    buf.extend_from_slice(b"\x1b[0m");
}

/// Draws the copy-mode indicator in the pane's top-right corner, e.g.
/// `[copy 42]`, or `[copy 42 selecting]` once a selection is in progress.
pub fn draw_copy_badge(buf: &mut Vec<u8>, rect: Rect, offset: usize, selecting: bool) {
    let text = if selecting {
        format!("[copy {offset} selecting]")
    } else {
        format!("[copy {offset}]")
    };
    let len = text.chars().count() as u16;
    if len > rect.cols {
        return;
    }
    move_to(buf, rect.y, rect.x + rect.cols - len);
    buf.extend_from_slice(b"\x1b[0m\x1b[7m");
    buf.extend_from_slice(text.as_bytes());
    buf.extend_from_slice(b"\x1b[0m");
}

/// Draws a reverse-video overlay over a normalized selection range
/// (`start_row, start_col, end_row, end_col`, row-major order, `end_col`
/// *exclusive* — the same convention `Screen::contents_between` and
/// `copy::normalize` use) within a pane's rectangle. One row at a time,
/// reusing the same plain-text slicing `Screen::contents_between` uses
/// internally.
#[allow(clippy::too_many_arguments)]
pub fn draw_selection(
    buf: &mut Vec<u8>,
    screen: &Screen,
    rect: Rect,
    start_row: u16,
    start_col: u16,
    end_row: u16,
    end_col: u16,
) {
    let (_, cols) = screen.size();
    for row in start_row..=end_row.min(rect.rows.saturating_sub(1)) {
        let (from, to) = if row == start_row && row == end_row {
            (start_col, end_col)
        } else if row == start_row {
            (start_col, cols)
        } else if row == end_row {
            (0, end_col)
        } else {
            (0, cols)
        };
        if to <= from {
            continue;
        }
        let Some(text) = screen.rows(from, to - from).nth(row as usize) else {
            continue;
        };
        if text.is_empty() {
            continue;
        }
        move_to(buf, rect.y + row, rect.x + from);
        buf.extend_from_slice(b"\x1b[7m");
        buf.extend_from_slice(text.as_bytes());
        buf.extend_from_slice(b"\x1b[0m");
    }
}

/// Builds an OSC 9 terminal notification (`ESC ] 9 ; <message> BEL`), the
/// same terminal-native mechanism iTerm2/wezterm/kitty/foot use — it flows
/// straight through the render stream with no client-side plumbing,
/// exactly like the OSC 52 clipboard escape copy mode already sends. Any
/// embedded BEL/ESC in `message` is stripped so it can't prematurely
/// terminate or escape the sequence.
pub fn osc9_notify(message: &str) -> Vec<u8> {
    let sanitized: String = message
        .chars()
        .filter(|c| *c != '\x07' && *c != '\x1b')
        .collect();
    let mut buf = Vec::with_capacity(sanitized.len() + 8);
    buf.extend_from_slice(b"\x1b]9;");
    buf.extend_from_slice(sanitized.as_bytes());
    buf.push(0x07);
    buf
}

/// Places the terminal cursor where the active pane's cursor is and
/// mirrors that pane's cursor visibility.
pub fn place_cursor(buf: &mut Vec<u8>, screen: &Screen, rect: Rect) {
    let (row, col) = screen.cursor_position();
    move_to(
        buf,
        rect.y + row.min(rect.rows.saturating_sub(1)),
        rect.x + col.min(rect.cols.saturating_sub(1)),
    );
    if screen.hide_cursor() {
        buf.extend_from_slice(b"\x1b[?25l");
    } else {
        buf.extend_from_slice(b"\x1b[?25h");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(bytes: &[u8]) -> String {
        String::from_utf8_lossy(bytes).into_owned()
    }

    #[test]
    fn move_to_is_one_based() {
        let mut buf = Vec::new();
        move_to(&mut buf, 0, 0);
        assert_eq!(render(&buf), "\x1b[1;1H");
    }

    #[test]
    fn draw_pane_positions_rows_inside_rect() {
        let mut parser = vt100::Parser::new(3, 10, 0);
        parser.process(b"hi there");
        let rect = Rect {
            x: 5,
            y: 2,
            cols: 10,
            rows: 3,
        };
        let mut buf = Vec::new();
        draw_pane(&mut buf, parser.screen(), rect);
        let out = render(&buf);
        assert!(
            out.contains("\x1b[3;6H"),
            "first row at rect origin: {out:?}"
        );
        assert!(out.contains("hi there"), "{out:?}");
    }

    #[test]
    fn status_line_marks_active_window() {
        let mut buf = Vec::new();
        draw_status(&mut buf, 23, 40, "main", 3, 1, false);
        let out = render(&buf);
        assert!(out.contains(" main "), "{out:?}");
        assert!(out.contains("2*"), "{out:?}");
        assert!(!out.contains("1*"), "{out:?}");
    }

    #[test]
    fn status_line_marks_zoom() {
        let mut buf = Vec::new();
        draw_status(&mut buf, 23, 40, "main", 2, 0, true);
        assert!(render(&buf).contains("1*Z"), "{:?}", render(&buf));
    }

    #[test]
    fn copy_badge_sits_at_top_right_and_marks_selection() {
        let mut buf = Vec::new();
        let rect = Rect {
            x: 0,
            y: 0,
            cols: 40,
            rows: 10,
        };
        draw_copy_badge(&mut buf, rect, 7, false);
        let out = render(&buf);
        // "[copy 7]" is 8 chars → starts at column 33 (1-based).
        assert!(out.contains("\x1b[1;33H"), "{out:?}");
        assert!(out.contains("[copy 7]"), "{out:?}");

        let mut buf = Vec::new();
        draw_copy_badge(&mut buf, rect, 7, true);
        assert!(render(&buf).contains("[copy 7 selecting]"));
    }

    #[test]
    fn draw_selection_covers_full_middle_rows_and_partial_ends() {
        let mut parser = vt100::Parser::new(4, 10, 0);
        parser.process(b"0123456789\r\nabcdefghij\r\nZYXWVUTSRQ\r\nqwertyuiop");
        let rect = Rect {
            x: 0,
            y: 0,
            cols: 10,
            rows: 4,
        };
        let mut buf = Vec::new();
        // Select from (0, 5) to (2, 3) inclusive: partial first row, full
        // middle row, partial last row. end_col is exclusive (4, not 3),
        // matching copy::normalize's convention.
        draw_selection(&mut buf, parser.screen(), rect, 0, 5, 2, 4);
        let out = render(&buf);
        assert!(out.contains("56789"), "{out:?}"); // "56789" from row 0
        assert!(out.contains("abcdefghij"), "{out:?}"); // whole middle row
        assert!(out.contains("ZYXW"), "{out:?}"); // "ZYXW" from row 2
        assert!(
            !out.contains("qwertyuiop"),
            "row 3 must be untouched: {out:?}"
        );
    }

    #[test]
    fn draw_selection_handles_a_single_row() {
        let mut parser = vt100::Parser::new(2, 10, 0);
        parser.process(b"abcdefghij");
        let rect = Rect {
            x: 0,
            y: 0,
            cols: 10,
            rows: 2,
        };
        let mut buf = Vec::new();
        // Cols 2..=4 inclusive ("cde"); end_col exclusive is 5.
        draw_selection(&mut buf, parser.screen(), rect, 0, 2, 0, 5);
        let out = render(&buf);
        assert!(out.contains("cde"), "{out:?}");
        assert!(!out.contains("abcdefghij"), "{out:?}");
    }

    #[test]
    fn popup_frame_has_corners_and_label() {
        let mut buf = Vec::new();
        let rect = Rect {
            x: 10,
            y: 5,
            cols: 40,
            rows: 12,
        };
        draw_popup_frame(&mut buf, rect, "ai");
        let out = render(&buf);
        assert!(out.contains("╭─ ai "), "{out:?}");
        assert!(out.contains('╮'), "{out:?}");
        assert!(out.contains('╰'), "{out:?}");
        assert!(out.contains('╯'), "{out:?}");
        assert!(out.contains("\x1b[6;11H"), "top-left position: {out:?}");
    }

    #[test]
    fn cursor_follows_pane_offset() {
        let mut parser = vt100::Parser::new(3, 10, 0);
        parser.process(b"ab");
        let rect = Rect {
            x: 5,
            y: 2,
            cols: 10,
            rows: 3,
        };
        let mut buf = Vec::new();
        place_cursor(&mut buf, parser.screen(), rect);
        // Pane cursor is at (0, 2); on screen that is row 2, col 7 → "3;8H".
        assert!(render(&buf).contains("\x1b[3;8H"));
    }

    #[test]
    fn osc9_notify_wraps_the_message() {
        assert_eq!(
            osc9_notify("agent needs you"),
            b"\x1b]9;agent needs you\x07"
        );
    }

    #[test]
    fn osc9_notify_strips_embedded_control_bytes() {
        let seq = osc9_notify("break\x07out\x1bhere");
        assert_eq!(seq, b"\x1b]9;breakouthere\x07");
    }
}
