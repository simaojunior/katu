//! Discovery of AI agents (Claude Code publishes `claude agents --json`)
//! and mapping them to katu panes via /proc ancestry: an agent belongs to
//! the pane whose shell is among its ancestor processes.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{OnceLock, RwLock};

use serde::Deserialize;

/// Ordered by how much attention the agent needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum AgentStatus {
    Idle,
    Busy,
    /// Blocked on user input — the one you want to see first.
    Waiting,
}

impl AgentStatus {
    pub fn parse(raw: &str) -> Self {
        let raw = raw.to_ascii_lowercase();
        if raw.contains("wait") {
            Self::Waiting
        } else if raw.contains("busy") || raw.contains("work") {
            Self::Busy
        } else {
            Self::Idle
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Busy => "busy",
            Self::Idle => "idle",
        }
    }
}

/// One agent as reported by `<ai command> agents --json`.
#[derive(Debug, Clone, Deserialize)]
pub struct Agent {
    pub pid: u32,
    #[serde(default)]
    pub cwd: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub status: String,
    #[serde(rename = "startedAt", default)]
    pub started_at_ms: u64,
}

impl Agent {
    pub fn status(&self) -> AgentStatus {
        AgentStatus::parse(&self.status)
    }
}

/// Asks the AI CLI for its running agents; empty when the CLI is missing,
/// too old to support `agents --json`, or has none.
pub fn discover(ai_binary: &str) -> Vec<Agent> {
    let Ok(output) = std::process::Command::new(ai_binary)
        .args(["agents", "--json"])
        .output()
    else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    serde_json::from_slice(&output.stdout).unwrap_or_default()
}

/// The process ancestor chain of `pid` (inclusive), oldest last.
pub fn ancestors(mut pid: u32) -> Vec<u32> {
    let mut chain = vec![pid];
    for _ in 0..32 {
        let Some(ppid) = parent_of(pid) else { break };
        if ppid <= 1 {
            break;
        }
        chain.push(ppid);
        pid = ppid;
    }
    chain
}

fn parent_of(pid: u32) -> Option<u32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // Format: `pid (comm) state ppid …`; comm may contain anything, so
    // parse from the last ')'.
    let rest = &stat[stat.rfind(')')? + 1..];
    rest.split_whitespace().nth(1)?.parse().ok()
}

/// First-found executable on PATH (or an existing explicit path).
pub fn binary_exists(name: &str) -> bool {
    if name.contains('/') {
        return Path::new(name).exists();
    }
    std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).any(|dir| dir.join(name).is_file()))
        .unwrap_or(false)
}

/// pid → most urgent agent status, for every ancestor of every agent, so
/// a pane's shell pid resolves its hosted agent in O(1).
type AncestorStatuses = HashMap<u32, AgentStatus>;

static PANE_AGENTS: OnceLock<RwLock<AncestorStatuses>> = OnceLock::new();

fn cache() -> &'static RwLock<AncestorStatuses> {
    PANE_AGENTS.get_or_init(|| RwLock::new(HashMap::new()))
}

/// The status of the agent hosted under this pane's shell, if any.
/// Backed by the watcher's cache; `None` until [`spawn_watcher`] runs.
pub fn pane_agent_status(pane_pid: u32) -> Option<AgentStatus> {
    cache().read().ok()?.get(&pane_pid).copied()
}

/// Starts the background refresher used by the status line. A no-op when
/// the AI CLI is not installed.
pub fn spawn_watcher(ai_command: &str) {
    let binary = ai_command
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_string();
    if binary.is_empty() || !binary_exists(&binary) {
        return;
    }
    std::thread::spawn(move || loop {
        let mut map = HashMap::new();
        for agent in discover(&binary) {
            let status = agent.status();
            for ancestor in ancestors(agent.pid) {
                let entry = map.entry(ancestor).or_insert(status);
                *entry = (*entry).max(status);
            }
        }
        if let Ok(mut cache) = cache().write() {
            *cache = map;
        }
        std::thread::sleep(std::time::Duration::from_secs(5));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_status_variants() {
        assert_eq!(AgentStatus::parse("busy"), AgentStatus::Busy);
        assert_eq!(AgentStatus::parse("working"), AgentStatus::Busy);
        assert_eq!(
            AgentStatus::parse("waiting_for_input"),
            AgentStatus::Waiting
        );
        assert_eq!(AgentStatus::parse("idle"), AgentStatus::Idle);
        assert_eq!(AgentStatus::parse("anything-else"), AgentStatus::Idle);
    }

    #[test]
    fn waiting_outranks_busy_outranks_idle() {
        assert!(AgentStatus::Waiting > AgentStatus::Busy);
        assert!(AgentStatus::Busy > AgentStatus::Idle);
    }

    #[test]
    fn parses_real_agents_json() {
        let json = r#"[{
            "pid": 560095,
            "cwd": "/home/user/katu",
            "kind": "interactive",
            "startedAt": 1783721627007,
            "sessionId": "f57ab1d4",
            "name": "katu-e2",
            "status": "busy"
        }]"#;
        let agents: Vec<Agent> = serde_json::from_str(json).unwrap();
        assert_eq!(agents.len(), 1);
        assert_eq!(agents[0].pid, 560095);
        assert_eq!(agents[0].name, "katu-e2");
        assert_eq!(agents[0].status(), AgentStatus::Busy);
        assert_eq!(agents[0].started_at_ms, 1783721627007);
    }

    #[test]
    fn own_ancestry_includes_self_and_a_parent() {
        let chain = ancestors(std::process::id());
        assert_eq!(chain[0], std::process::id());
        assert!(chain.len() >= 2, "expected a parent process: {chain:?}");
    }
}
