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

/// Resolves an action binding like `prefix + v` to the byte pressed after
/// the prefix key. Only single printable keys are supported.
pub fn binding_key(binding: &str) -> Option<u8> {
    let binding = binding.trim().to_ascii_lowercase();
    let rest = binding.strip_prefix("prefix")?.trim_start();
    let rest = rest.strip_prefix('+')?.trim();
    let mut chars = rest.chars();
    let key = chars.next()?;
    if chars.next().is_some() || !key.is_ascii_graphic() {
        return None;
    }
    Some(key as u8)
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

    #[test]
    fn parses_binding_keys() {
        assert_eq!(binding_key("prefix + v"), Some(b'v'));
        assert_eq!(binding_key("prefix+h"), Some(b'h'));
        assert_eq!(binding_key("Prefix + D"), Some(b'd'));
    }

    #[test]
    fn rejects_bad_binding_keys() {
        assert_eq!(binding_key("v"), None);
        assert_eq!(binding_key("prefix + "), None);
        assert_eq!(binding_key("prefix + f1"), None);
        assert_eq!(binding_key("prefix + space"), None);
    }
}
