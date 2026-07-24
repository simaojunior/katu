//! Declarative TOML configuration loaded from `~/.config/katu/katu.toml`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::theme::ThemeConfig;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub ui: UiConfig,
    pub ai: AiConfig,
    pub http: HttpConfig,
    pub bindings: Bindings,
    /// User-defined themes, keyed by the name `[ui] theme` selects. Empty
    /// by default; built-in theme names are resolved before this map is
    /// ever consulted, so they can't be shadowed here.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub themes: BTreeMap<String, ThemeConfig>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
            theme: "katu".into(),
            status_bar: StatusBar::default(),
        }
    }
}

/// Status line visibility. `auto` keeps the clean single-window view but
/// shows window tabs as soon as there is more than one window.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StatusBar {
    #[default]
    Auto,
    Visible,
    Hidden,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiConfig {
    pub context_directory: String,
    /// Command `katu ai` and the agent-window binding launch.
    pub command: String,
    /// Sends an OSC 9 terminal notification when an agent transitions to
    /// "waiting for you" — the status you'd otherwise only see by looking
    /// at the status bar.
    pub notify: bool,
    /// Appended to `command` when `katu resurrect` restores an agent
    /// window/popup, e.g. `"--continue"` for Claude Code to resume the
    /// most recent conversation for the pane's restored cwd. Empty (the
    /// default) restores agent panes as fresh instances, same as before —
    /// an unrecognized flag can make an arbitrary configured AI command
    /// fail to start, so this opts in rather than guessing.
    pub resume_flag: String,
    /// Enables the plan-usage popup (`usage_popup` binding). Off by
    /// default and opt-in on purpose: when on, katu reads the Claude Code
    /// OAuth token from `~/.claude/.credentials.json` and calls an
    /// undocumented Anthropic endpoint (`/api/oauth/usage`) with it to read
    /// the 5-hour / weekly limit percentages. The token is only ever sent
    /// to `api.anthropic.com`, is never refreshed, and is never persisted
    /// by katu — but the endpoint is unofficial and may change.
    pub usage_panel: bool,
}

impl Default for AiConfig {
    fn default() -> Self {
        Self {
            context_directory: "~/.katu/ai-contexts/".into(),
            command: "claude".into(),
            notify: true,
            resume_flag: String::new(),
            usage_panel: false,
        }
    }
}

/// Settings for `katu http`, the HTTP request tool. The tool reads these
/// itself when it starts; the server never needs them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HttpConfig {
    /// Environment active on first launch (e.g. `"local"`). Empty means
    /// none; the tool remembers later switches in its own state file.
    pub environment: String,
    /// Requests kept in `~/.katu/http/history.jsonl`; 0 disables history.
    pub history_limit: usize,
    /// Whole-request timeout, connection included.
    pub timeout_secs: u64,
}

impl Default for HttpConfig {
    fn default() -> Self {
        Self {
            environment: String::new(),
            history_limit: 200,
            timeout_secs: 30,
        }
    }
}

/// Key bindings. Values take two forms: `prefix + <key>` (pressed after
/// the prefix) or `alt + <key>` (a direct Alt chord, wezterm-style). Case
/// matters for Alt keys: `alt + H` means Alt+Shift+h. Alt `[`, `]`, and
/// `O` are reserved by terminal escape sequences and cannot be bound.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Bindings {
    pub prefix: String,
    pub detach: String,
    pub split_vertical: String,
    pub split_horizontal: String,
    pub window_new: String,
    pub window_next: String,
    pub window_prev: String,
    pub window_close: String,
    pub pane_focus_next: String,
    pub pane_focus_left: String,
    pub pane_focus_down: String,
    pub pane_focus_up: String,
    pub pane_focus_right: String,
    pub pane_resize_left: String,
    pub pane_resize_down: String,
    pub pane_resize_up: String,
    pub pane_resize_right: String,
    pub pane_zoom: String,
    pub pane_close: String,
    pub pane_grow: String,
    pub pane_shrink: String,
    pub scrollback: String,
    /// Toggle the floating scratch-shell popup.
    pub popup: String,
    /// Toggle the floating AI popup (`[ai] command`).
    pub agent_popup: String,
    /// Open the agent picker popup (`katu agents --pick`).
    pub agent_picker: String,
    /// Open the Claude plan-usage popup. Requires `[ai] usage_panel = true`;
    /// otherwise the popup only explains how to enable it.
    pub usage_popup: String,
    /// Toggle the floating HTTP request tool (`katu http`).
    pub http_popup: String,
    /// Opens an interactive session switcher (fzf): pick an existing
    /// session, or type a new name to create and switch to it on the spot.
    pub session_switcher: String,
    /// Scroll the focused pane up/down by feeding it mouse-wheel events —
    /// lets a full-screen app (claude, less) that keeps no terminal
    /// scrollback be scrolled from the keyboard.
    pub scroll_up: String,
    pub scroll_down: String,
}

impl Default for Bindings {
    fn default() -> Self {
        // The Alt chords mirror the author's wezterm keys.lua; the prefix
        // bindings remain as a terminal-agnostic fallback.
        Self {
            prefix: "ctrl+space".into(),
            detach: "prefix + d".into(),
            split_vertical: r"alt + \".into(),
            split_horizontal: "alt + -".into(),
            window_new: "alt + n".into(),
            window_next: "prefix + n".into(),
            window_prev: "prefix + p".into(),
            window_close: "alt + Q".into(),
            pane_focus_next: "prefix + o".into(),
            pane_focus_left: "alt + h".into(),
            pane_focus_down: "alt + j".into(),
            pane_focus_up: "alt + k".into(),
            pane_focus_right: "alt + l".into(),
            pane_resize_left: "alt + H".into(),
            pane_resize_down: "alt + J".into(),
            pane_resize_up: "alt + K".into(),
            pane_resize_right: "alt + L".into(),
            pane_zoom: "alt + z".into(),
            pane_close: "alt + q".into(),
            pane_grow: "prefix + =".into(),
            pane_shrink: "prefix + -".into(),
            scrollback: "alt + y".into(),
            popup: "alt + p".into(),
            agent_popup: "alt + a".into(),
            agent_picker: "alt + u".into(),
            usage_popup: "alt + i".into(),
            http_popup: "alt + r".into(),
            session_switcher: "alt + s".into(),
            scroll_up: "alt + <".into(),
            scroll_down: "alt + >".into(),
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
    #[error("failed to write {path}: {source}")]
    Write {
        path: PathBuf,
        source: std::io::Error,
    },
}

impl Config {
    /// Default config file location (`~/.config/katu/katu.toml`).
    pub fn default_path() -> Option<PathBuf> {
        dirs::config_dir().map(|dir| dir.join("katu").join("katu.toml"))
    }

    /// Loads the config file (`$KATU_CONFIG` overrides the default path),
    /// falling back to defaults when it does not exist.
    pub fn load() -> Result<Self, ConfigError> {
        if let Some(path) = std::env::var_os("KATU_CONFIG") {
            return Self::load_from(Path::new(&path));
        }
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

    /// True the first time `katu` ever runs: no `$KATU_CONFIG` override
    /// and no file at the default path yet. An explicit `$KATU_CONFIG`
    /// always counts as "already configured," even pointing at a path
    /// that doesn't exist yet — it's a deliberate override, not a fresh
    /// install, and treating it as one would write a stray default file
    /// at the *default* path alongside whatever `$KATU_CONFIG` points to.
    pub fn is_first_run() -> bool {
        std::env::var_os("KATU_CONFIG").is_none()
            && Self::default_path().is_some_and(|path| !path.exists())
    }

    /// Writes the default config to `path` (creating parent directories
    /// as needed), so a fresh install has something real to edit or
    /// version immediately instead of invisible in-memory defaults.
    pub fn write_default(path: &Path) -> Result<(), ConfigError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|source| ConfigError::Write {
                path: path.to_owned(),
                source,
            })?;
        }
        let body =
            toml::to_string_pretty(&Self::default()).expect("Config::default() always serializes");
        let contents =
            format!("# Katu configuration — see docs/manual.md for every option.\n\n{body}");
        std::fs::write(path, contents).map_err(|source| ConfigError::Write {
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
        assert_eq!(config.ui.theme, "katu");
        assert_eq!(config.ui.status_bar, StatusBar::Auto);
        assert_eq!(config.ai.context_directory, "~/.katu/ai-contexts/");
        assert!(config.ai.notify);
        assert_eq!(config.ai.resume_flag, "");
        assert!(!config.ai.usage_panel, "usage panel is opt-in");
        assert_eq!(config.http.environment, "");
        assert_eq!(config.http.history_limit, 200);
        assert_eq!(config.http.timeout_secs, 30);
        assert_eq!(config.bindings.prefix, "ctrl+space");
        assert_eq!(config.bindings.split_vertical, r"alt + \");
        assert_eq!(config.bindings.window_new, "alt + n");
        assert_eq!(config.bindings.pane_focus_left, "alt + h");
        assert_eq!(config.bindings.pane_resize_left, "alt + H");
        assert_eq!(config.bindings.http_popup, "alt + r");
        assert_eq!(config.bindings.usage_popup, "alt + i");
    }

    #[test]
    fn usage_panel_opts_in_and_survives_unknown_fields() {
        // Forward compatibility: a config written before usage_panel existed
        // still loads, keeping the opt-in default.
        let older: Config = toml::from_str("[ai]\ncommand = \"claude\"\n").unwrap();
        assert!(!older.ai.usage_panel);
        assert_eq!(older.bindings.usage_popup, "alt + i");

        let enabled: Config =
            toml::from_str("[ai]\nusage_panel = true\n\n[bindings]\nusage_popup = \"alt + I\"\n")
                .unwrap();
        assert!(enabled.ai.usage_panel);
        assert_eq!(enabled.bindings.usage_popup, "alt + I");
    }

    #[test]
    fn scroll_bindings_default_to_alt_angle_brackets() {
        let bindings = Bindings::default();
        assert_eq!(bindings.scroll_up, "alt + <");
        assert_eq!(bindings.scroll_down, "alt + >");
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
        expected.bindings.split_vertical = "prefix + v".into();
        expected.bindings.split_horizontal = "prefix + h".into();
        assert_eq!(config, expected);
    }

    #[test]
    fn partial_config_keeps_defaults() {
        let config: Config = toml::from_str("[ui]\ntheme = \"dark\"\n").unwrap();
        assert_eq!(config.ui.theme, "dark");
        assert_eq!(config.ui.status_bar, StatusBar::Auto);
        assert_eq!(config.bindings, Bindings::default());
        assert_eq!(config.http, HttpConfig::default());
    }

    #[test]
    fn parses_named_custom_themes() {
        use crate::theme::{Color, Segment};
        let raw = r##"
            [ui]
            theme = "solarized"

            [themes.solarized]
            accent = "#268bd2"
            foreground = "#839496"

            [themes.solarized.statusline]
            left = ["identity", "tabs"]
            right = ["host"]
            icons = false

            [themes.nord]
            accent = "#88c0d0"
        "##;
        let config: Config = toml::from_str(raw).unwrap();
        assert_eq!(config.ui.theme, "solarized");

        let solarized = &config.themes["solarized"];
        assert_eq!(solarized.accent, Some(Color::new(0x26, 0x8b, 0xd2)));
        assert_eq!(solarized.foreground, Some(Color::new(0x83, 0x94, 0x96)));
        assert_eq!(solarized.background, None);
        let statusline = solarized.statusline.as_ref().unwrap();
        assert_eq!(statusline.left, vec![Segment::Identity, Segment::Tabs]);
        assert_eq!(statusline.right, vec![Segment::Host]);
        assert!(!statusline.icons);
        assert!(statusline.separators, "unset switch keeps its default");

        // A second theme with only an accent inherits everything else.
        assert_eq!(
            config.themes["nord"].accent,
            Some(Color::new(0x88, 0xc0, 0xd0))
        );
        assert_eq!(config.themes["nord"].foreground, None);
    }

    #[test]
    fn rejects_a_malformed_theme_color() {
        let raw = "[themes.broken]\naccent = \"not-a-color\"\n";
        assert!(toml::from_str::<Config>(raw).is_err());
    }

    #[test]
    fn parses_http_section() {
        let raw = r#"
            [http]
            environment = "staging"
            history_limit = 50
            timeout_secs = 5
        "#;
        let config: Config = toml::from_str(raw).unwrap();
        assert_eq!(config.http.environment, "staging");
        assert_eq!(config.http.history_limit, 50);
        assert_eq!(config.http.timeout_secs, 5);
    }

    #[test]
    fn write_default_round_trips_and_creates_parent_dirs() {
        let dir = std::env::temp_dir().join(format!("katu-config-test-{}", std::process::id()));
        let path = dir.join("nested").join("katu.toml");
        Config::write_default(&path).unwrap();
        let loaded = Config::load_from(&path).unwrap();
        assert_eq!(loaded, Config::default());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn expands_tilde() {
        let home = dirs::home_dir().unwrap();
        assert_eq!(expand_tilde("~/.katu"), home.join(".katu"));
        assert_eq!(expand_tilde("/abs/path"), PathBuf::from("/abs/path"));
    }
}
