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

use std::collections::BTreeMap;

use katu_core::theme::{Segment as LayoutSegment, StatuslineConfig, ThemeConfig};

use super::render;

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

// In the `katu` theme, Urucum is spent only on the active window and the
// session block, the way a tiling WM spends color on an active border.
use crate::palette as katu_palette;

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
/// flat color-block look `craftzdog` needs).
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

/// Solarized dark — the palette the user's tmux statusline is built from.
/// Named after the official Solarized base labels; `NEAR_BLACK` is the
/// config's own custom text color for the light gray blocks (not a
/// standard Solarized value).
mod solarized {
    pub const BASE03: (u8, u8, u8) = (0x00, 0x2b, 0x36); // status bar bg
    pub const BASE02: (u8, u8, u8) = (0x07, 0x36, 0x42); // text on BASE2
    pub const BASE0: (u8, u8, u8) = (0x83, 0x94, 0x96); // inactive tab text
    pub const BASE1: (u8, u8, u8) = (0x93, 0xa1, 0xa1); // gray block bg
    pub const BASE2: (u8, u8, u8) = (0xee, 0xe8, 0xd5); // cream block bg
    pub const YELLOW: (u8, u8, u8) = (0xb5, 0x89, 0x00); // active-tab accent
    pub const NEAR_BLACK: (u8, u8, u8) = (0x15, 0x16, 0x1e); // text on BASE1
}

/// The machine's hostname (`gethostname(2)`); `"host"` if it can't be read.
fn hostname() -> String {
    let mut buf = [0u8; 256];
    let ok = unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) } == 0;
    if !ok {
        return "host".to_string();
    }
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    String::from_utf8_lossy(&buf[..end]).into_owned()
}

fn username() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("LOGNAME"))
        .unwrap_or_else(|_| "user".to_string())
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

/// Colors for [`draw_tab_bar`]: the layout `katu` and `shugyo` share,
/// recolored per theme. `waiting`/`busy`/`idle` are the AI agent marker
/// colors, shown both per-window and for a hidden popup's agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BarPalette {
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

const KATU_PALETTE: BarPalette = BarPalette {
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

/// Builds a tab-bar palette for a custom theme: its semantic colors laid
/// over the Katu tab bar's structure, with Katu's own value for any color
/// the theme leaves unset. Mirrors [`KATU_PALETTE`]'s assignment — accent
/// on the active session and zoom badge, attention on the date and the
/// waiting agent, muted on everything meant to recede.
fn custom_bar_palette(theme: &ThemeConfig) -> BarPalette {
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

const SHUGYO_PALETTE: BarPalette = BarPalette {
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

/// Draws the whole status row: tabs left, clock/battery/session right.
/// `popup_agent` flags an AI agent living in the (possibly hidden) popup.
/// Shared layout for `katu` and `shugyo`; only the colors differ.
fn draw_tab_bar(
    buf: &mut Vec<u8>,
    row: u16,
    cols: u16,
    session: &str,
    tabs: &[WindowTab],
    popup_agent: Option<crate::agents::AgentStatus>,
    palette: &BarPalette,
) {
    let agent_color = |agent: crate::agents::AgentStatus| match agent {
        crate::agents::AgentStatus::Waiting => palette.waiting,
        crate::agents::AgentStatus::Busy => palette.busy,
        crate::agents::AgentStatus::Idle => palette.idle,
    };

    let mut left = Vec::new();
    for (i, tab) in tabs.iter().enumerate() {
        let text_color = if tab.active {
            palette.active_text
        } else {
            palette.inactive_text
        };
        left.push(Segment::new(text_color, false, format!("  {}", i + 1)));
        let icon = process_icon(&tab.process);
        left.push(Segment::new(icon.fg, icon.bold, format!(" {}", icon.text)));
        left.push(Segment::new(
            text_color,
            tab.active,
            format!(" {}", tab.cwd),
        ));
        if tab.active && tab.zoomed {
            left.push(Segment::new(palette.zoom_badge, true, " Z"));
        }
        // AI agent marker: the robot glyph colored by how much attention
        // the agent needs (waiting for input pops the most).
        if let Some(agent) = tab.agent {
            // Trailing space: the glyph overflows its cell visually.
            left.push(Segment::new(agent_color(agent), true, " \u{f06a9} "));
        }
        left.push(Segment::new(palette.separator, false, " ▕"));
    }

    let (hour, clock) = local_time();
    let mut right = vec![
        Segment::new(palette.date, true, format!(" {CALENDAR}  {clock}")),
        Segment::new(palette.clock_icon, false, format!(" {}  ", TIME_ICONS[hour])),
    ];
    if let Some((capacity, charging)) = battery() {
        right.push(Segment::new(
            palette.battery,
            false,
            format!("{} ", battery_icon(capacity, charging)),
        ));
        right.push(Segment::new(palette.battery, true, format!("{capacity}% ")));
    }
    if let Some(agent) = popup_agent {
        // Trailing space: the glyph overflows its cell visually.
        right.push(Segment::new(agent_color(agent), true, " \u{f06a9} "));
    }
    right.push(Segment::new(
        palette.session_fg,
        true,
        format!("  󰍹  {session} "),
    ));

    compose(buf, row, cols, palette.base_bg, &left, &right);
}

/// Katu's own brand-colored status bar. See [`draw_tab_bar`] for the
/// layout; only the palette differs from `shugyo`.
pub fn draw_katu(
    buf: &mut Vec<u8>,
    row: u16,
    cols: u16,
    session: &str,
    tabs: &[WindowTab],
    popup_agent: Option<crate::agents::AgentStatus>,
) {
    draw_tab_bar(buf, row, cols, session, tabs, popup_agent, &KATU_PALETTE);
}

/// Ports the user's wezterm tab bar (IBM Carbon dark). See [`draw_tab_bar`]
/// for the layout; only the palette differs from `katu`.
pub fn draw_shugyo(
    buf: &mut Vec<u8>,
    row: u16,
    cols: u16,
    session: &str,
    tabs: &[WindowTab],
    popup_agent: Option<crate::agents::AgentStatus>,
) {
    draw_tab_bar(buf, row, cols, session, tabs, popup_agent, &SHUGYO_PALETTE);
}

/// The live session state a status bar reads, gathered by the caller so
/// the composable renderer takes one input rather than a long argument
/// list.
pub struct BarInput<'a> {
    pub session: &'a str,
    pub tabs: &'a [WindowTab],
    pub popup_agent: Option<crate::agents::AgentStatus>,
    /// 1-based (window, pane) of the focused pane, for the identity segment.
    pub location: (u32, u32),
}

/// Draws a user-defined theme: its own colors on the layout its
/// `[statusline]` block composes (segments left/right, separators, icons),
/// defaulting to the tab bar. Each segment reuses the same building blocks
/// as [`draw_tab_bar`] and [`draw_craftzdog`].
pub fn draw_custom(buf: &mut Vec<u8>, row: u16, cols: u16, input: &BarInput, theme: &CustomTheme) {
    let ctx = SegmentCtx {
        palette: &theme.palette,
        session: input.session,
        tabs: input.tabs,
        popup_agent: input.popup_agent,
        location: input.location,
        icons: theme.statusline.icons,
        separators: theme.statusline.separators,
    };
    let mut left = Vec::new();
    for segment in &theme.statusline.left {
        append_segment(&mut left, *segment, &ctx);
    }
    let mut right = Vec::new();
    for segment in &theme.statusline.right {
        append_segment(&mut right, *segment, &ctx);
    }
    compose(buf, row, cols, theme.palette.base_bg, &left, &right);
}

/// Everything the composable segments read from, gathered once per draw.
struct SegmentCtx<'a> {
    palette: &'a BarPalette,
    session: &'a str,
    tabs: &'a [WindowTab],
    popup_agent: Option<crate::agents::AgentStatus>,
    location: (u32, u32),
    icons: bool,
    separators: bool,
}

/// Appends one configured segment's render pieces to `out`, honoring the
/// `icons` and `separators` switches. Nerd Font glyphs (process, agent,
/// calendar/clock, battery, session) appear only when `icons` is on, so a
/// custom theme can be made font-free.
fn append_segment(out: &mut Vec<Segment>, segment: LayoutSegment, ctx: &SegmentCtx) {
    let palette = ctx.palette;
    let agent_color = |agent: crate::agents::AgentStatus| match agent {
        crate::agents::AgentStatus::Waiting => palette.waiting,
        crate::agents::AgentStatus::Busy => palette.busy,
        crate::agents::AgentStatus::Idle => palette.idle,
    };
    match segment {
        LayoutSegment::Tabs => {
            for (i, tab) in ctx.tabs.iter().enumerate() {
                let text_color = if tab.active {
                    palette.active_text
                } else {
                    palette.inactive_text
                };
                out.push(Segment::new(text_color, false, format!("  {}", i + 1)));
                if ctx.icons {
                    let icon = process_icon(&tab.process);
                    out.push(Segment::new(icon.fg, icon.bold, format!(" {}", icon.text)));
                }
                out.push(Segment::new(text_color, tab.active, format!(" {}", tab.cwd)));
                if tab.active && tab.zoomed {
                    out.push(Segment::new(palette.zoom_badge, true, " Z"));
                }
                if ctx.icons {
                    if let Some(agent) = tab.agent {
                        out.push(Segment::new(agent_color(agent), true, " \u{f06a9} "));
                    }
                }
                if ctx.separators {
                    out.push(Segment::new(palette.separator, false, " ▕"));
                }
            }
        }
        LayoutSegment::Clock => {
            let (hour, clock) = local_time();
            if ctx.icons {
                out.push(Segment::new(palette.date, true, format!(" {CALENDAR}  {clock}")));
                out.push(Segment::new(
                    palette.clock_icon,
                    false,
                    format!(" {}  ", TIME_ICONS[hour]),
                ));
            } else {
                out.push(Segment::new(palette.date, true, format!(" {clock} ")));
            }
        }
        LayoutSegment::Battery => {
            if let Some((capacity, charging)) = battery() {
                if ctx.icons {
                    out.push(Segment::new(
                        palette.battery,
                        false,
                        format!("{} ", battery_icon(capacity, charging)),
                    ));
                }
                out.push(Segment::new(palette.battery, true, format!("{capacity}% ")));
            }
        }
        LayoutSegment::Session => {
            if ctx.icons {
                if let Some(agent) = ctx.popup_agent {
                    out.push(Segment::new(agent_color(agent), true, " \u{f06a9} "));
                }
            }
            let glyph = if ctx.icons { "  󰍹  " } else { " " };
            out.push(Segment::new(
                palette.session_fg,
                true,
                format!("{glyph}{} ", ctx.session),
            ));
        }
        LayoutSegment::Host => {
            out.push(Segment::new(palette.active_text, true, format!(" {} ", hostname())));
        }
        LayoutSegment::Username => {
            out.push(Segment::new(palette.active_text, true, format!(" {} ", username())));
        }
        LayoutSegment::Identity => {
            let (win, pane) = ctx.location;
            out.push(Segment::new(
                palette.session_fg,
                true,
                format!(" {}:{win}.{pane} ", ctx.session),
            ));
        }
    }
}

/// Draws a pixel-faithful clone of the user's tmux statusline: identity
/// (`session:window.pane`) and username on the left in flat Solarized
/// blocks, window tabs (active tab gets a two-tone cream/yellow block,
/// inactive tabs are plain dim text — exactly the source config's
/// `window-status-format`), and the hostname on the right. No icons, no
/// separators between blocks — that absence is the source theme's actual
/// rendered look, not an omission.
pub fn draw_craftzdog(
    buf: &mut Vec<u8>,
    row: u16,
    cols: u16,
    session: &str,
    active_window: u32,
    active_pane: u32,
    tabs: &[WindowTab],
) {
    use solarized::{BASE0, BASE02, BASE03, BASE1, BASE2, NEAR_BLACK, YELLOW};

    let mut left = vec![
        Segment::styled(
            BASE02,
            BASE2,
            true,
            format!(" {session}:{active_window}.{active_pane} "),
        ),
        Segment::styled(NEAR_BLACK, BASE1, true, format!(" {} ", username())),
    ];
    for (i, tab) in tabs.iter().enumerate() {
        if tab.active {
            left.push(Segment::styled(
                YELLOW,
                BASE2,
                false,
                format!(" {} ", i + 1),
            ));
            left.push(Segment::styled(
                BASE2,
                YELLOW,
                false,
                format!(" {} ", tab.cwd),
            ));
        } else {
            left.push(Segment::new(
                BASE0,
                false,
                format!(" {}  {} ", i + 1, tab.cwd),
            ));
        }
    }

    let right = vec![Segment::styled(
        NEAR_BLACK,
        BASE1,
        true,
        format!(" {} ", hostname()),
    )];

    compose(buf, row, cols, BASE03, &left, &right);
}

fn compose(
    buf: &mut Vec<u8>,
    row: u16,
    cols: u16,
    base_bg: (u8, u8, u8),
    left: &[Segment],
    right: &[Segment],
) {
    render::move_to(buf, row, 0);
    // Paint the bar; ECH erases with the current background (BCE).
    buf.extend_from_slice(sgr(carbon::SUBTEXT1, base_bg, false).as_bytes());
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
        buf.extend_from_slice(
            sgr(segment.fg, segment.bg.unwrap_or(base_bg), segment.bold).as_bytes(),
        );
        buf.extend_from_slice(text.as_bytes());
    }

    if right_width <= cols {
        render::move_to(buf, row, cols - right_width);
        for segment in right {
            buf.extend_from_slice(
                sgr(segment.fg, segment.bg.unwrap_or(base_bg), segment.bold).as_bytes(),
            );
            buf.extend_from_slice(segment.text.as_bytes());
        }
    }
    buf.extend_from_slice(b"\x1b[0m");
}

/// SGR prefix: reset, optional bold, truecolor fg and bg.
fn sgr(fg: (u8, u8, u8), bg: (u8, u8, u8), bold: bool) -> String {
    let (r, g, b) = fg;
    let (br, bg_, bb) = bg;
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
        draw_shugyo(&mut buf, 29, 120, "s", &[with_agent], None);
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
        draw_shugyo(&mut buf, 29, 120, "backend-api", &tabs, None);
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
        draw_shugyo(&mut buf, 29, 60, "s", &tabs, None);
        // The row is bounded: the right block starts within the 60 cols.
        let out = String::from_utf8_lossy(&buf);
        assert!(out.contains("\x1b[30;"), "right block positioned: {out:?}");
    }

    #[test]
    fn katu_waiting_agent_marker_is_ocre_and_bold() {
        let mut buf = Vec::new();
        let mut with_agent = tab("claude", "katu", true);
        with_agent.agent = Some(crate::agents::AgentStatus::Waiting);
        draw_katu(&mut buf, 29, 120, "s", &[with_agent], None);
        let out = String::from_utf8_lossy(&buf);
        assert!(out.contains('\u{f06a9}'), "robot glyph: {out:?}");
        assert!(out.contains("38;2;217;160;91"), "ocre fg: {out:?}");
    }

    #[test]
    fn katu_shows_tabs_session_and_brand_palette() {
        let mut buf = Vec::new();
        let tabs = [tab("nvim", "katu", true), tab("bash", "~", false)];
        draw_katu(&mut buf, 29, 120, "backend-api", &tabs, None);
        let out = String::from_utf8_lossy(&buf);
        assert!(out.contains("katu"), "{out:?}");
        assert!(out.contains("backend-api"), "{out:?}");
        assert!(out.contains("38;2;200;90;60"), "urucum session fg: {out:?}");
        assert!(out.contains("48;2;26;28;25"), "jenipapo bg: {out:?}");
        assert!(out.contains('▕'), "{out:?}");
    }

    fn custom(theme: &ThemeConfig) -> CustomTheme {
        CustomTheme {
            palette: custom_bar_palette(theme),
            statusline: theme.statusline.clone().unwrap_or_default(),
        }
    }

    #[test]
    fn custom_theme_paints_its_own_accent_and_background() {
        use katu_core::theme::{Color, ThemeConfig};
        let theme = custom(&ThemeConfig {
            accent: Some(Color::new(0x26, 0x8b, 0xd2)),
            background: Some(Color::new(0x00, 0x2b, 0x36)),
            ..Default::default()
        });
        let mut buf = Vec::new();
        let tabs = [tab("nvim", "katu", true)];
        let input = BarInput {
            session: "backend-api",
            tabs: &tabs,
            popup_agent: None,
            location: (1, 1),
        };
        draw_custom(&mut buf, 29, 120, &input, &theme);
        let out = String::from_utf8_lossy(&buf);
        assert!(out.contains("38;2;38;139;210"), "custom accent fg: {out:?}");
        assert!(out.contains("48;2;0;43;54"), "custom background: {out:?}");
    }

    #[test]
    fn custom_statusline_composes_only_the_configured_segments() {
        use katu_core::theme::{Segment, StatuslineConfig, ThemeConfig};
        let mut theme = custom(&ThemeConfig::default());
        theme.statusline = StatuslineConfig {
            left: vec![Segment::Session],
            right: vec![Segment::Host],
            separators: false,
            icons: true,
        };
        let mut buf = Vec::new();
        let tabs = [tab("nvim", "katu", true)];
        let input = BarInput {
            session: "backend-api",
            tabs: &tabs,
            popup_agent: None,
            location: (1, 1),
        };
        draw_custom(&mut buf, 29, 120, &input, &theme);
        let out = String::from_utf8_lossy(&buf);
        assert!(out.contains("backend-api"), "session segment: {out:?}");
        // No tabs segment was configured, so no process icon is drawn.
        assert!(!out.contains('\u{e6ae}'), "tabs omitted: {out:?}");
        assert!(!out.contains('▕'), "separators off: {out:?}");
    }

    #[test]
    fn custom_statusline_without_icons_drops_nerd_font_glyphs() {
        use katu_core::theme::{Segment, StatuslineConfig, ThemeConfig};
        let mut theme = custom(&ThemeConfig::default());
        theme.statusline = StatuslineConfig {
            left: vec![Segment::Tabs],
            right: vec![Segment::Session],
            separators: true,
            icons: false,
        };
        let mut buf = Vec::new();
        let tabs = [tab("nvim", "katu", true)];
        let input = BarInput {
            session: "s",
            tabs: &tabs,
            popup_agent: None,
            location: (1, 1),
        };
        draw_custom(&mut buf, 29, 120, &input, &theme);
        let out = String::from_utf8_lossy(&buf);
        assert!(!out.contains('\u{e6ae}'), "process icon dropped: {out:?}");
        assert!(!out.contains('\u{f06a9}'), "agent glyph dropped: {out:?}");
        // The tab still renders its number and directory, just no glyphs.
        assert!(out.contains("katu"), "tab cwd present: {out:?}");
    }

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

    #[test]
    fn katu_long_tabs_never_overlap_the_right_side() {
        let mut buf = Vec::new();
        let tabs: Vec<_> = (0..20)
            .map(|_| tab("bash", "very-long-dir-name", false))
            .collect();
        draw_katu(&mut buf, 29, 60, "s", &tabs, None);
        let out = String::from_utf8_lossy(&buf);
        assert!(out.contains("\x1b[30;"), "right block positioned: {out:?}");
    }

    #[test]
    fn craftzdog_shows_identity_blocks_and_active_tab_two_tone() {
        let mut buf = Vec::new();
        let tabs = [tab("nvim", "katu", true), tab("bash", "docs", false)];
        draw_craftzdog(&mut buf, 29, 100, "backend-api", 1, 2, &tabs);
        let out = String::from_utf8_lossy(&buf);
        assert!(out.contains("backend-api:1.2"), "{out:?}");
        assert!(out.contains(&username()), "{out:?}");
        assert!(out.contains(&hostname()), "{out:?}");
        // Active tab: yellow-on-cream index, cream-on-yellow cwd.
        assert!(out.contains("38;2;181;137;0;48;2;238;232;213"), "{out:?}");
        assert!(out.contains("38;2;238;232;213;48;2;181;137;0"), "{out:?}");
        // Inactive tab: plain dim text, no block background.
        assert!(out.contains("38;2;131;148;150;48;2;0;43;54"), "{out:?}");
        // No icons, no separators — the source theme has neither.
        assert!(!out.contains('▕'), "{out:?}");
    }

    #[test]
    fn craftzdog_long_tabs_never_overlap_the_right_side() {
        let mut buf = Vec::new();
        let tabs: Vec<_> = (0..20)
            .map(|_| tab("bash", "very-long-directory-name", false))
            .collect();
        draw_craftzdog(&mut buf, 29, 60, "s", 1, 1, &tabs);
        let out = String::from_utf8_lossy(&buf);
        assert!(out.contains("\x1b[30;"), "right block positioned: {out:?}");
    }
}
