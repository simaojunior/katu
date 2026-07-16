//! Katu's brand palette, shared by every module that paints the brand:
//! the `katu` status-line theme, the onboarding banner, and the `katu
//! http` TUI. Jenipapo/Palha give surfaces their high-contrast base;
//! Urucum is the one accent, spent only on focus; Mata and Ocre are
//! support colors for everything that shouldn't compete with the accent.

use std::collections::BTreeMap;

use katu_core::theme::ThemeConfig;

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
/// `shugyo`'s focus accent — IBM Carbon sapphire, mirroring the emphasis
/// color of its status bar.
pub const SAPPHIRE: (u8, u8, u8) = (0x33, 0xb1, 0xff);

/// The accent the `katu http` popup paints focus in, resolved from the
/// active theme. Built-in themes map to a fixed accent (`shugyo` its
/// sapphire, the rest Katu's Urucum); a custom `[themes.<name>]` uses its
/// own `accent`, falling back to Urucum when it sets none. An unknown
/// name falls back to Urucum too — the same default the status bar uses.
pub fn accent(theme_name: &str, themes: &BTreeMap<String, ThemeConfig>) -> (u8, u8, u8) {
    match theme_name.to_ascii_lowercase().as_str() {
        "shugyo" => SAPPHIRE,
        "katu" | "craftzdog" | "minimal" => URUCUM,
        custom => themes
            .get(custom)
            .and_then(|theme| theme.accent)
            .map(|color| color.to_rgb())
            .unwrap_or(URUCUM),
    }
}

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

    #[test]
    fn built_in_themes_map_to_a_fixed_accent() {
        let none = BTreeMap::new();
        assert_eq!(accent("katu", &none), URUCUM);
        assert_eq!(accent("shugyo", &none), SAPPHIRE);
        assert_eq!(accent("Shugyo", &none), SAPPHIRE, "case-insensitive");
        assert_eq!(accent("craftzdog", &none), URUCUM);
        assert_eq!(accent("unknown-name", &none), URUCUM, "fallback");
    }

    #[test]
    fn a_custom_theme_supplies_its_own_accent() {
        use katu_core::theme::{Color, ThemeConfig};
        let mut themes = BTreeMap::new();
        themes.insert(
            "solarized".to_owned(),
            ThemeConfig {
                accent: Some(Color::new(0x26, 0x8b, 0xd2)),
                ..Default::default()
            },
        );
        assert_eq!(accent("solarized", &themes), (0x26, 0x8b, 0xd2));
        // A custom theme that sets no accent still falls back to Urucum.
        themes.insert("bare".to_owned(), ThemeConfig::default());
        assert_eq!(accent("bare", &themes), URUCUM);
    }
}
