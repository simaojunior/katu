//! Color palettes for the built-in status themes, and the mapping that
//! turns a custom theme's semantic colors into a bar palette over the
//! Katu defaults.

use katu_core::theme::ThemeConfig;

use crate::palette as katu_palette;

use super::BarPalette;

/// IBM Carbon (dark).
pub(super) mod carbon {
    pub const MAUVE: (u8, u8, u8) = (0xbe, 0x95, 0xff);
    pub const GREEN: (u8, u8, u8) = (0x08, 0xbd, 0xba);
    pub const PINK: (u8, u8, u8) = (0xff, 0x7e, 0xb6);
    pub const PEACH: (u8, u8, u8) = (0xd4, 0x4a, 0x1c);
    pub const BLUE: (u8, u8, u8) = (0x78, 0xa9, 0xff);
    pub const YELLOW: (u8, u8, u8) = (0xab, 0x86, 0x00);
    pub const ROSEWATER: (u8, u8, u8) = (0xff, 0x83, 0x89);
    pub const SAPPHIRE: (u8, u8, u8) = (0x33, 0xb1, 0xff);
    pub const RED: (u8, u8, u8) = (0xff, 0x83, 0x89);
    pub const SUBTEXT1: (u8, u8, u8) = (0xf4, 0xf4, 0xf4);
    pub const SUBTEXT0: (u8, u8, u8) = (0xe0, 0xe0, 0xe0);
    pub const SURFACE1: (u8, u8, u8) = (0x52, 0x52, 0x52);
    pub const OVERLAY1: (u8, u8, u8) = (0xa8, 0xa8, 0xa8);
    pub const MANTLE: (u8, u8, u8) = (0x0d, 0x0d, 0x0d);
    /// Hardcoded separator from the wezterm config (catppuccin sapphire).
    pub const SEPARATOR: (u8, u8, u8) = (0x74, 0xc7, 0xec);
}

/// Solarized dark — the palette the user's tmux statusline is built from.
/// Named after the official Solarized base labels; `NEAR_BLACK` is the
/// config's own custom text color for the light gray blocks (not a
/// standard Solarized value).
pub(super) mod solarized {
    pub const BASE03: (u8, u8, u8) = (0x00, 0x2b, 0x36); // status bar bg
    pub const BASE02: (u8, u8, u8) = (0x07, 0x36, 0x42); // text on BASE2
    pub const BASE0: (u8, u8, u8) = (0x83, 0x94, 0x96); // inactive tab text
    pub const BASE1: (u8, u8, u8) = (0x93, 0xa1, 0xa1); // gray block bg
    pub const BASE2: (u8, u8, u8) = (0xee, 0xe8, 0xd5); // cream block bg
    pub const YELLOW: (u8, u8, u8) = (0xb5, 0x89, 0x00); // active-tab accent
    pub const NEAR_BLACK: (u8, u8, u8) = (0x15, 0x16, 0x1e); // text on BASE1
}

pub(super) const KATU_PALETTE: BarPalette = BarPalette {
    base_bg: katu_palette::JENIPAPO,
    active_text: katu_palette::PALHA,
    inactive_text: katu_palette::MATA,
    zoom_badge: katu_palette::URUCUM,
    separator: katu_palette::MATA,
    waiting: katu_palette::OCRE,
    busy: katu_palette::URUCUM,
    idle: katu_palette::MATA,
    date: katu_palette::OCRE,
    clock_icon: katu_palette::MATA,
    battery: katu_palette::MATA,
    session_fg: katu_palette::URUCUM,
};

pub(super) const SHUGYO_PALETTE: BarPalette = BarPalette {
    base_bg: carbon::MANTLE,
    active_text: carbon::SUBTEXT1,
    inactive_text: carbon::SURFACE1,
    zoom_badge: carbon::SAPPHIRE,
    separator: carbon::SURFACE1,
    waiting: carbon::YELLOW,
    busy: carbon::RED,
    idle: carbon::GREEN,
    date: carbon::MAUVE,
    clock_icon: carbon::SEPARATOR,
    battery: carbon::GREEN,
    session_fg: carbon::PINK,
};

/// Builds a tab-bar palette for a custom theme: its semantic colors laid
/// over the Katu tab bar's structure, with Katu's own value for any color
/// the theme leaves unset. Mirrors [`KATU_PALETTE`]'s assignment — accent
/// on the active session and zoom badge, attention on the date and the
/// waiting agent, muted on everything meant to recede.
pub(super) fn custom_bar_palette(theme: &ThemeConfig) -> BarPalette {
    let rgb = |color: Option<katu_core::theme::Color>, fallback| {
        color.map(|color| color.to_rgb()).unwrap_or(fallback)
    };
    let accent = rgb(theme.accent, katu_palette::URUCUM);
    let foreground = rgb(theme.foreground, katu_palette::PALHA);
    let background = rgb(theme.background, katu_palette::JENIPAPO);
    let muted = rgb(theme.muted, katu_palette::MATA);
    let attention = rgb(theme.attention, katu_palette::OCRE);
    BarPalette {
        base_bg: background,
        active_text: foreground,
        inactive_text: muted,
        zoom_badge: accent,
        separator: muted,
        // Agent-state colors default to the semantic roles they echo.
        waiting: rgb(theme.agent_waiting, attention),
        busy: rgb(theme.agent_busy, accent),
        idle: rgb(theme.agent_idle, muted),
        date: attention,
        clock_icon: muted,
        battery: muted,
        session_fg: accent,
    }
}
