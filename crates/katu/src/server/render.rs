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

/// Draws the scrollback indicator in the pane's top-right corner, e.g.
/// `[scroll 42]`.
pub fn draw_scroll_badge(buf: &mut Vec<u8>, rect: Rect, offset: usize) {
    let text = format!("[scroll {offset}]");
    let len = text.chars().count() as u16;
    if len > rect.cols {
        return;
    }
    move_to(buf, rect.y, rect.x + rect.cols - len);
    buf.extend_from_slice(b"\x1b[0m\x1b[7m");
    buf.extend_from_slice(text.as_bytes());
    buf.extend_from_slice(b"\x1b[0m");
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
    fn scroll_badge_sits_at_top_right() {
        let mut buf = Vec::new();
        let rect = Rect {
            x: 0,
            y: 0,
            cols: 40,
            rows: 10,
        };
        draw_scroll_badge(&mut buf, rect, 7);
        let out = render(&buf);
        // "[scroll 7]" is 10 chars → starts at column 31 (1-based).
        assert!(out.contains("\x1b[1;31H"), "{out:?}");
        assert!(out.contains("[scroll 7]"), "{out:?}");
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
}
