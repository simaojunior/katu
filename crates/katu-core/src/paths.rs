//! Filesystem locations used by the client and the server.
//!
//! Everything katu writes may contain sensitive terminal output, so
//! directories are created with mode 700 and files with mode 600 (PRD §5.3).

use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// Directory holding the server socket, preferring `$XDG_RUNTIME_DIR`.
pub fn runtime_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") {
        return PathBuf::from(dir).join("katu");
    }
    data_dir().join("run")
}

/// Unix socket the server listens on.
pub fn socket_path() -> PathBuf {
    runtime_dir().join("katu.sock")
}

/// Persistent state directory (`~/.katu`).
pub fn data_dir() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".katu")
}

/// Server log file.
pub fn server_log_path() -> PathBuf {
    data_dir().join("server.log")
}

/// Creates `dir` (and parents) with permissions restricted to the owner.
pub fn create_private_dir(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
}

/// Restricts an existing file (or socket) to owner read/write.
pub fn restrict_to_owner(path: &Path) -> io::Result<()> {
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_dir_has_700_permissions() {
        let dir = std::env::temp_dir().join(format!("katu-test-{}", std::process::id()));
        create_private_dir(&dir).unwrap();
        let mode = fs::metadata(&dir).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
        fs::remove_dir_all(&dir).unwrap();
    }
}
