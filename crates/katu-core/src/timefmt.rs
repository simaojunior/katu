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

/// Current time as Unix seconds.
pub fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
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
}
