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

/// Writes the default config (best-effort — a failed write never blocks
/// attaching) and prints the confirmation. `created` is the server's
/// actual answer for this attach, not a guess: the last line only claims
/// a session was created when one really was.
pub fn show(session_name: &str, created: bool) {
    let mut stdout = io::stdout();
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

    // Long enough to actually read three lines, short enough not to feel
    // like a load screen — the session's own repaint clears this the
    // moment `attach::bridge` pumps its first backlog bytes.
    std::thread::sleep(std::time::Duration::from_millis(2000));
}
