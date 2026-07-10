//! Session metadata shared between server and client.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionInfo {
    pub name: String,
    pub windows: u32,
    /// Number of clients currently attached.
    pub attached_clients: u32,
    /// Unix timestamp (seconds) of creation.
    pub created_unix: u64,
    /// Unix timestamp (seconds) of the last attach or input.
    pub last_activity_unix: u64,
    /// Whether the session's AI context file exists and is non-empty.
    pub ai_context_active: bool,
}
