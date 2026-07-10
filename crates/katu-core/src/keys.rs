//! Parsing of key binding descriptions like `ctrl+space` into raw bytes.

/// Resolves a prefix binding such as `ctrl+space` or `ctrl+a` to the raw
/// control byte a terminal sends for it. Returns `None` for descriptions
/// that don't map to a single control byte.
pub fn parse_prefix(binding: &str) -> Option<u8> {
    let binding = binding.trim().to_ascii_lowercase();
    let key = binding.strip_prefix("ctrl+")?;
    match key {
        // Ctrl+Space is NUL on every mainstream terminal.
        "space" => Some(0x00),
        _ => {
            let c = key.chars().next()?;
            if key.len() == 1 && c.is_ascii_lowercase() {
                Some(c as u8 - b'a' + 1)
            } else {
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ctrl_space() {
        assert_eq!(parse_prefix("ctrl+space"), Some(0x00));
        assert_eq!(parse_prefix("Ctrl+Space"), Some(0x00));
    }

    #[test]
    fn parses_ctrl_letters() {
        assert_eq!(parse_prefix("ctrl+a"), Some(0x01));
        assert_eq!(parse_prefix("ctrl+b"), Some(0x02));
        assert_eq!(parse_prefix("ctrl+z"), Some(0x1a));
    }

    #[test]
    fn rejects_unknown_bindings() {
        assert_eq!(parse_prefix("alt+x"), None);
        assert_eq!(parse_prefix("ctrl+"), None);
        assert_eq!(parse_prefix("ctrl+f1"), None);
    }
}
