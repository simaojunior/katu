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

fn line(glyph_color: (u8, u8, u8), glyph: &str, text: &str) -> String {
    let (gr, gg, gb) = glyph_color;
    let (tr, tg, tb) = PALHA;
    format!("\x1b[38;2;{gr};{gg};{gb}m{glyph}\x1b[38;2;{tr};{tg};{tb}m {text}\x1b[0m")
}

/// A 5×7 dot-matrix bitmap font, just enough letters to spell "KATU".
/// `#` is a lit cell, anything else is blank.
const FONT_K: [&str; 7] = ["#...#", "#..#.", "#.#..", "##...", "#.#..", "#..#.", "#...#"];
const FONT_A: [&str; 7] = ["..#..", ".#.#.", "#...#", "#####", "#...#", "#...#", "#...#"];
const FONT_T: [&str; 7] = ["#####", "..#..", "..#..", "..#..", "..#..", "..#..", "..#.."];
const FONT_U: [&str; 7] = ["#...#", "#...#", "#...#", "#...#", "#...#", "#...#", ".###."];

/// The "KATU" wordmark in Palha, plus a short accent bar underneath
/// echoing the logo's own "waiting line + cursor" motif (Ocre, then a
/// shorter Urucum block — the one accent, spent exactly once).
fn print_logo(stdout: &mut impl Write) {
    let (r, g, b) = PALHA;
    for row in 0..7 {
        let mut cells = String::new();
        for letter in [FONT_K, FONT_A, FONT_T, FONT_U] {
            for ch in letter[row].chars() {
                cells.push(if ch == '#' { '█' } else { ' ' });
            }
            cells.push_str("  ");
        }
        let _ = writeln!(stdout, "\x1b[38;2;{r};{g};{b}m{cells}\x1b[0m");
    }
    let (or, og, ob) = OCRE;
    let (ur, ug, ub) = URUCUM;
    let _ = writeln!(
        stdout,
        "\x1b[38;2;{or};{og};{ob}m{}\x1b[38;2;{ur};{ug};{ub}m{}\x1b[0m",
        "█".repeat(8),
        "█".repeat(3)
    );
    let _ = writeln!(stdout);
}

/// Writes the default config (best-effort — a failed write never blocks
/// attaching) and prints the confirmation. `created` is the server's
/// actual answer for this attach, not a guess: the last line only claims
/// a session was created when one really was.
pub fn show(session_name: &str, created: bool) {
    let mut stdout = io::stdout();
    print_logo(&mut stdout);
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
    fn logo_renders_the_expected_wordmark_width_and_height() {
        let mut buf = Vec::new();
        print_logo(&mut buf);
        let out = String::from_utf8(buf).unwrap();
        // 7 font rows + 1 accent bar + 1 blank line.
        assert_eq!(out.lines().count(), 9);
        // Each font row is 4 letters × (5 cells + 2-space gap) = 28 columns
        // of visible cells (excluding the SGR escapes wrapping it).
        for row in out.lines().take(7) {
            let visible: String = row.chars().filter(|c| *c == '█' || *c == ' ').collect();
            assert_eq!(visible.chars().count(), 28, "row: {row:?}");
        }
    }

    #[test]
    fn logo_uses_palha_for_the_wordmark_and_the_accent_bar_colors() {
        let mut buf = Vec::new();
        print_logo(&mut buf);
        let out = String::from_utf8(buf).unwrap();
        assert!(out.contains("38;2;229;223;211"), "palha wordmark: {out:?}");
        assert!(out.contains("38;2;217;160;91"), "ocre accent: {out:?}");
        assert!(out.contains("38;2;200;90;60"), "urucum accent: {out:?}");
    }

    #[test]
    fn logo_accent_bar_is_ocre_then_a_shorter_urucum_block() {
        let mut buf = Vec::new();
        print_logo(&mut buf);
        let out = String::from_utf8(buf).unwrap();
        let accent_line = out.lines().nth(7).unwrap();
        assert!(accent_line.contains(&"█".repeat(8)), "{accent_line:?}");
        assert!(accent_line.contains(&"█".repeat(3)), "{accent_line:?}");
    }
}
