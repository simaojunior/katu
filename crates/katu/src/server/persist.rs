//! Session snapshot: what `katu resurrect` reads back after a clean
//! shutdown. Deliberately minimal (v1): just enough to recreate windows and
//! splits with each pane's working directory — no scrollback, popup state,
//! zoom, or active-pane position.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use katu_core::paths;
use serde::{Deserialize, Serialize};

use super::layout::{self, SplitDir};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Snapshot {
    pub sessions: Vec<SessionSnapshot>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionSnapshot {
    pub name: String,
    pub windows: Vec<WindowSnapshot>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WindowSnapshot {
    pub root: NodeSnapshot,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NodeSnapshot {
    Leaf {
        cwd: String,
        /// Whether this pane was running the AI command, so restore can
        /// bring it back as an agent pane rather than a plain shell.
        /// Defaults to `false` for snapshots saved before this existed.
        #[serde(default)]
        agent: bool,
    },
    Split {
        dir: SplitDir,
        ratio: u16,
        first: Box<NodeSnapshot>,
        second: Box<NodeSnapshot>,
    },
}

/// Where the snapshot lives: `~/.katu/sessions.json`, restricted to the
/// owner like every other file katu writes (PRD §5.3).
pub fn path() -> PathBuf {
    paths::data_dir().join("sessions.json")
}

/// Writes the snapshot, unless `sessions` is empty — an empty write would
/// otherwise silently erase a meaningful snapshot from a previous clean
/// shutdown (e.g. when the daemon exits because its last session simply
/// ended on its own, with nothing left to save).
pub fn save(path: &Path, sessions: Vec<SessionSnapshot>) -> Result<()> {
    if sessions.is_empty() {
        return Ok(());
    }
    let json = serde_json::to_vec_pretty(&Snapshot { sessions })
        .context("failed to encode session snapshot")?;
    std::fs::write(path, json)
        .with_context(|| format!("failed to write {}", path.display()))?;
    paths::restrict_to_owner(path)
        .with_context(|| format!("failed to restrict {}", path.display()))?;
    Ok(())
}

/// An empty snapshot on any read/parse failure — a missing file (nothing
/// saved yet) is the common case, not an error.
pub fn load(path: &Path) -> Snapshot {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// Pure conversion from a live layout tree to its persisted shape;
/// `leaf_info` resolves a pane id to its (working directory, was-an-agent)
/// state (typically `pane_cwd()`/`pane_is_agent()`).
pub fn from_layout_node(
    node: &layout::Node,
    leaf_info: &impl Fn(layout::PaneId) -> (String, bool),
) -> NodeSnapshot {
    match node {
        layout::Node::Leaf(id) => {
            let (cwd, agent) = leaf_info(*id);
            NodeSnapshot::Leaf { cwd, agent }
        }
        layout::Node::Split {
            dir,
            ratio,
            first,
            second,
        } => NodeSnapshot::Split {
            dir: *dir,
            ratio: *ratio,
            first: Box::new(from_layout_node(first, leaf_info)),
            second: Box::new(from_layout_node(second, leaf_info)),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("katu-persist-test-{}-{name}", std::process::id()))
    }

    #[test]
    fn save_and_load_roundtrip() {
        let path = temp_path("roundtrip");
        let sessions = vec![SessionSnapshot {
            name: "main".to_string(),
            windows: vec![WindowSnapshot {
                root: NodeSnapshot::Split {
                    dir: SplitDir::Vertical,
                    ratio: 50,
                    first: Box::new(NodeSnapshot::Leaf {
                        cwd: "/home/x".to_string(),
                        agent: false,
                    }),
                    second: Box::new(NodeSnapshot::Leaf {
                        cwd: "/tmp".to_string(),
                        agent: true,
                    }),
                },
            }],
        }];
        save(&path, sessions).unwrap();
        let loaded = load(&path);
        assert_eq!(loaded.sessions.len(), 1);
        assert_eq!(loaded.sessions[0].name, "main");
        let mode = std::fs::metadata(&path).unwrap().permissions();
        assert_eq!(
            std::os::unix::fs::PermissionsExt::mode(&mode) & 0o777,
            0o600
        );
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn save_ignores_empty_sessions() {
        let path = temp_path("empty");
        // A stale file must survive an empty save (nothing to persist).
        std::fs::write(&path, "stale").unwrap();
        save(&path, Vec::new()).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "stale");
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn load_missing_file_is_empty() {
        let path = temp_path("missing");
        let snapshot = load(&path);
        assert!(snapshot.sessions.is_empty());
    }

    #[test]
    fn from_layout_node_captures_cwd_and_agent_per_leaf() {
        let mut root = layout::Node::Leaf(1);
        layout::split_leaf(&mut root, 1, SplitDir::Horizontal, 2);
        let snapshot = from_layout_node(&root, &|id| (format!("/pane/{id}"), id == 2));
        let NodeSnapshot::Split {
            dir, first, second, ..
        } = snapshot
        else {
            panic!("expected split");
        };
        assert_eq!(dir, SplitDir::Horizontal);
        assert!(
            matches!(*first, NodeSnapshot::Leaf { ref cwd, agent } if cwd == "/pane/1" && !agent)
        );
        assert!(
            matches!(*second, NodeSnapshot::Leaf { ref cwd, agent } if cwd == "/pane/2" && agent)
        );
    }

    #[test]
    fn leaf_agent_field_defaults_to_false_for_old_snapshots() {
        // Snapshots saved before `agent` existed have no such key.
        let json = r#"{"kind":"leaf","cwd":"/tmp"}"#;
        let node: NodeSnapshot = serde_json::from_str(json).unwrap();
        assert!(matches!(node, NodeSnapshot::Leaf { agent, .. } if !agent));
    }
}
