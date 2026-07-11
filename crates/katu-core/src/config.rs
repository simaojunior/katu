//! Declarative TOML configuration loaded from `~/.config/katu/katu.toml`.

use std::path::{Path, PathBuf};

use serde::Deserialize;

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Config {
    pub ui: UiConfig,
    pub ai: AiConfig,
    pub bindings: Bindings,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct UiConfig {
    pub theme: String,
    pub status_bar: StatusBar,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            // The themed status line (truecolor + Nerd Font icons);
            // set "minimal" for a plain reverse-video bar.
            theme: "shugyo".into(),
            status_bar: StatusBar::default(),
        }
    }
}

/// Status line visibility. `auto` keeps the clean single-window view but
/// shows window tabs as soon as there is more than one window.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StatusBar {
    #[default]
    Auto,
    Visible,
    Hidden,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct AiConfig {
    pub context_directory: String,
}

impl Default for AiConfig {
    fn default() -> Self {
        Self {
            context_directory: "~/.katu/ai-contexts/".into(),
        }
    }
}

/// Key bindings. Every action key is pressed after the prefix, so values
/// use the `prefix + <key>` form from the PRD.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Bindings {
    pub prefix: String,
    pub detach: String,
    pub split_vertical: String,
    pub split_horizontal: String,
    pub window_new: String,
    pub window_next: String,
    pub window_prev: String,
    pub pane_focus_next: String,
    pub pane_zoom: String,
    pub pane_grow: String,
    pub pane_shrink: String,
    pub scrollback: String,
}

impl Default for Bindings {
    fn default() -> Self {
        Self {
            prefix: "ctrl+space".into(),
            detach: "prefix + d".into(),
            split_vertical: "prefix + v".into(),
            split_horizontal: "prefix + h".into(),
            window_new: "prefix + c".into(),
            window_next: "prefix + n".into(),
            window_prev: "prefix + p".into(),
            pane_focus_next: "prefix + o".into(),
            pane_zoom: "prefix + z".into(),
            pane_grow: "prefix + =".into(),
            pane_shrink: "prefix + -".into(),
            scrollback: "prefix + [".into(),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("failed to read {path}: {source}")]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("failed to parse {path}: {source}")]
    Parse {
        path: PathBuf,
        source: toml::de::Error,
    },
}

impl Config {
    /// Default config file location (`~/.config/katu/katu.toml`).
    pub fn default_path() -> Option<PathBuf> {
        dirs::config_dir().map(|dir| dir.join("katu").join("katu.toml"))
    }

    /// Loads the config file, falling back to defaults when it does not exist.
    pub fn load() -> Result<Self, ConfigError> {
        match Self::default_path() {
            Some(path) if path.exists() => Self::load_from(&path),
            _ => Ok(Self::default()),
        }
    }

    pub fn load_from(path: &Path) -> Result<Self, ConfigError> {
        let raw = std::fs::read_to_string(path).map_err(|source| ConfigError::Read {
            path: path.to_owned(),
            source,
        })?;
        toml::from_str(&raw).map_err(|source| ConfigError::Parse {
            path: path.to_owned(),
            source,
        })
    }

    /// AI context directory with `~` expanded.
    pub fn ai_context_dir(&self) -> PathBuf {
        expand_tilde(&self.ai.context_directory)
    }
}

/// Expands a leading `~/` to the user's home directory.
pub fn expand_tilde(path: &str) -> PathBuf {
    if let Some(rest) = path.strip_prefix("~/") {
        if let Some(home) = dirs::home_dir() {
            return home.join(rest);
        }
    }
    PathBuf::from(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults() {
        let config = Config::default();
        assert_eq!(config.ui.theme, "shugyo");
        assert_eq!(config.ui.status_bar, StatusBar::Auto);
        assert_eq!(config.ai.context_directory, "~/.katu/ai-contexts/");
        assert_eq!(config.bindings.prefix, "ctrl+space");
        assert_eq!(config.bindings.split_vertical, "prefix + v");
        assert_eq!(config.bindings.window_new, "prefix + c");
    }

    #[test]
    fn parses_prd_example() {
        let raw = r#"
            [ui]
            theme = "minimal"
            status_bar = "hidden"

            [ai]
            context_directory = "~/.katu/ai-contexts/"

            [bindings]
            prefix = "ctrl+space"
            split_vertical = "prefix + v"
            split_horizontal = "prefix + h"
        "#;
        let config: Config = toml::from_str(raw).unwrap();
        let mut expected = Config::default();
        expected.ui.theme = "minimal".into();
        expected.ui.status_bar = StatusBar::Hidden;
        assert_eq!(config, expected);
    }

    #[test]
    fn partial_config_keeps_defaults() {
        let config: Config = toml::from_str("[ui]\ntheme = \"dark\"\n").unwrap();
        assert_eq!(config.ui.theme, "dark");
        assert_eq!(config.ui.status_bar, StatusBar::Auto);
        assert_eq!(config.bindings, Bindings::default());
    }

    #[test]
    fn expands_tilde() {
        let home = dirs::home_dir().unwrap();
        assert_eq!(expand_tilde("~/.katu"), home.join(".katu"));
        assert_eq!(expand_tilde("/abs/path"), PathBuf::from("/abs/path"));
    }
}
