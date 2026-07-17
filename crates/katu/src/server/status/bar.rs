//! The status-bar renderers: the shared tab bar (`katu`/`shugyo`), the
//! `craftzdog` flat blocks, the composable custom layout, and the
//! compositor that lays segments left and right within the row.

use katu_core::theme::Segment as LayoutSegment;

use crate::server::render;

use super::palette::{carbon, solarized, KATU_PALETTE, SHUGYO_PALETTE};
use super::parts::{
    battery, battery_icon, hostname, local_time, process_icon, username, CALENDAR, TIME_ICONS,
};
use super::{BarPalette, CustomTheme, Segment, WindowTab};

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
        Segment::new(
            palette.clock_icon,
            false,
            format!(" {}  ", TIME_ICONS[hour]),
        ),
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
                out.push(Segment::new(
                    text_color,
                    tab.active,
                    format!(" {}", tab.cwd),
                ));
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
                out.push(Segment::new(
                    palette.date,
                    true,
                    format!(" {CALENDAR}  {clock}"),
                ));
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
            out.push(Segment::new(
                palette.active_text,
                true,
                format!(" {} ", hostname()),
            ));
        }
        LayoutSegment::Username => {
            out.push(Segment::new(
                palette.active_text,
                true,
                format!(" {} ", username()),
            ));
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
    use super::super::palette::custom_bar_palette;
    use super::super::CustomTheme;
    use super::*;
    use katu_core::theme::ThemeConfig;

    fn tab(process: &str, cwd: &str, active: bool) -> WindowTab {
        WindowTab {
            process: process.into(),
            cwd: cwd.into(),
            active,
            zoomed: false,
            agent: None,
        }
    }

    fn custom(theme: &ThemeConfig) -> CustomTheme {
        CustomTheme {
            palette: custom_bar_palette(theme),
            statusline: theme.statusline.clone().unwrap_or_default(),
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

    #[test]
    fn custom_theme_paints_its_own_accent_and_background() {
        use katu_core::theme::Color;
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
        use katu_core::theme::{Segment, StatuslineConfig};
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
        use katu_core::theme::{Segment, StatuslineConfig};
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
