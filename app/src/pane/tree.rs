//! The review pane's file tree: the changed files under their folders, with
//! what was said about each.

use std::collections::{BTreeMap, HashSet};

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
/// folder shares its line. `shut` names the folders that are collapsed.
pub fn rows(files: &[Changed], others: &[String], shut: &HashSet<String>) -> Vec<Row> {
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
    lay(&root, "", 0, shut, &mut out);
    out
}

fn lay(folder: &Folder, under: &str, depth: usize, shut: &HashSet<String>, out: &mut Vec<Row>) {
    let join = |name: &str| if under.is_empty() { name.to_string() } else { format!("{under}/{name}") };
    for (name, mut inner) in &folder.folders {
        let mut name = name.clone();
        while let (true, 1, Some((next, only))) =
            (inner.files.is_empty(), inner.folders.len(), inner.folders.iter().next())
        {
            name = format!("{name}/{next}");
            inner = only;
        }
        let path = join(&name);
        let open = !shut.contains(&path);
        out.push(Row { path: path.clone(), name, depth, what: What::Folder { open } });
        if open {
            lay(inner, &path, depth + 1, shut, out);
        }
    }
    for (name, kind) in &folder.files {
        out.push(Row { path: join(name), name: name.clone(), depth, what: What::File(*kind) });
    }
}

/// The files in the order the tree shows them with every folder open.
pub fn in_order(files: &[Changed]) -> Vec<String> {
    let rows = rows(files, &[], &HashSet::new());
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
            let shut = shut.iter().map(|path| path.to_string()).collect();
            let line = |row: Row| format!("{}{}", "  ".repeat(row.depth), row.name);
            rows(&files, &["docs/said.md".into(), "README.md".into()], &shut).into_iter().map(line).collect()
        };
        let whole = ["docs", "  said.md", "src", "  a/b", "    one.rs", "    two.rs", "  main.rs", "README.md"];
        assert_eq!(drawn(&[]), whole);
        assert_eq!(drawn(&["src/a/b", "docs"]), ["docs", "src", "  a/b", "  main.rs", "README.md"]);
        assert_eq!(in_order(&files), ["src/a/b/one.rs", "src/a/b/two.rs", "src/main.rs", "README.md"]);
    }
}
