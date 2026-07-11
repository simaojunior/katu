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

/// A parsed action binding: either a key pressed after the prefix, or a
/// direct Alt chord (terminals send Alt+key as ESC key).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyBinding {
    Prefixed(u8),
    Alt(u8),
}

/// Parses `prefix + v` or `alt + v` forms. Case matters for Alt keys
/// (`alt + H` is Alt+Shift+h); prefix keys are case-insensitive.
pub fn parse_binding(binding: &str) -> Option<KeyBinding> {
    let binding = binding.trim();
    let lower = binding.to_ascii_lowercase();
    let (rest, alt) = if lower.starts_with("prefix") {
        (&binding["prefix".len()..], false)
    } else if lower.starts_with("alt") {
        (&binding["alt".len()..], true)
    } else {
        return None;
    };
    let rest = rest.trim_start().strip_prefix('+')?.trim();
    let mut chars = rest.chars();
    let key = chars.next()?;
    if chars.next().is_some() || !key.is_ascii_graphic() {
        return None;
    }
    if alt {
        // Alt+[ and Alt+] are ESC [ / ESC ] — the CSI/OSC introducers —
        // and cannot be distinguished from terminal escape sequences.
        if key == '[' || key == ']' || key == 'O' {
            return None;
        }
        Some(KeyBinding::Alt(key as u8))
    } else {
        Some(KeyBinding::Prefixed(key.to_ascii_lowercase() as u8))
    }
}

/// Resolves an action binding like `prefix + v` to the byte pressed after
/// the prefix key. Only single printable keys are supported.
pub fn binding_key(binding: &str) -> Option<u8> {
    match parse_binding(binding) {
        Some(KeyBinding::Prefixed(key)) => Some(key),
        _ => None,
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

    #[test]
    fn parses_alt_bindings_preserving_case() {
        assert_eq!(parse_binding("alt + h"), Some(KeyBinding::Alt(b'h')));
        assert_eq!(parse_binding("alt + H"), Some(KeyBinding::Alt(b'H')));
        assert_eq!(parse_binding("Alt+z"), Some(KeyBinding::Alt(b'z')));
        assert_eq!(parse_binding(r"alt + \"), Some(KeyBinding::Alt(b'\\')));
        assert_eq!(parse_binding("alt + -"), Some(KeyBinding::Alt(b'-')));
        assert_eq!(
            parse_binding("prefix + V"),
            Some(KeyBinding::Prefixed(b'v'))
        );
    }

    #[test]
    fn rejects_ambiguous_alt_keys() {
        // ESC [ / ESC ] / ESC O introduce terminal escape sequences.
        assert_eq!(parse_binding("alt + ["), None);
        assert_eq!(parse_binding("alt + ]"), None);
        assert_eq!(parse_binding("alt + O"), None);
    }
}
