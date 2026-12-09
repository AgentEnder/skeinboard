//! Programs by their extension, and paths without the verbatim prefix.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

/// The extensions that make a file a program, as `PATHEXT` lists them.
fn extensions() -> Vec<String> {
    let listed = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".to_string());
    listed.split(';').filter(|ext| !ext.is_empty()).map(str::to_lowercase).collect()
}

/// The file that asking for `file` runs, when there is one: `file` itself
/// when it is named in full, else the first `PATHEXT` extension that finds one.
pub fn runnable(file: &Path) -> Option<PathBuf> {
    let extensions = extensions();
    let named_in_full =
        file.extension().is_some_and(|ext| extensions.contains(&format!(".{}", ext.to_string_lossy().to_lowercase())));
    if named_in_full && file.is_file() {
        return Some(file.to_path_buf());
    }
    extensions.iter().find_map(|ext| {
        let mut with = OsString::from(file);
        with.push(ext);
        Some(PathBuf::from(with)).filter(|file| file.is_file())
    })
}

/// A path with every link in it resolved, written the way a person and git
/// write it where that names the same file.
pub fn canonical(path: &Path) -> io::Result<PathBuf> {
    dunce::canonicalize(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_is_found_by_the_extensions_that_run() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        assert_eq!(runnable(&at("claude")), None);
        std::fs::write(at("claude"), "").unwrap();
        std::fs::write(at("notes.txt"), "").unwrap();
        assert_eq!(runnable(&at("claude")), None, "a file with no extension is not a program");
        assert_eq!(runnable(&at("notes.txt")), None);

        std::fs::write(at("claude.cmd"), "").unwrap();
        assert_eq!(runnable(&at("claude")), Some(at("claude.cmd")));
        assert_eq!(runnable(&at("claude.cmd")), Some(at("claude.cmd")));
        // The first extension listed wins, as it does for a shell.
        std::fs::write(at("claude.exe"), "").unwrap();
        assert_eq!(runnable(&at("claude")), Some(at("claude.exe")));
        // A name with a dot of its own still takes an extension.
        std::fs::write(at("tool.v2.bat"), "").unwrap();
        assert_eq!(runnable(&at("tool.v2")), Some(at("tool.v2.bat")));
        std::fs::create_dir(at("dir.exe")).unwrap();
        assert_eq!(runnable(&at("dir")), None);

        // A bare name is found the same way in each directory of a PATH.
        let path = std::env::join_paths([at("nowhere"), dir.path().to_path_buf()]).unwrap();
        assert_eq!(crate::paths::which_in("claude", &path), Some(at("claude.exe")));
        assert_eq!(crate::paths::which_in("tool.v2", &path), Some(at("tool.v2.bat")));
        assert_eq!(crate::paths::which_in("notes", &path), None);
    }

    #[test]
    fn a_resolved_path_reads_as_a_person_writes_it() {
        let dir = tempfile::tempdir().unwrap();
        let real = canonical(dir.path()).unwrap();
        assert!(!real.to_string_lossy().starts_with(r"\\?\"), "{}", real.display());
        assert_eq!(std::fs::canonicalize(&real).unwrap(), std::fs::canonicalize(dir.path()).unwrap());
    }
}
