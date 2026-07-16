//! Status-bar building blocks: the widgets a bar reads from the system —
//! the per-process icon, battery, clock, hostname, and username.

use super::palette::carbon;
use super::Segment;

/// The machine's hostname (`gethostname(2)`); `"host"` if it can't be read.
pub(super) fn hostname() -> String {
    let mut buf = [0u8; 256];
    let ok = unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) } == 0;
    if !ok {
        return "host".to_string();
    }
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    String::from_utf8_lossy(&buf[..end]).into_owned()
}

pub(super) fn username() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("LOGNAME"))
        .unwrap_or_else(|_| "user".to_string())
}

/// wezterm.nerdfonts.fa_calendar
pub(super) const CALENDAR: &str = "";

/// Hour → clock glyph, copied from the wezterm config.
pub(super) const TIME_ICONS: [&str; 24] = [
    "", "", "", "", "", "", "", "", "", "", "󰗲", "", "", "󰗲", "", "", "", "", "",
    "󰗲", "", "", "", "",
];

/// Process → colored icon; the glyphs come from the wezterm config.
pub(super) fn process_icon(name: &str) -> Segment {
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
pub(super) fn battery() -> Option<(u8, bool)> {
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

pub(super) fn battery_icon(capacity: u8, charging: bool) -> &'static str {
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
pub(super) fn local_time() -> (usize, String) {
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
