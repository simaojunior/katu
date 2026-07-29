//! Human-readable durations for `katu list`.

/// Formats the elapsed seconds since an event, e.g. `45s`, `12m`, `2h`, `3d`.
pub fn humanize_secs(elapsed_secs: u64) -> String {
    match elapsed_secs {
        0..=59 => format!("{elapsed_secs}s"),
        60..=3_599 => format!("{}m", elapsed_secs / 60),
        3_600..=86_399 => format!("{}h", elapsed_secs / 3_600),
        _ => format!("{}d", elapsed_secs / 86_400),
    }
}

pub fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Formats how long until `target_unix`, e.g. `3h 20m`, `45m`, `2d 4h`, or
/// `<1m` when it is imminent. `None` once the instant has passed — the
/// caller decides how to phrase an already-elapsed window.
pub fn humanize_until(target_unix: u64, now_unix: u64) -> Option<String> {
    let remaining = target_unix.checked_sub(now_unix).filter(|secs| *secs > 0)?;
    let label = match remaining {
        0..=59 => "<1m".to_owned(),
        60..=3_599 => format!("{}m", remaining / 60),
        3_600..=86_399 => {
            let hours = remaining / 3_600;
            let minutes = (remaining % 3_600) / 60;
            two_unit(hours, 'h', minutes, 'm')
        }
        _ => {
            let days = remaining / 86_400;
            let hours = (remaining % 86_400) / 3_600;
            two_unit(days, 'd', hours, 'h')
        }
    };
    Some(label)
}

/// `3h 20m` when the smaller unit is non-zero, else just `3h`.
fn two_unit(major: u64, major_unit: char, minor: u64, minor_unit: char) -> String {
    if minor > 0 {
        format!("{major}{major_unit} {minor}{minor_unit}")
    } else {
        format!("{major}{major_unit}")
    }
}

/// Parses an ISO-8601 instant (`2026-07-24T20:00:00Z`, or with a numeric
/// `+HH:MM` / `-HHMM` offset) into Unix seconds. Fractional seconds are
/// accepted and dropped. `None` for any shape it doesn't recognize — the
/// endpoint's reset stamp is then shown as-is rather than mis-parsed.
pub fn parse_iso8601_to_unix(text: &str) -> Option<u64> {
    let text = text.trim();
    let (date, rest) = text.split_once(['T', 't'])?;
    let mut date_parts = date.split('-');
    let year: i64 = date_parts.next()?.parse().ok()?;
    let month: u32 = date_parts.next()?.parse().ok()?;
    let day: u32 = date_parts.next()?.parse().ok()?;
    if date_parts.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }

    // Split the time from its trailing zone designator (`Z`, `+..`, `-..`).
    let (time, zone) = split_zone(rest);
    let mut time_parts = time.split(':');
    let hour: i64 = time_parts.next()?.parse().ok()?;
    let minute: i64 = time_parts.next().unwrap_or("0").parse().ok()?;
    // Seconds may carry a fractional part; only the whole seconds matter.
    let seconds_field = time_parts.next().unwrap_or("0");
    let second: i64 = seconds_field
        .split_once('.')
        .map_or(seconds_field, |(whole, _frac)| whole)
        .parse()
        .ok()?;
    if !(0..=23).contains(&hour) || !(0..=59).contains(&minute) || !(0..=60).contains(&second) {
        return None;
    }

    let offset_seconds = parse_zone(zone)?;
    let days = days_from_civil(year, month, day);
    let utc = days * 86_400 + hour * 3_600 + minute * 60 + second - offset_seconds;
    u64::try_from(utc).ok()
}

/// Separates the time-of-day from its zone suffix. A leading `-`/`+` after
/// the seconds starts the offset; a `Z` (any case) ends the string.
fn split_zone(time_with_zone: &str) -> (&str, &str) {
    if let Some(stripped) = time_with_zone
        .strip_suffix('Z')
        .or_else(|| time_with_zone.strip_suffix('z'))
    {
        return (stripped, "Z");
    }
    // The offset sign never appears in the time itself, so the last `+`/`-`
    // marks where the zone begins.
    match time_with_zone.rfind(['+', '-']) {
        Some(pos) => (&time_with_zone[..pos], &time_with_zone[pos..]),
        None => (time_with_zone, "Z"),
    }
}

/// Zone offset in seconds east of UTC. `Z`/empty is zero; otherwise a signed
/// `HH:MM` or `HHMM`.
fn parse_zone(zone: &str) -> Option<i64> {
    if zone.is_empty() || zone.eq_ignore_ascii_case("Z") {
        return Some(0);
    }
    let (sign, rest) = match zone.split_at(1) {
        ("+", rest) => (1, rest),
        ("-", rest) => (-1, rest),
        _ => return None,
    };
    let (hours, minutes) = match rest.split_once(':') {
        Some((hours, minutes)) => (hours, minutes),
        None if rest.len() == 4 => (&rest[..2], &rest[2..]),
        None => (rest, "0"),
    };
    let hours: i64 = hours.parse().ok()?;
    let minutes: i64 = minutes.parse().ok()?;
    Some(sign * (hours * 3_600 + minutes * 60))
}

/// Days between the epoch and a proleptic-Gregorian date (Hinnant's
/// `days_from_civil`), so a UTC instant needs no calendar dependency.
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let month = i64::from(month);
    let day = i64::from(day);
    let day_of_year = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn humanizes_each_unit() {
        assert_eq!(humanize_secs(0), "0s");
        assert_eq!(humanize_secs(59), "59s");
        assert_eq!(humanize_secs(60), "1m");
        assert_eq!(humanize_secs(3_599), "59m");
        assert_eq!(humanize_secs(7_200), "2h");
        assert_eq!(humanize_secs(200_000), "2d");
    }

    #[test]
    fn humanize_until_reports_the_gap_at_each_scale() {
        let now = 1_000_000;
        assert_eq!(humanize_until(now + 30, now).as_deref(), Some("<1m"));
        assert_eq!(humanize_until(now + 45 * 60, now).as_deref(), Some("45m"));
        // 3h 20m and a whole-hour case that drops the minutes.
        assert_eq!(
            humanize_until(now + 3 * 3_600 + 20 * 60, now).as_deref(),
            Some("3h 20m")
        );
        assert_eq!(humanize_until(now + 2 * 3_600, now).as_deref(), Some("2h"));
        assert_eq!(
            humanize_until(now + 2 * 86_400 + 4 * 3_600, now).as_deref(),
            Some("2d 4h")
        );
        assert_eq!(humanize_until(now + 3 * 86_400, now).as_deref(), Some("3d"));
    }

    #[test]
    fn humanize_until_is_none_once_elapsed() {
        assert_eq!(humanize_until(100, 100), None, "exactly now");
        assert_eq!(humanize_until(100, 200), None, "already past");
    }

    #[test]
    fn parses_utc_iso8601() {
        // Anchors cross-checked with `date -u`.
        assert_eq!(parse_iso8601_to_unix("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(
            parse_iso8601_to_unix("2000-01-01T00:00:00Z"),
            Some(946_684_800)
        );
        assert_eq!(
            parse_iso8601_to_unix("2026-07-24T20:00:00Z"),
            Some(1_784_923_200)
        );
    }

    #[test]
    fn applies_numeric_zone_offsets() {
        // 22:30+02:30 and 18:00-02:00 are both 20:00Z.
        let utc = parse_iso8601_to_unix("2026-07-24T20:00:00Z");
        assert_eq!(parse_iso8601_to_unix("2026-07-24T22:30:00+02:30"), utc);
        assert_eq!(parse_iso8601_to_unix("2026-07-24T18:00:00-0200"), utc);
    }

    #[test]
    fn drops_fractional_seconds() {
        assert_eq!(
            parse_iso8601_to_unix("2026-07-24T20:00:00.512Z"),
            Some(1_784_923_200)
        );
    }

    #[test]
    fn rejects_malformed_stamps() {
        assert_eq!(parse_iso8601_to_unix("not a date"), None);
        assert_eq!(parse_iso8601_to_unix("2026-07-24"), None, "no time");
        assert_eq!(parse_iso8601_to_unix("2026-13-01T00:00:00Z"), None, "month");
        assert_eq!(parse_iso8601_to_unix("2026-07-24T25:00:00Z"), None, "hour");
    }
}
