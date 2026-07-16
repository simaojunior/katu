//! Shared building blocks for katu: configuration, filesystem paths,
//! the client/server IPC protocol, and session metadata.

pub mod config;
pub mod keys;
pub mod paths;
pub mod protocol;
pub mod session;
pub mod theme;
pub mod timefmt;

/// Environment variable exposing the current session name inside a session.
pub const ENV_SESSION: &str = "KATU_SESSION";

/// Environment variable pointing external AI tools at the per-session
/// context file (see PRD §4.3).
pub const ENV_AI_CONTEXT: &str = "KATU_AI_CONTEXT";

/// Name used when the user starts katu without naming a session.
pub const DEFAULT_SESSION_NAME: &str = "main";

/// Validates a session name so it is safe to embed in file names.
pub fn validate_session_name(name: &str) -> Result<(), InvalidSessionName> {
    if name.is_empty() || name.len() > 64 {
        return Err(InvalidSessionName(name.to_string()));
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(InvalidSessionName(name.to_string()));
    }
    Ok(())
}

#[derive(Debug, thiserror::Error)]
#[error("invalid session name {0:?}: use letters, digits, '-' or '_' (max 64 chars)")]
pub struct InvalidSessionName(pub String);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_simple_names() {
        for name in ["main", "backend-api", "frontend_ui", "a1"] {
            assert!(validate_session_name(name).is_ok(), "{name}");
        }
    }

    #[test]
    fn rejects_unsafe_names() {
        for name in [
            "",
            " ",
            "a/b",
            "../etc",
            "name with spaces",
            &"x".repeat(65),
        ] {
            assert!(validate_session_name(name).is_err(), "{name:?}");
        }
    }
}
