//! Theme configuration: the pure-data shape of a user-defined theme under
//! `[themes.<name>]` in `katu.toml`. This crate has no UI dependencies, so
//! everything here is data — colors are parsed and validated, but the
//! mapping onto concrete status-bar and http-popup palettes (and the Katu
//! defaults a missing field inherits) lives in the `katu` crate.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ThemeError {
    #[error("invalid color {0:?}: expected \"#rrggbb\"")]
    BadHex(String),
}

/// A truecolor value written `#rrggbb` in TOML.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Color {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    /// The `(r, g, b)` triple the UI layers paint with.
    pub fn to_rgb(self) -> (u8, u8, u8) {
        (self.r, self.g, self.b)
    }
}

impl FromStr for Color {
    type Err = ThemeError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        let bad = || ThemeError::BadHex(raw.to_owned());
        let hex = raw.strip_prefix('#').ok_or_else(bad)?;
        if hex.len() != 6 {
            return Err(bad());
        }
        let component =
            |range: std::ops::Range<usize>| u8::from_str_radix(&hex[range], 16).map_err(|_| bad());
        Ok(Color::new(
            component(0..2)?,
            component(2..4)?,
            component(4..6)?,
        ))
    }
}

impl fmt::Display for Color {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }
}

impl<'de> Deserialize<'de> for Color {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        raw.parse().map_err(serde::de::Error::custom)
    }
}

impl Serialize for Color {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

/// One theme under `[themes.<name>]`. Every color is optional: a missing
/// field inherits the Katu default when the `katu` crate resolves this
/// into a concrete palette, so `accent = "#ff7eb6"` alone is a valid
/// theme. `statusline` is likewise optional — absent means the default
/// tab-bar layout with these colors.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct ThemeConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accent: Option<Color>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub foreground: Option<Color>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub background: Option<Color>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub muted: Option<Color>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attention: Option<Color>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_waiting: Option<Color>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_busy: Option<Color>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_idle: Option<Color>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub statusline: Option<StatuslineConfig>,
}

/// A block the composable status line can place. The tab-bar built-ins
/// are the union of these; a custom `[themes.<name>.statusline]` picks
/// which appear and in what order on each side.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Segment {
    /// The session name block.
    Session,
    /// The numbered window tabs (each with cwd, and — when `icons` is on —
    /// a per-process glyph and any agent marker).
    Tabs,
    /// Date and clock.
    Clock,
    Battery,
    /// The machine hostname.
    Host,
    Username,
    /// `session:window.pane` — the classic tmux identity block.
    Identity,
}

/// `[themes.<name>.statusline]`: which segments appear on each side and
/// two layout switches. Defaults reproduce the Katu/Shugyo tab bar.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct StatuslineConfig {
    pub left: Vec<Segment>,
    pub right: Vec<Segment>,
    pub separators: bool,
    pub icons: bool,
}

impl Default for StatuslineConfig {
    fn default() -> Self {
        Self {
            left: vec![Segment::Tabs],
            right: vec![Segment::Clock, Segment::Battery, Segment::Session],
            separators: true,
            icons: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_six_digit_hex_color() {
        assert_eq!("#c85a3c".parse::<Color>(), Ok(Color::new(0xc8, 0x5a, 0x3c)));
        assert_eq!("#000000".parse::<Color>(), Ok(Color::new(0, 0, 0)));
        assert_eq!("#FFFFFF".parse::<Color>(), Ok(Color::new(255, 255, 255)));
    }

    #[test]
    fn rejects_malformed_colors_naming_the_value() {
        for bad in ["c85a3c", "#c85a3", "#c85a3cc", "#zzzzzz", "#12g456", ""] {
            assert_eq!(
                bad.parse::<Color>(),
                Err(ThemeError::BadHex(bad.to_owned())),
                "{bad:?} should be rejected"
            );
        }
    }

    #[test]
    fn round_trips_through_its_string_form() {
        let color = Color::new(0x1a, 0x1c, 0x19);
        assert_eq!(color.to_string(), "#1a1c19");
        assert_eq!(color.to_string().parse::<Color>(), Ok(color));
    }

    #[test]
    fn a_theme_may_set_only_some_colors() {
        let theme: ThemeConfig = toml::from_str("accent = \"#ff7eb6\"").unwrap();
        assert_eq!(theme.accent, Some(Color::new(0xff, 0x7e, 0xb6)));
        assert_eq!(theme.foreground, None);
        assert_eq!(theme.statusline, None);
    }

    #[test]
    fn statusline_defaults_reproduce_the_tab_bar() {
        // An empty [statusline] block still yields the tab-bar layout.
        let statusline: StatuslineConfig = toml::from_str("").unwrap();
        assert_eq!(statusline.left, vec![Segment::Tabs]);
        assert_eq!(
            statusline.right,
            vec![Segment::Clock, Segment::Battery, Segment::Session]
        );
        assert!(statusline.separators);
        assert!(statusline.icons);
    }

    #[test]
    fn statusline_fills_missing_fields_from_defaults() {
        let statusline: StatuslineConfig =
            toml::from_str("left = [\"session\"]\nseparators = false").unwrap();
        assert_eq!(statusline.left, vec![Segment::Session]);
        assert!(!statusline.separators);
        // Untouched fields keep the tab-bar defaults.
        assert_eq!(
            statusline.right,
            vec![Segment::Clock, Segment::Battery, Segment::Session]
        );
        assert!(statusline.icons);
    }

    #[test]
    fn deserializes_from_a_toml_string() {
        let color: Color = toml::from_str::<toml::Value>("c = \"#d9a05b\"")
            .unwrap()
            .get("c")
            .unwrap()
            .clone()
            .try_into()
            .unwrap();
        assert_eq!(color, Color::new(0xd9, 0xa0, 0x5b));
    }
}
