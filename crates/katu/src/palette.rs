//! Katu's brand palette, shared by every module that paints the brand:
//! the `katu` status-line theme, the onboarding banner, and the `katu
//! http` TUI. Jenipapo/Palha give surfaces their high-contrast base;
//! Urucum is the one accent, spent only on focus; Mata and Ocre are
//! support colors for everything that shouldn't compete with the accent.

/// Base background — a deep genipap-fruit black.
pub const JENIPAPO: (u8, u8, u8) = (0x1a, 0x1c, 0x19);
/// Base foreground — dried straw.
pub const PALHA: (u8, u8, u8) = (0xe5, 0xdf, 0xd3);
/// The one accent — annatto-seed red, spent on focus only.
pub const URUCUM: (u8, u8, u8) = (0xc8, 0x5a, 0x3c);
/// Support color — dark forest green, for inactive/idle state.
pub const MATA: (u8, u8, u8) = (0x4a, 0x6b, 0x53);
/// Support color — ochre, for status/attention that isn't the accent.
pub const OCRE: (u8, u8, u8) = (0xd9, 0xa0, 0x5b);

/// Truecolor SGR sequence setting the foreground.
pub fn fg(color: (u8, u8, u8)) -> String {
    let (r, g, b) = color;
    format!("\x1b[38;2;{r};{g};{b}m")
}

/// Truecolor SGR sequence setting the background.
pub fn bg(color: (u8, u8, u8)) -> String {
    let (r, g, b) = color;
    format!("\x1b[48;2;{r};{g};{b}m")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sgr_sequences_use_truecolor_form() {
        assert_eq!(fg(URUCUM), "\x1b[38;2;200;90;60m");
        assert_eq!(bg(JENIPAPO), "\x1b[48;2;26;28;25m");
    }
}
