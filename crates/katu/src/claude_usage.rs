//! Reads Claude Code subscription plan usage from Anthropic's OAuth usage
//! endpoint, reusing the OAuth token the CLI already stores.
//!
//! Transcripts carry per-turn token counts but not plan utilization, so the
//! 5-hour / weekly window percentages have to be fetched. The token lives in
//! `~/.claude/.credentials.json` (0600 on this platform; there is no keychain
//! fallback on Linux). This module only ever reads that token and sends it to
//! `api.anthropic.com`; it never refreshes it — that would rotate the token
//! Claude Code itself depends on — and never persists it. The whole feature
//! is gated behind `[ai] usage_panel` because the endpoint is undocumented.

use std::path::PathBuf;
use std::time::Duration;

use katu_core::config::expand_tilde;
use katu_core::timefmt;

/// Undocumented endpoint the `/usage` slash command reads; returns the
/// per-window plan utilization.
const USAGE_URL: &str = "https://api.anthropic.com/api/oauth/usage";
/// Beta gate the CLI sends for OAuth-authenticated requests.
const OAUTH_BETA: &str = "oauth-2025-04-20";
/// Presented as the CLI so the request looks like the tool that owns the token.
const USER_AGENT: &str = "claude-code/2.1.0";
const CREDENTIALS_PATH: &str = "~/.claude/.credentials.json";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);

/// Why a usage read failed. `is_recoverable` distinguishes "try again later"
/// from "the user must re-run `claude`".
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum UsageError {
    /// The client policy gate: `[ai] usage_panel` is not enabled. Produced by
    /// the client wrapper, never by the HTTP path itself.
    #[error("set `[ai] usage_panel = true` in katu.toml to enable this")]
    Disabled,
    #[error("no Claude credentials found — run `claude` and sign in")]
    NotSignedIn,
    #[error("Claude login expired — run `claude` to refresh it")]
    TokenExpired,
    #[error("Claude rejected the stored token — run `claude` to sign in again")]
    Unauthorized,
    #[error("Anthropic is rate limiting usage checks — try again in a few minutes")]
    RateLimited,
    #[error("Anthropic returned HTTP {0}")]
    Server(u16),
    #[error("network error: {0}")]
    Network(String),
    #[error("could not read Anthropic's usage response")]
    Malformed,
}

impl UsageError {
    /// Whether retrying — without the user re-authenticating — could succeed.
    pub fn is_recoverable(&self) -> bool {
        match self {
            Self::RateLimited | Self::Network(_) | Self::Server(_) => true,
            Self::Disabled
            | Self::NotSignedIn
            | Self::TokenExpired
            | Self::Unauthorized
            | Self::Malformed => false,
        }
    }
}

/// The OAuth credential Claude Code stores, as much of it as katu needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Credentials {
    pub access_token: String,
    /// Unix seconds; `None` when the file omits the expiry.
    pub expires_at: Option<u64>,
    pub subscription_type: Option<String>,
}

impl Credentials {
    /// Decodes the `claudeAiOauth` object from a `.credentials.json` body.
    /// `None` when the shape is missing or the token is blank.
    pub fn from_json_bytes(bytes: &[u8]) -> Option<Self> {
        let root: serde_json::Value = serde_json::from_slice(bytes).ok()?;
        let oauth = root.get("claudeAiOauth")?;
        let access_token = oauth.get("accessToken")?.as_str()?.trim().to_owned();
        if access_token.is_empty() {
            return None;
        }
        // `expiresAt` is milliseconds since the epoch.
        let expires_at = oauth
            .get("expiresAt")
            .and_then(|value| value.as_f64())
            .map(|millis| (millis / 1000.0) as u64);
        let subscription_type = oauth
            .get("subscriptionType")
            .and_then(|value| value.as_str())
            .map(str::to_owned);
        Some(Self {
            access_token,
            expires_at,
            subscription_type,
        })
    }
}

/// One rate-limit window (a 5-hour or weekly cap) and how much of it is spent.
#[derive(Debug, Clone, PartialEq)]
pub struct UsageWindow {
    pub label: String,
    /// Percent of the window consumed, 0.0–100.0.
    pub used_percent: f64,
    /// Absolute reset time as the API reports it (ISO-8601). The popup shows
    /// it as a countdown (see `usage_popup::reset_label`).
    pub resets_at: Option<String>,
}

/// A plan-usage reading: the windows, plus the plan label for context.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UsageSnapshot {
    pub plan_label: Option<String>,
    pub windows: Vec<UsageWindow>,
}

impl UsageSnapshot {
    /// Parses the usage endpoint's JSON. Two shapes coexist and the live
    /// endpoint sends both at once: named keys (`five_hour`, `seven_day`, …)
    /// and a newer `limits` array. A `limits` entry describing a window a
    /// named key already covers (same reset time) is dropped; otherwise it
    /// replaces a same-labelled entry and, once the named keys go, stands alone.
    pub fn from_json(object: &serde_json::Value) -> Self {
        const NAMED: &[(&str, &str)] = &[
            ("five_hour", "5h limit"),
            ("seven_day", "Weekly limit"),
            ("seven_day_opus", "Weekly (Opus)"),
            ("seven_day_sonnet", "Weekly (Sonnet)"),
        ];
        let mut windows: Vec<UsageWindow> = NAMED
            .iter()
            .filter_map(|(key, label)| window_from_named(object.get(key)?, label))
            .collect();

        if let Some(limits) = object.get("limits").and_then(|value| value.as_array()) {
            for limit in limits {
                if limit.get("is_active").and_then(|value| value.as_bool()) == Some(false) {
                    continue;
                }
                let Some(used_percent) = limit.get("percent").and_then(|value| value.as_f64())
                else {
                    continue;
                };
                let label = limit_label(limit);
                let resets_at = limit
                    .get("resets_at")
                    .and_then(|value| value.as_str())
                    .map(str::to_owned);
                // Same reset time as a window we already have → same window,
                // worse label. Keep the one that's there.
                let duplicates_named = resets_at.is_some()
                    && windows.iter().any(|window| window.resets_at == resets_at);
                if duplicates_named {
                    continue;
                }
                windows.retain(|window| window.label != label);
                windows.push(UsageWindow {
                    label,
                    used_percent,
                    resets_at,
                });
            }
        }

        Self {
            plan_label: None,
            windows,
        }
    }
}

fn window_from_named(raw: &serde_json::Value, label: &str) -> Option<UsageWindow> {
    let used_percent = raw.get("utilization").and_then(|value| value.as_f64())?;
    let resets_at = raw
        .get("resets_at")
        .and_then(|value| value.as_str())
        .map(str::to_owned);
    Some(UsageWindow {
        label: label.to_owned(),
        used_percent,
        resets_at,
    })
}

fn limit_label(limit: &serde_json::Value) -> String {
    let scoped_model = limit
        .get("scope")
        .and_then(|scope| scope.get("model"))
        .and_then(|model| model.get("display_name"))
        .and_then(|value| value.as_str())
        .filter(|name| !name.is_empty());
    let group = limit
        .get("group")
        .and_then(|value| value.as_str())
        .or_else(|| limit.get("kind").and_then(|value| value.as_str()))
        .unwrap_or("limit");
    match scoped_model {
        Some(model) => format!("{} ({model})", capitalize(group)),
        None => format!("{} limit", capitalize(group)),
    }
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

fn credentials_path() -> PathBuf {
    expand_tilde(CREDENTIALS_PATH)
}

/// Reads and decodes the stored OAuth credential; a missing or malformed
/// file means the user hasn't signed into Claude Code here.
pub fn load_credentials() -> Result<Credentials, UsageError> {
    let bytes = std::fs::read(credentials_path()).map_err(|_| UsageError::NotSignedIn)?;
    Credentials::from_json_bytes(&bytes).ok_or(UsageError::NotSignedIn)
}

/// Fetches the current plan-usage snapshot. Reports expiry rather than
/// refreshing the token (Claude Code owns that lifecycle).
pub fn fetch_snapshot() -> Result<UsageSnapshot, UsageError> {
    let credentials = load_credentials()?;
    if let Some(expires_at) = credentials.expires_at {
        if expires_at <= timefmt::now_unix() {
            return Err(UsageError::TokenExpired);
        }
    }

    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(REQUEST_TIMEOUT))
        .http_status_as_error(false)
        .build()
        .into();
    let mut response = agent
        .get(USAGE_URL)
        .header(
            "Authorization",
            &format!("Bearer {}", credentials.access_token),
        )
        .header("Accept", "application/json")
        .header("anthropic-beta", OAUTH_BETA)
        .header("User-Agent", USER_AGENT)
        .call()
        .map_err(|error| UsageError::Network(error.to_string()))?;

    match response.status().as_u16() {
        200 => {}
        401 | 403 => return Err(UsageError::Unauthorized),
        429 => return Err(UsageError::RateLimited),
        other => return Err(UsageError::Server(other)),
    }

    let body = response
        .body_mut()
        .read_to_string()
        .map_err(|_| UsageError::Malformed)?;
    let value: serde_json::Value =
        serde_json::from_str(&body).map_err(|_| UsageError::Malformed)?;
    let mut snapshot = UsageSnapshot::from_json(&value);
    snapshot.plan_label = credentials.subscription_type.as_deref().map(capitalize);
    Ok(snapshot)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recoverable_errors_are_the_transient_ones() {
        assert!(UsageError::RateLimited.is_recoverable());
        assert!(UsageError::Server(500).is_recoverable());
        assert!(UsageError::Network("dns".into()).is_recoverable());
        assert!(!UsageError::Disabled.is_recoverable());
        assert!(!UsageError::NotSignedIn.is_recoverable());
        assert!(!UsageError::TokenExpired.is_recoverable());
        assert!(!UsageError::Unauthorized.is_recoverable());
    }

    #[test]
    fn decodes_the_claude_credentials_shape() {
        let json = br#"{
            "claudeAiOauth": {
                "accessToken": "  tok-123  ",
                "expiresAt": 1783721627007,
                "subscriptionType": "max",
                "refreshToken": "ignored"
            }
        }"#;
        let creds = Credentials::from_json_bytes(json).expect("decodes");
        assert_eq!(creds.access_token, "tok-123", "token is trimmed");
        assert_eq!(creds.expires_at, Some(1_783_721_627), "ms -> seconds");
        assert_eq!(creds.subscription_type.as_deref(), Some("max"));
    }

    #[test]
    fn rejects_missing_or_blank_tokens() {
        assert!(Credentials::from_json_bytes(b"not json").is_none());
        assert!(
            Credentials::from_json_bytes(b"{}").is_none(),
            "no oauth key"
        );
        let blank = br#"{"claudeAiOauth": {"accessToken": "   "}}"#;
        assert!(Credentials::from_json_bytes(blank).is_none());
    }

    #[test]
    fn credentials_without_expiry_decode() {
        let json = br#"{"claudeAiOauth": {"accessToken": "tok"}}"#;
        let creds = Credentials::from_json_bytes(json).expect("decodes");
        assert_eq!(creds.expires_at, None);
        assert_eq!(creds.subscription_type, None);
    }

    #[test]
    fn parses_the_older_named_window_shape() {
        let value: serde_json::Value = serde_json::from_str(
            r#"{
                "five_hour": {"utilization": 42.5, "resets_at": "2026-07-24T20:00:00Z"},
                "seven_day": {"utilization": 12.0}
            }"#,
        )
        .unwrap();
        let snapshot = UsageSnapshot::from_json(&value);
        assert_eq!(snapshot.windows.len(), 2);
        assert_eq!(snapshot.windows[0].label, "5h limit");
        assert_eq!(snapshot.windows[0].used_percent, 42.5);
        assert_eq!(
            snapshot.windows[0].resets_at.as_deref(),
            Some("2026-07-24T20:00:00Z")
        );
        assert_eq!(snapshot.windows[1].label, "Weekly limit");
        assert_eq!(snapshot.windows[1].resets_at, None);
    }

    #[test]
    fn parses_the_newer_limits_array_with_model_scope() {
        let value: serde_json::Value = serde_json::from_str(
            r#"{
                "limits": [
                    {"group": "weekly", "percent": 30.0,
                     "scope": {"model": {"display_name": "Opus"}},
                     "resets_at": "2026-07-28T00:00:00Z"},
                    {"kind": "five_hour", "percent": 8.0}
                ]
            }"#,
        )
        .unwrap();
        let snapshot = UsageSnapshot::from_json(&value);
        assert_eq!(snapshot.windows.len(), 2);
        assert_eq!(snapshot.windows[0].label, "Weekly (Opus)");
        assert_eq!(snapshot.windows[0].used_percent, 30.0);
        assert_eq!(snapshot.windows[1].label, "Five_hour limit");
    }

    #[test]
    fn limits_entries_supersede_named_windows_and_skip_inactive() {
        let value: serde_json::Value = serde_json::from_str(
            r#"{
                "seven_day": {"utilization": 42.5},
                "limits": [
                    {"group": "weekly", "percent": 55.0, "is_active": true},
                    {"kind": "five_hour", "percent": 99.0, "is_active": false}
                ]
            }"#,
        )
        .unwrap();
        let snapshot = UsageSnapshot::from_json(&value);
        // The named "Weekly limit" window is replaced in place by the matching
        // limits entry, and the inactive five-hour entry is dropped entirely.
        let labels: Vec<&str> = snapshot.windows.iter().map(|w| w.label.as_str()).collect();
        assert_eq!(labels, vec!["Weekly limit"]);
        assert_eq!(
            snapshot.windows[0].used_percent, 55.0,
            "utilization -> percent"
        );
    }

    #[test]
    fn live_shape_shows_each_window_once_by_reset_time() {
        // The real endpoint populates a named key AND a limits entry for the
        // same window (identical resets_at); it must not render twice. The
        // inactive weekly limits entry is dropped, leaving the named weekly.
        let value: serde_json::Value = serde_json::from_str(
            r#"{
                "five_hour": {"utilization": 84.0, "resets_at": "2026-07-24T23:20:00Z"},
                "seven_day": {"utilization": 17.0, "resets_at": "2026-07-28T19:00:00Z"},
                "seven_day_opus": null,
                "limits": [
                    {"kind": "session", "group": "session", "percent": 84,
                     "resets_at": "2026-07-24T23:20:00Z", "scope": null, "is_active": true},
                    {"kind": "weekly_all", "group": "weekly", "percent": 17,
                     "resets_at": "2026-07-28T19:00:00Z", "scope": null, "is_active": false}
                ]
            }"#,
        )
        .unwrap();
        let snapshot = UsageSnapshot::from_json(&value);
        let labels: Vec<&str> = snapshot.windows.iter().map(|w| w.label.as_str()).collect();
        assert_eq!(labels, vec!["5h limit", "Weekly limit"], "{snapshot:?}");
        assert_eq!(snapshot.windows[0].used_percent, 84.0);
        assert_eq!(snapshot.windows[1].used_percent, 17.0);
    }

    #[test]
    fn empty_response_yields_no_windows() {
        let snapshot = UsageSnapshot::from_json(&serde_json::json!({}));
        assert!(snapshot.windows.is_empty());
        assert_eq!(snapshot.plan_label, None);
    }
}
