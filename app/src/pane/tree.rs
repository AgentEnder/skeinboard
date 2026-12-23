//! The review pane's file tree: the changed files under their folders, with
//! what was said about each.

use std::collections::{BTreeMap, HashMap, HashSet};

use skbd_worktrees::changes::{Changed, Kind};

/// One line of the tree.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// The whole path. A folder's has no slash at its end.
    pub path: String,
    /// What the line shows, which for a folder can be several joined by slashes.
    pub name: String,
    pub depth: usize,
    pub what: What,
    /// The person has read it, or everything in it.
    pub read: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum What {
    Folder {
        open: bool,
    },
    /// A file, with how it changed. One nobody changed is here because something was said about it.
    File(Option<Kind>),
}

#[derive(Default)]
struct Folder {
    folders: BTreeMap<String, Folder>,
    files: BTreeMap<String, Option<Kind>>,
}

/// The tree's lines, folders before files. A folder that holds only another
/// folder shares its line. `folds` says which folders were opened or shut by
/// hand. The others are open while something in them is unread.
pub fn rows(files: &[Changed], others: &[String], folds: &HashMap<String, bool>, read: &HashSet<String>) -> Vec<Row> {
    let mut root = Folder::default();
    let changed = files.iter().map(|file| (file.path.as_str(), Some(file.kind)));
    let known: HashSet<&str> = files.iter().map(|file| file.path.as_str()).collect();
    let others = others.iter().map(String::as_str).filter(|path| !known.contains(path)).map(|path| (path, None));
    for (path, kind) in changed.chain(others) {
        let (dirs, name) = path.rsplit_once('/').map_or((None, path), |(dirs, name)| (Some(dirs), name));
        let folder = dirs
            .into_iter()
            .flat_map(|dirs| dirs.split('/'))
            .fold(&mut root, |folder, dir| folder.folders.entry(dir.to_string()).or_default());
        folder.files.insert(name.to_string(), kind);
    }
    let mut out = Vec::new();
    lay(&root, "", 0, folds, read, &mut out);
    out
}

fn join(under: &str, name: &str) -> String {
    if under.is_empty() { name.to_string() } else { format!("{under}/{name}") }
}

/// How many changed files a folder holds, and how many of them are read.
fn tally(folder: &Folder, under: &str, read: &HashSet<String>) -> (usize, usize) {
    let own = folder.files.iter().filter(|(_, kind)| kind.is_some());
    let own = own.map(|(name, _)| (1, usize::from(read.contains(&join(under, name)))));
    let inner = folder.folders.iter().map(|(name, inner)| tally(inner, &join(under, name), read));
    own.chain(inner).fold((0, 0), |sum, one| (sum.0 + one.0, sum.1 + one.1))
}

fn lay(
    folder: &Folder,
    under: &str,
    depth: usize,
    folds: &HashMap<String, bool>,
    read: &HashSet<String>,
    out: &mut Vec<Row>,
) {
    for (name, mut inner) in &folder.folders {
        let mut name = name.clone();
        while let (true, 1, Some((next, only))) =
            (inner.files.is_empty(), inner.folders.len(), inner.folders.iter().next())
        {
            name = format!("{name}/{next}");
            inner = only;
        }
        let path = join(under, &name);
        let (files, done) = tally(inner, &path, read);
        let done = files > 0 && files == done;
        let open = folds.get(&path).copied().unwrap_or(!done);
        out.push(Row { path: path.clone(), name, depth, what: What::Folder { open }, read: done });
        if open {
            lay(inner, &path, depth + 1, folds, read, out);
        }
    }
    for (name, kind) in &folder.files {
        let path = join(under, name);
        let read = kind.is_some() && read.contains(&path);
        out.push(Row { path, name: name.clone(), depth, what: What::File(*kind), read });
    }
}

/// The files in the order the tree shows them with every folder open.
pub fn in_order(files: &[Changed]) -> Vec<String> {
    let rows = rows(files, &[], &HashMap::new(), &HashSet::new());
    rows.into_iter().filter(|row| matches!(row.what, What::File(_))).map(|row| row.path).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn changed(path: &str) -> Changed {
        Changed {
            path: path.into(),
            old_path: None,
            kind: Kind::Modified,
            added: 1,
            removed: 0,
            binary: false,
            untracked: false,
            stamp: String::new(),
        }
    }

    #[test]
    fn folders_come_first_and_one_that_holds_only_a_folder_shares_its_line() {
        let files = ["README.md", "src/a/b/one.rs", "src/a/b/two.rs", "src/main.rs"].map(changed);
        let drawn = |shut: &[&str]| -> Vec<String> {
            let folds = shut.iter().map(|path| (path.to_string(), false)).collect();
            let line = |row: Row| format!("{}{}", "  ".repeat(row.depth), row.name);
            rows(&files, &["docs/said.md".into(), "README.md".into()], &folds, &HashSet::new())
                .into_iter()
                .map(line)
                .collect()
        };
        let whole = ["docs", "  said.md", "src", "  a/b", "    one.rs", "    two.rs", "  main.rs", "README.md"];
        assert_eq!(drawn(&[]), whole);
        assert_eq!(drawn(&["src/a/b", "docs"]), ["docs", "src", "  a/b", "  main.rs", "README.md"]);
        assert_eq!(in_order(&files), ["src/a/b/one.rs", "src/a/b/two.rs", "src/main.rs", "README.md"]);
    }

    #[test]
    fn a_folder_is_shut_once_all_its_changed_files_are_read() {
        let files = ["src/a/one.rs", "src/a/two.rs", "src/main.rs"].map(changed);
        let drawn = |read: &[&str], opened: &[&str]| -> Vec<String> {
            let folds = opened.iter().map(|path| (path.to_string(), true)).collect();
            let read = read.iter().map(|path| path.to_string()).collect();
            let line = |row: Row| format!("{}{}", if row.read { "x " } else { "" }, row.path);
            rows(&files, &["src/a/said.md".into()], &folds, &read).into_iter().map(line).collect()
        };
        let one = ["src", "src/a", "x src/a/one.rs", "src/a/said.md", "src/a/two.rs", "src/main.rs"];
        assert_eq!(drawn(&["src/a/one.rs"], &[]), one);
        assert_eq!(drawn(&["src/a/one.rs", "src/a/two.rs"], &[]), ["src", "x src/a", "src/main.rs"]);
        assert_eq!(drawn(&["src/a/one.rs", "src/a/two.rs"], &["src/a"]).len(), 6, "one opened by hand stays open");
        assert_eq!(drawn(&["src/a/one.rs", "src/a/two.rs", "src/main.rs"], &[]), ["x src"]);
    }
}
