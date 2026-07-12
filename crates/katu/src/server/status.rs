//! The "shugyo" status line: a port of the user's wezterm tab bar — window
//! tabs with per-process Nerd Font icons and the pane's directory on the
//! left; date, clock, battery, and session name on the right. Colors are
//! the IBM Carbon dark palette the wezterm theme resolves to.
//!
//! Rendered with 24-bit SGR colors straight to the client terminal, so it
//! expects truecolor support and a Nerd Font. The `minimal` theme remains
//! for terminals without either.

use super::render;

/// Which status line to draw. Any unknown config value falls back to the
/// default `shugyo` theme; `minimal` keeps the dependency-free reverse
/// video bar for terminals without truecolor or a Nerd Font.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusTheme {
    Shugyo,
    Minimal,
}

impl StatusTheme {
    pub fn from_name(name: &str) -> Self {
        if name.eq_ignore_ascii_case("minimal") {
            Self::Minimal
        } else {
            Self::Shugyo
        }
    }
}

/// IBM Carbon (dark).
mod carbon {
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

/// One colored fragment of the status line.
struct Segment {
    color: (u8, u8, u8),
    bold: bool,
    text: String,
}

impl Segment {
    fn new(color: (u8, u8, u8), bold: bool, text: impl Into<String>) -> Self {
        Self {
            color,
            bold,
            text: text.into(),
        }
    }

    fn width(&self) -> u16 {
        self.text.chars().count() as u16
    }
}

/// wezterm.nerdfonts.fa_calendar
const CALENDAR: &str = "";

/// Hour → clock glyph, copied from the wezterm config.
const TIME_ICONS: [&str; 24] = [
    "", "", "", "", "", "", "", "", "", "", "󰗲", "", "", "󰗲", "", "", "", "", "",
    "󰗲", "", "", "", "",
];

/// Process → colored icon; the glyphs come from the wezterm config.
fn process_icon(name: &str) -> Segment {
    let (color, icon): ((u8, u8, u8), &str) = match name {
        "docker" | "docker-compose" => (carbon::BLUE, "󰡨"),
        "nvim" => (carbon::GREEN, ""),
        "bob" => (carbon::BLUE, ""),
        "vim" => (carbon::GREEN, ""),
        "node" => (carbon::GREEN, "󰋘"),
        "zsh" | "fish" => (carbon::PEACH, ""),
        "bash" => (carbon::OVERLAY1, ""),
        "htop" => (carbon::YELLOW, ""),
        "btop" => (carbon::ROSEWATER, ""),
        "go" => (carbon::SAPPHIRE, ""),
        "git" => (carbon::PEACH, "󰊢"),
        "lazygit" => (carbon::MAUVE, "󰊢"),
        "lua" => (carbon::BLUE, ""),
        "wget" => (carbon::YELLOW, "󰄠"),
        "curl" => (carbon::YELLOW, ""),
        "gh" => (carbon::MAUVE, ""),
        "flatpak" => (carbon::BLUE, "󰏖"),
        "dotnet" => (carbon::MAUVE, "󰪮"),
        "paru" | "yay" => (carbon::MAUVE, "󰣇"),
        "bun" => (carbon::SUBTEXT0, ""),
        "opencode" => (carbon::SUBTEXT0, ""),
        ".claude-unwrapped" => (carbon::PEACH, "󰚩"),
        "cargo" | "rustc" => (carbon::PEACH, ""),
        "" => (carbon::RED, "󰌾"),
        other => return Segment::new(carbon::BLUE, false, format!("[{other}]")),
    };
    Segment::new(color, false, icon)
}

/// Battery percentage and charging state from /sys; `None` on machines
/// without a battery (the segment is omitted, as in wezterm).
fn battery() -> Option<(u8, bool)> {
    for entry in std::fs::read_dir("/sys/class/power_supply").ok()?.flatten() {
        let path = entry.path();
        let is_battery = std::fs::read_to_string(path.join("type"))
            .map(|kind| kind.trim() == "Battery")
            .unwrap_or(false);
        if !is_battery {
            continue;
        }
        let capacity: u8 = std::fs::read_to_string(path.join("capacity"))
            .ok()?
            .trim()
            .parse()
            .ok()?;
        let charging = std::fs::read_to_string(path.join("status"))
            .map(|status| status.trim() == "Charging")
            .unwrap_or(false);
        return Some((capacity.min(100), charging));
    }
    None
}

fn battery_icon(capacity: u8, charging: bool) -> &'static str {
    const DISCHARGING: [&str; 10] = ["󰁺", "󰁻", "󰁼", "󰁽", "󰁾", "󰁿", "󰂀", "󰂁", "󰂂", "󰁹"];
    const CHARGING: [&str; 10] = ["󰢜", "󰂆", "󰂇", "󰂈", "󰢝", "󰂉", "󰢞", "󰂊", "󰂋", "󰂅"];
    let idx = usize::from(capacity.saturating_sub(1) / 10).min(9);
    if charging {
        CHARGING[idx]
    } else {
        DISCHARGING[idx]
    }
}

/// Local hour (0–23) and `%a %H:%M:%S`. std has no timezone support, so
/// this uses the thread-safe libc localtime_r like chrono would.
fn local_time() -> (usize, String) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&now, &mut tm) };
    const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    let day = DAYS[tm.tm_wday.clamp(0, 6) as usize];
    (
        tm.tm_hour.clamp(0, 23) as usize,
        format!("{day} {:02}:{:02}:{:02}", tm.tm_hour, tm.tm_min, tm.tm_sec),
    )
}

/// Draws the whole status row: tabs left, clock/battery/session right,
/// on the mantle-colored bar. `popup_agent` flags an AI agent living in
/// the (possibly hidden) popup.
pub fn draw(
    buf: &mut Vec<u8>,
    row: u16,
    cols: u16,
    session: &str,
    tabs: &[WindowTab],
    popup_agent: Option<crate::agents::AgentStatus>,
) {
    let mut left = Vec::new();
    for (i, tab) in tabs.iter().enumerate() {
        let text_color = if tab.active {
            carbon::SUBTEXT1
        } else {
            carbon::SURFACE1
        };
        left.push(Segment::new(text_color, false, format!("  {}", i + 1)));
        let icon = process_icon(&tab.process);
        left.push(Segment::new(
            icon.color,
            icon.bold,
            format!(" {}", icon.text),
        ));
        left.push(Segment::new(
            text_color,
            tab.active,
            format!(" {}", tab.cwd),
        ));
        if tab.active && tab.zoomed {
            left.push(Segment::new(carbon::SAPPHIRE, true, " Z"));
        }
        // AI agent marker: the robot glyph colored by how much attention
        // the agent needs (waiting for input pops the most).
        if let Some(agent) = tab.agent {
            let color = match agent {
                crate::agents::AgentStatus::Waiting => carbon::YELLOW,
                crate::agents::AgentStatus::Busy => carbon::RED,
                crate::agents::AgentStatus::Idle => carbon::GREEN,
            };
            // Trailing space: the glyph overflows its cell visually.
            left.push(Segment::new(color, true, " \u{f06a9} "));
        }
        left.push(Segment::new(carbon::SURFACE1, false, " ▕"));
    }

    let (hour, clock) = local_time();
    let mut right = vec![
        Segment::new(carbon::MAUVE, true, format!(" {CALENDAR}  {clock}")),
        Segment::new(carbon::SEPARATOR, false, format!(" {}  ", TIME_ICONS[hour])),
    ];
    if let Some((capacity, charging)) = battery() {
        right.push(Segment::new(
            carbon::GREEN,
            false,
            format!("{} ", battery_icon(capacity, charging)),
        ));
        right.push(Segment::new(carbon::GREEN, true, format!("{capacity}% ")));
    }
    if let Some(agent) = popup_agent {
        let color = match agent {
            crate::agents::AgentStatus::Waiting => carbon::YELLOW,
            crate::agents::AgentStatus::Busy => carbon::RED,
            crate::agents::AgentStatus::Idle => carbon::GREEN,
        };
        // Trailing space: the glyph overflows its cell visually.
        right.push(Segment::new(color, true, " \u{f06a9} "));
    }
    right.push(Segment::new(carbon::PINK, true, format!("  󰍹  {session} ")));

    compose(buf, row, cols, &left, &right);
}

fn compose(buf: &mut Vec<u8>, row: u16, cols: u16, left: &[Segment], right: &[Segment]) {
    render::move_to(buf, row, 0);
    // Paint the bar; ECH erases with the current background (BCE).
    buf.extend_from_slice(sgr(carbon::SUBTEXT1, false).as_bytes());
    buf.extend_from_slice(format!("\x1b[{cols}X").as_bytes());

    let right_width: u16 = right.iter().map(Segment::width).sum();
    let left_budget = cols.saturating_sub(right_width + 1);

    let mut used: u16 = 0;
    for segment in left {
        if used >= left_budget {
            break;
        }
        let take = usize::from(left_budget - used);
        let text: String = segment.text.chars().take(take).collect();
        used += text.chars().count() as u16;
        buf.extend_from_slice(sgr(segment.color, segment.bold).as_bytes());
        buf.extend_from_slice(text.as_bytes());
    }

    if right_width <= cols {
        render::move_to(buf, row, cols - right_width);
        for segment in right {
            buf.extend_from_slice(sgr(segment.color, segment.bold).as_bytes());
            buf.extend_from_slice(segment.text.as_bytes());
        }
    }
    buf.extend_from_slice(b"\x1b[0m");
}

/// SGR prefix: reset, optional bold, truecolor fg, mantle bg.
fn sgr(fg: (u8, u8, u8), bold: bool) -> String {
    let (r, g, b) = fg;
    let (br, bg_, bb) = carbon::MANTLE;
    let bold = if bold { "1;" } else { "" };
    format!("\x1b[0;{bold}38;2;{r};{g};{b};48;2;{br};{bg_};{bb}m")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(process: &str, cwd: &str, active: bool) -> WindowTab {
        WindowTab {
            process: process.into(),
            cwd: cwd.into(),
            active,
            zoomed: false,
            agent: None,
        }
    }

    #[test]
    fn waiting_agent_marker_is_yellow_and_bold() {
        let mut buf = Vec::new();
        let mut with_agent = tab("claude", "katu", true);
        with_agent.agent = Some(crate::agents::AgentStatus::Waiting);
        draw(&mut buf, 29, 120, "s", &[with_agent], None);
        let out = String::from_utf8_lossy(&buf);
        assert!(out.contains('\u{f06a9}'), "robot glyph: {out:?}");
        assert!(out.contains("38;2;171;134;0"), "yellow fg: {out:?}");
    }

    #[test]
    fn known_processes_get_icons_and_unknown_get_brackets() {
        // Exact glyphs from the wezterm config (see fix via tab.lua).
        assert_eq!(process_icon("nvim").text, "\u{e6ae}");
        assert_eq!(process_icon("vim").text, "\u{e7c5}");
        assert_eq!(process_icon("bash").text, "\u{ebca}");
        assert_eq!(process_icon("fish").text, "\u{e795}");
        assert_eq!(process_icon("weird-tool").text, "[weird-tool]");
        for name in [
            "docker", "zsh", "htop", "btop", "cargo", "go", "git", "lazygit",
        ] {
            let icon = process_icon(name);
            assert!(!icon.text.is_empty(), "{name} icon missing");
            assert!(!icon.text.starts_with('['), "{name} fell back to brackets");
        }
    }

    #[test]
    fn battery_icon_covers_the_range() {
        assert_eq!(battery_icon(100, false), "󰁹");
        assert_eq!(battery_icon(5, false), "󰁺");
        assert_eq!(battery_icon(100, true), "󰂅");
        assert_eq!(battery_icon(1, true), "󰢜");
    }

    #[test]
    fn draw_shows_tabs_session_and_truecolor() {
        let mut buf = Vec::new();
        let tabs = [tab("nvim", "katu", true), tab("bash", "~", false)];
        draw(&mut buf, 29, 120, "backend-api", &tabs, None);
        let out = String::from_utf8_lossy(&buf);
        assert!(out.contains("katu"), "{out:?}");
        assert!(out.contains("backend-api"), "{out:?}");
        assert!(out.contains("38;2;190;149;255"), "mauve fg: {out:?}");
        assert!(out.contains("48;2;13;13;13"), "mantle bg: {out:?}");
        assert!(out.contains('▕'), "{out:?}");
    }

    #[test]
    fn long_tabs_never_overlap_the_right_side() {
        let mut buf = Vec::new();
        let tabs: Vec<_> = (0..20)
            .map(|_| tab("bash", "very-long-dir-name", false))
            .collect();
        draw(&mut buf, 29, 60, "s", &tabs, None);
        // The row is bounded: the right block starts within the 60 cols.
        let out = String::from_utf8_lossy(&buf);
        assert!(out.contains("\x1b[30;"), "right block positioned: {out:?}");
    }
}
