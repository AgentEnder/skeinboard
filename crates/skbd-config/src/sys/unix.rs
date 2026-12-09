//! Programs by their permission to run, and paths as the system resolves them.

use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// The file that asking for `file` runs, when there is one.
pub fn runnable(file: &Path) -> Option<PathBuf> {
    let runs = std::fs::metadata(file).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
    runs.then(|| file.to_path_buf())
}

/// A path with every link in it resolved.
pub fn canonical(path: &Path) -> io::Result<PathBuf> {
    std::fs::canonicalize(path)
}
