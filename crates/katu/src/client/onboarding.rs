//! First-run onboarding. `katu` is built on *Kanso* — zero friction, no
//! setup wizard, no tutorial. The first time it runs with no config yet,
//! it writes one to disk (so declarative dotfile setups have something
//! real to version immediately) and prints three short lines before
//! handing off to the session — the tool introduces itself once, then
//! gets out of the way.

use std::io::{self, Write};

use katu_core::config::Config;

/// Katu's brand palette (see `server::status::katu_palette`); duplicated
/// here rather than shared, since it's five constants used on opposite
/// sides of the client/server boundary.
const URUCUM: (u8, u8, u8) = (0xc8, 0x5a, 0x3c);
const MATA: (u8, u8, u8) = (0x4a, 0x6b, 0x53);
const OCRE: (u8, u8, u8) = (0xd9, 0xa0, 0x5b);
const PALHA: (u8, u8, u8) = (0xe5, 0xdf, 0xd3);
const JENIPAPO: (u8, u8, u8) = (0x1a, 0x1c, 0x19);

fn fg(color: (u8, u8, u8)) -> String {
    let (r, g, b) = color;
    format!("\x1b[38;2;{r};{g};{b}m")
}

fn bg(color: (u8, u8, u8)) -> String {
    let (r, g, b) = color;
    format!("\x1b[48;2;{r};{g};{b}m")
}

fn line(glyph_color: (u8, u8, u8), glyph: &str, text: &str) -> String {
    format!("{}{glyph}{} {text}\x1b[0m", fg(glyph_color), fg(PALHA))
}

/// A 5×7 dot-matrix bitmap font, just enough letters to spell "KATU".
/// `#` is a lit cell, anything else is blank.
const FONT_K: [&str; 7] = ["#...#", "#..#.", "#.#..", "##...", "#.#..", "#..#.", "#...#"];
const FONT_A: [&str; 7] = ["..#..", ".#.#.", "#...#", "#####", "#...#", "#...#", "#...#"];
const FONT_T: [&str; 7] = ["#####", "..#..", "..#..", "..#..", "..#..", "..#..", "..#.."];
const FONT_U: [&str; 7] = ["#...#", "#...#", "#...#", "#...#", "#...#", "#...#", ".###."];

/// Visible-cell width of one wordmark row: 4 letters × (5 cells + 2-space
/// gap), matched by a unit test below.
const WORDMARK_WIDTH: usize = 28;

fn wordmark_row(row: usize) -> String {
    let mut cells = String::new();
    for letter in [FONT_K, FONT_A, FONT_T, FONT_U] {
        for ch in letter[row].chars() {
            cells.push(if ch == '#' { '█' } else { ' ' });
        }
        cells.push_str("  ");
    }
    format!("{}{cells}\x1b[0m", fg(PALHA))
}

/// The logo's "K" icon, reduced to what a monospace grid can actually
/// reproduce: the SVG's rounded corners and diagonal connector lines
/// have no character-cell equivalent, so this keeps the part that
/// carries the meaning — a tall Palha bar (the "1" pane) beside two
/// solid-filled panels (Mata "waiting", Urucum "active") each with its
/// terminal glyph cut into it in Jenipapo, exactly as the SVG does it
/// with `fill`-on-`fill` text. 9 cells wide, 7 rows tall, matching the
/// wordmark's height so they sit side by side.
const ICON_WIDTH: usize = 9; // bar(1) + gap(2) + panel(6)
const ICON_GAP: &str = "   "; // between the icon and the wordmark

fn icon_row(row: usize) -> String {
    let bar = format!("{}█", fg(PALHA));
    let panel = |color: (u8, u8, u8), glyph: Option<char>| -> String {
        let mut cell = bg(color);
        match glyph {
            // Bold: Jenipapo-on-Mata is only ~2.9:1 contrast (below even
            // WCAG's 3:1 large-text minimum) — the brand palette's own
            // choice, not something to override, but bold helps a small
            // glyph read clearly at that contrast.
            Some(g) => cell.push_str(&format!(" \x1b[1m{}{g}{}    ", fg(JENIPAPO), bg(color))),
            None => cell.push_str("      "),
        }
        cell.push_str("\x1b[0m");
        cell
    };
    match row {
        0 => format!("{bar}  {}", panel(MATA, None)),
        1 => format!("{bar}  {}", panel(MATA, Some('>'))),
        2 => format!("{bar}  {}", panel(MATA, None)),
        // Gap between panels; the bar keeps running through it, same as
        // the SVG's single continuous rect spanning the full height.
        3 => format!("{bar}{}\x1b[0m", " ".repeat(ICON_WIDTH - 1)),
        4 => format!("{bar}  {}", panel(URUCUM, None)),
        5 => format!("{bar}  {}", panel(URUCUM, Some('#'))),
        6 => format!("{bar}  {}", panel(URUCUM, None)),
        _ => unreachable!(),
    }
}

/// Visible width of the icon + gap + wordmark, before any centering pad.
const LOGO_WIDTH: usize = ICON_WIDTH + ICON_GAP.len() + WORDMARK_WIDTH;

/// The icon and wordmark side by side, centered in the terminal, with a
/// short accent bar underneath the wordmark echoing the logo's own
/// "waiting line + cursor" motif (Ocre, then a shorter Urucum block —
/// the one accent, spent exactly once). Perfect vector fidelity isn't
/// achievable in a character grid (no rounded corners, no diagonals,
/// no custom typeface) — this reproduces the same colors, the same two
/// cut-in glyphs, and the same layout instead.
///
/// On a terminal narrower than the logo, every row would wrap onto the
/// next physical line mid-glyph — centering math can't fix that, so
/// this skips the logo entirely rather than show something broken. The
/// three text lines that follow are narrow enough to be safe regardless.
fn print_logo(stdout: &mut impl Write, term_cols: u16) {
    if usize::from(term_cols) < LOGO_WIDTH + 4 {
        return;
    }
    let pad = " ".repeat((usize::from(term_cols) - LOGO_WIDTH) / 2);

    for row in 0..7 {
        let _ = writeln!(stdout, "{pad}{}{ICON_GAP}{}", icon_row(row), wordmark_row(row));
    }

    let accent_pad = " ".repeat(pad.len() + ICON_WIDTH + ICON_GAP.len());
    let ocre_segment = "█".repeat(8);
    let urucum_segment = "█".repeat(3);
    let _ = writeln!(
        stdout,
        "{accent_pad}{}{ocre_segment}{}{urucum_segment}\x1b[0m",
        fg(OCRE),
        fg(URUCUM),
    );
    let _ = writeln!(stdout);
}

/// Writes the default config (best-effort — a failed write never blocks
/// attaching) and prints the confirmation. `created` is the server's
/// actual answer for this attach, not a guess: the last line only claims
/// a session was created when one really was.
pub fn show(session_name: &str, created: bool) {
    let mut stdout = io::stdout();
    print_logo(&mut stdout, super::terminal_size().0);
    let _ = writeln!(stdout, "{}", line(URUCUM, ">_", "katu initialized."));

    if let Some(path) = Config::default_path() {
        if Config::write_default(&path).is_ok() {
            let _ = writeln!(
                stdout,
                "{}",
                line(MATA, " ●", &format!("Config created at {}", path.display()))
            );
        }
    }

    let session_line = if created {
        format!("Default session '{session_name}' created.")
    } else {
        format!("Attached to existing session '{session_name}'.")
    };
    let _ = writeln!(stdout, "{}", line(OCRE, " ○", &session_line));
    let _ = stdout.flush();

    // Long enough to actually take in the logo and read three lines,
    // short enough not to feel like a load screen — the session's own
    // repaint clears this the moment `attach::bridge` pumps its first
    // backlog bytes.
    std::thread::sleep(std::time::Duration::from_millis(2500));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logo_is_centered_for_the_given_terminal_width() {
        let mut buf = Vec::new();
        print_logo(&mut buf, 100);
        let out = String::from_utf8(buf).unwrap();
        let first_row = out.lines().next().unwrap();
        let leading_spaces = first_row.chars().take_while(|c| *c == ' ').count();
        // (100 - (9 + 3 + 28)) / 2 = 30
        assert_eq!(leading_spaces, 30, "{first_row:?}");
    }

    #[test]
    fn logo_is_skipped_entirely_on_a_terminal_narrower_than_the_logo() {
        // Every row would otherwise wrap mid-glyph onto the next physical
        // line — skipping beats showing something broken.
        let mut buf = Vec::new();
        print_logo(&mut buf, 10);
        assert!(buf.is_empty());
    }

    #[test]
    fn logo_still_renders_right_at_the_minimum_width() {
        let mut buf = Vec::new();
        print_logo(&mut buf, (LOGO_WIDTH + 4) as u16);
        assert!(!buf.is_empty());
    }

    #[test]
    fn logo_renders_the_expected_wordmark_width_and_height() {
        let mut buf = Vec::new();
        print_logo(&mut buf, 200);
        let out = String::from_utf8(buf).unwrap();
        // 7 combined icon+wordmark rows + 1 accent bar + 1 blank line.
        assert_eq!(out.lines().count(), 9);
        for row in out.lines().take(7) {
            let visible: String = row
                .chars()
                .filter(|c| matches!(c, '█' | ' ' | '>' | '#'))
                .collect();
            let pad = (200 - LOGO_WIDTH) / 2;
            assert_eq!(visible.chars().count(), pad + LOGO_WIDTH, "row: {row:?}");
        }
    }

    #[test]
    fn logo_cuts_the_pane_glyphs_into_their_panels_in_jenipapo() {
        let mut buf = Vec::new();
        print_logo(&mut buf, 200);
        let out = String::from_utf8(buf).unwrap();
        assert!(out.contains('>'), "{out:?}");
        assert!(out.contains('#'), "{out:?}");
        assert!(out.contains("38;2;26;28;25"), "jenipapo glyph fg: {out:?}");
        assert!(out.contains("48;2;74;107;83"), "mata panel bg: {out:?}");
        assert!(out.contains("48;2;200;90;60"), "urucum panel bg: {out:?}");
    }

    #[test]
    fn logo_uses_palha_for_the_wordmark_and_the_accent_bar_colors() {
        let mut buf = Vec::new();
        print_logo(&mut buf, 200);
        let out = String::from_utf8(buf).unwrap();
        assert!(out.contains("38;2;229;223;211"), "palha wordmark: {out:?}");
        assert!(out.contains("38;2;217;160;91"), "ocre accent: {out:?}");
        assert!(out.contains("38;2;200;90;60"), "urucum accent: {out:?}");
    }

    #[test]
    fn logo_accent_bar_is_ocre_then_a_shorter_urucum_block() {
        let mut buf = Vec::new();
        print_logo(&mut buf, 200);
        let out = String::from_utf8(buf).unwrap();
        let accent_line = out.lines().nth(7).unwrap();
        assert!(accent_line.contains(&"█".repeat(8)), "{accent_line:?}");
        assert!(accent_line.contains(&"█".repeat(3)), "{accent_line:?}");
    }
}
