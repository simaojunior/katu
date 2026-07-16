//! Status line themes.
//!
//! `katu` (default) is the project's own brand palette, laid out exactly
//! like `shugyo`: window tabs with a per-process Nerd Font icon and the
//! pane's directory on the left, date/clock/battery/session on the right.
//!
//! `shugyo` ports the user's wezterm tab bar in the IBM Carbon dark
//! palette the wezterm theme resolves to — same layout as `katu`, different
//! colors.
//!
//! `craftzdog` is a pixel-faithful clone of the user's tmux statusline
//! (Solarized dark, flat color blocks, no separators): `session:window.pane`
//! and username on the left, tabs in the middle, hostname on the right.
//!
//! All three need truecolor SGR support; `katu` and `shugyo` also expect a
//! Nerd Font. The `minimal` theme remains a dependency-free reverse-video
//! bar for terminals without either.
//!
//! This module owns the theme selection and the data types the renderers
//! share; `palette` holds the colors, `parts` the system widgets, and
//! `bar` the renderers and compositor.

mod bar;
mod palette;
mod parts;

use std::collections::BTreeMap;

use katu_core::theme::{StatuslineConfig, ThemeConfig};

use palette::custom_bar_palette;

pub use bar::{draw_craftzdog, draw_custom, draw_katu, draw_shugyo, BarInput};

/// Which status line to draw. Built-in names resolve to their variant;
/// a `[themes.<name>]` becomes `Custom` carrying its resolved colors and
/// composed layout; an unknown name falls back to the default `katu`
/// theme.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StatusTheme {
    Katu,
    Shugyo,
    Craftzdog,
    Minimal,
    Custom(CustomTheme),
}

/// A resolved user theme: its colors plus the statusline layout to paint
/// them on (the tab bar by default). Not `Copy` — the layout owns two
/// segment lists — so `StatusTheme` is cloned rather than copied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomTheme {
    palette: BarPalette,
    statusline: StatuslineConfig,
}

impl StatusTheme {
    /// Resolves the configured theme name against the user's themes.
    /// Built-in names are reserved and matched first, so a same-named
    /// `[themes.<name>]` can't shadow a built-in.
    pub fn resolve(name: &str, themes: &BTreeMap<String, ThemeConfig>) -> Self {
        match name.to_ascii_lowercase().as_str() {
            "minimal" => Self::Minimal,
            "craftzdog" => Self::Craftzdog,
            "shugyo" => Self::Shugyo,
            "katu" => Self::Katu,
            custom => match themes.get(custom) {
                Some(theme) => Self::Custom(CustomTheme {
                    palette: custom_bar_palette(theme),
                    statusline: theme.statusline.clone().unwrap_or_default(),
                }),
                None => Self::Katu,
            },
        }
    }
}

/// What the status line needs to know about one window tab.
pub struct WindowTab {
    /// Foreground process name of the active pane (e.g. `nvim`).
    pub process: String,
    /// Basename of the active pane's working directory, `~` for home.
    pub cwd: String,
    pub active: bool,
    pub zoomed: bool,
    /// Most urgent AI agent hosted by any pane of the window.
    pub agent: Option<crate::agents::AgentStatus>,
}

/// One colored fragment of the status line. `bg: None` paints the row's
/// base background; `Some` gives the segment its own block color (the
/// flat color-block look `craftzdog` needs). Defined here so the sibling
/// `parts` and `bar` modules can both build and read one.
struct Segment {
    fg: (u8, u8, u8),
    bg: Option<(u8, u8, u8)>,
    bold: bool,
    text: String,
}

impl Segment {
    fn new(fg: (u8, u8, u8), bold: bool, text: impl Into<String>) -> Self {
        Self {
            fg,
            bg: None,
            bold,
            text: text.into(),
        }
    }

    fn styled(fg: (u8, u8, u8), bg: (u8, u8, u8), bold: bool, text: impl Into<String>) -> Self {
        Self {
            fg,
            bg: Some(bg),
            bold,
            text: text.into(),
        }
    }

    fn width(&self) -> u16 {
        self.text.chars().count() as u16
    }
}

/// Colors for the tab bar the `katu` and `shugyo` themes share, recolored
/// per theme. `waiting`/`busy`/`idle` are the AI agent marker colors,
/// shown both per-window and for a hidden popup's agent. Built here so
/// `palette` can construct the built-in and custom palettes and `bar` can
/// read them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BarPalette {
    base_bg: (u8, u8, u8),
    active_text: (u8, u8, u8),
    inactive_text: (u8, u8, u8),
    zoom_badge: (u8, u8, u8),
    separator: (u8, u8, u8),
    waiting: (u8, u8, u8),
    busy: (u8, u8, u8),
    idle: (u8, u8, u8),
    date: (u8, u8, u8),
    clock_icon: (u8, u8, u8),
    battery: (u8, u8, u8),
    session_fg: (u8, u8, u8),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_reserves_built_ins_and_maps_custom_names() {
        use katu_core::theme::{Color, ThemeConfig};
        let mut themes = BTreeMap::new();
        // A theme named after a built-in must not shadow it.
        themes.insert(
            "katu".to_owned(),
            ThemeConfig {
                accent: Some(Color::new(1, 2, 3)),
                ..Default::default()
            },
        );
        themes.insert(
            "solarized".to_owned(),
            ThemeConfig {
                accent: Some(Color::new(0x26, 0x8b, 0xd2)),
                ..Default::default()
            },
        );
        assert_eq!(StatusTheme::resolve("katu", &themes), StatusTheme::Katu);
        assert_eq!(StatusTheme::resolve("shugyo", &themes), StatusTheme::Shugyo);
        assert_eq!(StatusTheme::resolve("missing", &themes), StatusTheme::Katu);
        assert!(matches!(
            StatusTheme::resolve("solarized", &themes),
            StatusTheme::Custom(_)
        ));
    }
}
