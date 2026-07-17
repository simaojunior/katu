//! Disk layer: request history, saved collections, environments, and
//! the remembered active environment. Everything lives under
//! `~/.katu/http/` with owner-only permissions (PRD §5.3 — headers and
//! bodies carry secrets), except the optional per-project
//! `.katu/http.toml`, which is the user's to commit.
//!
//! `history.jsonl` is rewritten on every append (rotation and append
//! share one temp-file-and-rename path). Two instances writing at once
//! (two popups, a standalone run) means last-writer-wins and can drop
//! one entry — accepted for v1.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use katu_core::paths;

use super::model::{HistoryEntry, RequestSpec};
use super::vars::Environment;

/// Name of the per-project file, discovered from the cwd upward.
const PROJECT_FILE: &str = ".katu/http.toml";
/// The default collection `S` saves into.
const SAVED_COLLECTION: &str = "saved.toml";

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("failed to read {path}: {source}")]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("failed to parse {path}: {source}")]
    Parse {
        path: PathBuf,
        source: Box<toml::de::Error>,
    },
    #[error("failed to write {path}: {source}")]
    Write {
        path: PathBuf,
        source: std::io::Error,
    },
}

/// `[env.<name>]` tables, shared by the global and project files.
#[derive(Debug, Default, Deserialize)]
struct EnvTables {
    #[serde(default)]
    env: BTreeMap<String, Environment>,
}

/// The project file: environments plus `[[request]]` entries.
#[derive(Debug, Default, Deserialize)]
struct ProjectFile {
    #[serde(default)]
    env: BTreeMap<String, Environment>,
    #[serde(default)]
    request: Vec<RequestSpec>,
}

/// A collection file under `~/.katu/http/collections/`.
#[derive(Debug, Default, Serialize, Deserialize)]
struct CollectionFile {
    #[serde(default)]
    request: Vec<RequestSpec>,
}

/// Remembered UI state (`state.toml`), separate from configuration.
#[derive(Debug, Default, Serialize, Deserialize)]
struct StateFile {
    #[serde(default)]
    active_env: String,
}

pub struct Store {
    root: PathBuf,
    project_file: Option<PathBuf>,
}

impl Store {
    /// Opens the store, walking from `cwd` toward `/` for the nearest
    /// project file. Never fails: the directories appear on first write.
    pub fn open(cwd: &Path) -> Self {
        let project_file = cwd
            .ancestors()
            .map(|dir| dir.join(PROJECT_FILE))
            .find(|candidate| candidate.is_file());
        Self {
            root: paths::data_dir().join("http"),
            project_file,
        }
    }

    #[cfg(test)]
    fn at(root: PathBuf, project_file: Option<PathBuf>) -> Self {
        Self { root, project_file }
    }

    // ---- history ----------------------------------------------------

    /// Appends one entry and keeps at most `limit` (0 disables history).
    pub fn append_history(&self, entry: &HistoryEntry, limit: usize) -> Result<(), StoreError> {
        if limit == 0 {
            return Ok(());
        }
        let path = self.history_path();
        let line = serde_json::to_string(entry).expect("HistoryEntry always serializes");
        let mut entries = self.load_history(usize::MAX)?;
        entries.reverse(); // back to oldest-first for rewriting
        entries.push(serde_json::from_str(&line).expect("just serialized"));
        if entries.len() > limit {
            let excess = entries.len() - limit;
            entries.drain(..excess);
        }
        let mut body = String::new();
        for entry in &entries {
            body.push_str(&serde_json::to_string(entry).expect("HistoryEntry always serializes"));
            body.push('\n');
        }
        self.write_private(&path, body.as_bytes())
    }

    /// Newest first, at most `limit` entries. Unparseable lines are
    /// skipped: a corrupt line must not take the whole history hostage.
    pub fn load_history(&self, limit: usize) -> Result<Vec<HistoryEntry>, StoreError> {
        let path = self.history_path();
        if !path.is_file() {
            return Ok(Vec::new());
        }
        let raw = std::fs::read_to_string(&path).map_err(|source| StoreError::Read {
            path: path.clone(),
            source,
        })?;
        let mut entries: Vec<HistoryEntry> = raw
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect();
        entries.reverse();
        entries.truncate(limit);
        Ok(entries)
    }

    fn history_path(&self) -> PathBuf {
        self.root.join("history.jsonl")
    }

    // ---- environments -----------------------------------------------

    /// Global `[env.*]` tables merged with the project file's; for an
    /// environment defined in both, project keys win.
    pub fn environments(&self) -> Result<BTreeMap<String, Environment>, StoreError> {
        let mut merged: BTreeMap<String, Environment> = self
            .read_toml::<EnvTables>(&self.root.join("environments.toml"))?
            .unwrap_or_default()
            .env;
        if let Some(path) = &self.project_file {
            let project = self.read_toml::<ProjectFile>(path)?.unwrap_or_default();
            for (name, vars) in project.env {
                merged.entry(name).or_default().extend(vars);
            }
        }
        Ok(merged)
    }

    // ---- collections ------------------------------------------------

    /// Project `[[request]]` entries first, then every global
    /// collection file in name order.
    pub fn requests(&self) -> Result<Vec<RequestSpec>, StoreError> {
        let mut requests = Vec::new();
        if let Some(path) = &self.project_file {
            requests.extend(
                self.read_toml::<ProjectFile>(path)?
                    .unwrap_or_default()
                    .request,
            );
        }
        let dir = self.root.join("collections");
        let mut files: Vec<PathBuf> = match std::fs::read_dir(&dir) {
            Ok(listing) => listing
                .filter_map(|entry| entry.ok().map(|entry| entry.path()))
                .filter(|path| path.extension().is_some_and(|ext| ext == "toml"))
                .collect(),
            Err(_) => Vec::new(), // no collections yet
        };
        files.sort();
        for path in files {
            requests.extend(
                self.read_toml::<CollectionFile>(&path)?
                    .unwrap_or_default()
                    .request,
            );
        }
        Ok(requests)
    }

    /// Appends the request to the default `saved.toml` collection.
    pub fn save_request(&self, spec: &RequestSpec) -> Result<PathBuf, StoreError> {
        let path = self.root.join("collections").join(SAVED_COLLECTION);
        let mut collection = self.read_toml::<CollectionFile>(&path)?.unwrap_or_default();
        collection.request.push(spec.clone());
        let body =
            toml::to_string_pretty(&collection).expect("RequestSpec always serializes to TOML");
        self.write_private(&path, body.as_bytes())?;
        Ok(path)
    }

    // ---- remembered state -------------------------------------------

    /// The environment remembered from the last run, if any.
    pub fn active_env(&self) -> Option<String> {
        let state = self
            .read_toml::<StateFile>(&self.root.join("state.toml"))
            .ok()
            .flatten()?;
        if state.active_env.is_empty() {
            None
        } else {
            Some(state.active_env)
        }
    }

    pub fn set_active_env(&self, name: &str) -> Result<(), StoreError> {
        let body = toml::to_string_pretty(&StateFile {
            active_env: name.to_owned(),
        })
        .expect("StateFile always serializes");
        self.write_private(&self.root.join("state.toml"), body.as_bytes())
    }

    // ---- plumbing ----------------------------------------------------

    /// `Ok(None)` when the file doesn't exist — absence is normal here.
    fn read_toml<T: serde::de::DeserializeOwned>(
        &self,
        path: &Path,
    ) -> Result<Option<T>, StoreError> {
        if !path.is_file() {
            return Ok(None);
        }
        let raw = std::fs::read_to_string(path).map_err(|source| StoreError::Read {
            path: path.to_owned(),
            source,
        })?;
        toml::from_str(&raw)
            .map(Some)
            .map_err(|source| StoreError::Parse {
                path: path.to_owned(),
                source: Box::new(source),
            })
    }

    /// Atomic-ish owner-only write: 0700 dirs, temp file + rename, 0600.
    fn write_private(&self, path: &Path, body: &[u8]) -> Result<(), StoreError> {
        let write_error = |source| StoreError::Write {
            path: path.to_owned(),
            source,
        };
        let parent = path.parent().unwrap_or(&self.root);
        paths::create_private_dir(parent).map_err(write_error)?;
        let temp = parent.join(format!(
            ".{}.tmp-{}",
            path.file_name().unwrap_or_default().to_string_lossy(),
            std::process::id(),
        ));
        {
            let mut file = std::fs::File::create(&temp).map_err(write_error)?;
            file.write_all(body).map_err(write_error)?;
        }
        paths::restrict_to_owner(&temp).map_err(write_error)?;
        std::fs::rename(&temp, path).map_err(write_error)
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::super::model::Method;
    use super::*;

    fn scratch_store(tag: &str) -> (Store, PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("katu-http-store-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Store::at(dir.join("http"), None);
        (store, dir)
    }

    fn entry(url: &str, status: u16) -> HistoryEntry {
        HistoryEntry {
            ts_unix: 1,
            request: RequestSpec {
                url: url.into(),
                ..RequestSpec::default()
            },
            status: Some(status),
            duration_ms: Some(3),
            error: None,
        }
    }

    #[test]
    fn history_appends_newest_first_and_rotates_at_the_limit() -> Result<(), StoreError> {
        let (store, dir) = scratch_store("rotate");
        for index in 0..5 {
            store.append_history(&entry(&format!("http://x/{index}"), 200), 3)?;
        }
        let loaded = store.load_history(usize::MAX)?;
        let urls: Vec<&str> = loaded.iter().map(|e| e.request.url.as_str()).collect();
        assert_eq!(urls, vec!["http://x/4", "http://x/3", "http://x/2"]);
        std::fs::remove_dir_all(&dir).ok();
        Ok(())
    }

    #[test]
    fn a_zero_limit_disables_history() -> Result<(), StoreError> {
        let (store, dir) = scratch_store("disabled");
        store.append_history(&entry("http://x", 200), 0)?;
        assert_eq!(store.load_history(usize::MAX)?, Vec::new());
        std::fs::remove_dir_all(&dir).ok();
        Ok(())
    }

    #[test]
    fn corrupt_history_lines_are_skipped_not_fatal() -> Result<(), StoreError> {
        let (store, dir) = scratch_store("corrupt");
        store.append_history(&entry("http://x", 200), 10)?;
        let path = store.history_path();
        let mut raw = std::fs::read_to_string(&path).map_err(|source| StoreError::Read {
            path: path.clone(),
            source,
        })?;
        raw.insert_str(0, "not json at all\n");
        std::fs::write(&path, raw).ok();
        assert_eq!(store.load_history(usize::MAX)?.len(), 1);
        std::fs::remove_dir_all(&dir).ok();
        Ok(())
    }

    #[test]
    fn history_files_are_owner_only() -> Result<(), StoreError> {
        let (store, dir) = scratch_store("perms");
        store.append_history(&entry("http://x", 200), 10)?;
        let file_mode = std::fs::metadata(store.history_path())
            .expect("history exists")
            .permissions()
            .mode();
        assert_eq!(file_mode & 0o777, 0o600);
        let dir_mode = std::fs::metadata(&store.root)
            .expect("root exists")
            .permissions()
            .mode();
        assert_eq!(dir_mode & 0o777, 0o700);
        std::fs::remove_dir_all(&dir).ok();
        Ok(())
    }

    #[test]
    fn project_env_wins_per_key_but_globals_remain() -> Result<(), StoreError> {
        let (store, dir) = scratch_store("envs");
        std::fs::create_dir_all(&store.root).ok();
        std::fs::write(
            store.root.join("environments.toml"),
            "[env.local]\nbase_url = \"http://global\"\ntoken = \"g1\"\n[env.prod]\nbase_url = \"http://prod\"\n",
        )
        .ok();
        let project_path = dir.join("repo/.katu/http.toml");
        std::fs::create_dir_all(project_path.parent().expect("parent")).ok();
        std::fs::write(
            &project_path,
            "[env.local]\nbase_url = \"http://project\"\n",
        )
        .ok();
        let store = Store::at(store.root.clone(), Some(project_path));
        let envs = store.environments()?;
        let local = &envs["local"];
        assert_eq!(local["base_url"], "http://project", "project wins");
        assert_eq!(local["token"], "g1", "global keys survive");
        assert!(envs.contains_key("prod"));
        std::fs::remove_dir_all(&dir).ok();
        Ok(())
    }

    #[test]
    fn saved_requests_round_trip_through_the_collection() -> Result<(), StoreError> {
        let (store, dir) = scratch_store("save");
        let spec = RequestSpec {
            name: Some("create user".into()),
            method: Method::Post,
            url: "{{base_url}}/users".into(),
            headers: vec![("authorization".into(), "Bearer {{token}}".into())],
            body: Some("{\"name\": \"ana\"}".into()),
            ..RequestSpec::default()
        };
        store.save_request(&spec)?;
        assert_eq!(store.requests()?, vec![spec]);
        std::fs::remove_dir_all(&dir).ok();
        Ok(())
    }

    #[test]
    fn project_requests_come_before_global_collections() -> Result<(), StoreError> {
        let (store, dir) = scratch_store("order");
        store.save_request(&RequestSpec {
            name: Some("global".into()),
            ..RequestSpec::default()
        })?;
        let project_path = dir.join("repo/.katu/http.toml");
        std::fs::create_dir_all(project_path.parent().expect("parent")).ok();
        std::fs::write(
            &project_path,
            "[[request]]\nname = \"project\"\nmethod = \"GET\"\nurl = \"http://x\"\n",
        )
        .ok();
        let store = Store::at(store.root.clone(), Some(project_path));
        let names: Vec<Option<String>> = store
            .requests()?
            .into_iter()
            .map(|request| request.name)
            .collect();
        assert_eq!(names, vec![Some("project".into()), Some("global".into())]);
        std::fs::remove_dir_all(&dir).ok();
        Ok(())
    }

    #[test]
    fn active_env_round_trips_and_absence_is_none() -> Result<(), StoreError> {
        let (store, dir) = scratch_store("state");
        assert_eq!(store.active_env(), None);
        store.set_active_env("staging")?;
        assert_eq!(store.active_env(), Some("staging".into()));
        std::fs::remove_dir_all(&dir).ok();
        Ok(())
    }

    #[test]
    fn project_file_discovery_walks_upward() {
        let dir = std::env::temp_dir().join(format!("katu-http-walk-{}", std::process::id()));
        let nested = dir.join("repo/src/deep");
        std::fs::create_dir_all(&nested).ok();
        let project = dir.join("repo/.katu");
        std::fs::create_dir_all(&project).ok();
        std::fs::write(project.join("http.toml"), "").ok();
        let store = Store::open(&nested);
        assert_eq!(store.project_file, Some(dir.join("repo/.katu/http.toml")));
        std::fs::remove_dir_all(&dir).ok();
    }
}
