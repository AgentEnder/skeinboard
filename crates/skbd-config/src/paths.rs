//! Where a program is, and a path as it is kept and compared.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use crate::sys;
pub use crate::sys::{canonical, runnable};

/// The file a program's name runs. A name with a directory in it is looked
/// for there, and a bare one in each directory of `path`.
pub fn which_in(name: &str, path: &OsStr) -> Option<PathBuf> {
    if Path::new(name).components().count() > 1 {
        return sys::runnable(Path::new(name));
    }
    std::env::split_paths(path).find_map(|dir| sys::runnable(&dir.join(name)))
}

/// The file a program's name runs, by this process's PATH.
pub fn which(name: &str) -> Option<PathBuf> {
    which_in(name, &std::env::var_os("PATH").unwrap_or_default())
}

/// What to run for a program's name: the file `which` finds, or the name
/// as it is, so that running it says what is missing.
pub fn program(name: &str) -> PathBuf {
    which(name).unwrap_or_else(|| PathBuf::from(name))
}

/// A path resolved when it exists, and as it was given when it does not.
pub fn real(path: impl AsRef<Path>) -> PathBuf {
    canonical(path.as_ref()).unwrap_or_else(|_| path.as_ref().to_path_buf())
}
