//! The files a comment or a message names, made into links that open them.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::LazyLock;

use markdown::mdast::Node;
use markdown::{ParseOptions, to_mdast};
use regex::Regex;
use skbd_worktrees::changes::Changed;

/// What the address of a link to a file starts with.
const SCHEME: &str = "skbd-file:";

/// A word that may be a path, and the line after it, as in `a.rs:3-7` or `a.rs#L3`.
static NAMED: LazyLock<Regex> = LazyLock::new(|| {
    let path = r#"[^\s`"'<>()\[\],;:|*\\!?#&=]+"#;
    Regex::new(&format!(r"({path})(?::(\d+)(?:[-:\u{{2013}}]\d+)*|#L(\d+)(?:-L?\d+)?)?")).expect("the pattern compiles")
});

/// The same, where it is all there is. A path in code may hold brackets, as a route does.
static ALONE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^([^\s:#<>\\&`]+)(?::(\d+)(?:[-:\u{2013}]\d+)*|#L(\d+)(?:-L?\d+)?)?$").expect("the pattern compiles")
});

/// The files of the version on screen, by the last part of their paths.
#[derive(Default)]
pub struct Names {
    /// Where the repository is on this machine, for a path written in full.
    roots: Vec<PathBuf>,
    by_name: HashMap<String, Vec<String>>,
    changed: HashSet<String>,
    /// The new path of each file that was renamed.
    renamed: HashMap<String, String>,
}

impl Names {
    pub fn new(roots: Vec<PathBuf>, paths: Vec<String>, files: &[Changed]) -> Self {
        let changed: HashSet<String> = files.iter().map(|file| file.path.clone()).collect();
        let renamed: HashMap<_, _> =
            files.iter().filter_map(|file| Some((file.old_path.clone()?, file.path.clone()))).collect();
        let mut by_name: HashMap<String, Vec<String>> = HashMap::new();
        let others = paths.into_iter().filter(|path| !changed.contains(path));
        for path in changed.iter().cloned().chain(others) {
            let name = path.rsplit('/').next().unwrap_or(&path).to_string();
            by_name.entry(name).or_default().push(path);
        }
        Self { roots, by_name, changed, renamed }
    }

    /// The file a word names. A word that fits several files names the one
    /// that was changed, and none when that does not settle it.
    fn find(&self, word: &str) -> Option<&str> {
        let own = self.roots.iter().find_map(|root| word.strip_prefix(root.to_str()?)?.strip_prefix('/'));
        let word = own.or_else(|| word.strip_prefix("./")).unwrap_or(word);
        if let Some(path) = self.renamed.get(word) {
            return Some(path);
        }
        let (folder, name) = word.rsplit_once('/').map_or((None, word), |(folder, name)| (Some(folder), name));
        // A bare word with no dot is a word, even where a file has that name.
        if folder.is_none() && !name.contains('.') {
            return None;
        }
        let named = self.by_name.get(name)?;
        if folder.is_some() || own.is_some() {
            if let Some(path) = named.iter().find(|path| *path == word) {
                return Some(path);
            }
        }
        let fits: Vec<&String> = named
            .iter()
            .filter(|path| path.strip_suffix(word).is_some_and(|rest| rest.is_empty() || rest.ends_with('/')))
            .collect();
        let changed: Vec<&String> = fits.iter().copied().filter(|path| self.changed.contains(*path)).collect();
        match (&fits[..], &changed[..]) {
            ([one], _) | (_, [one]) => Some(one),
            _ => None,
        }
    }

    /// The files that fit what is typed of a path, the likeliest first. After
    /// `./` or `../` it is looked for from the folder of the open file, and
    /// from the root of the repository otherwise.
    pub fn offer(&self, word: &str, open: Option<&str>, most: usize) -> Vec<String> {
        let Some((folder, rest)) = from_folder(word, open) else { return Vec::new() };
        let rest = rest.to_lowercase();
        let paths = self.by_name.values().flatten();
        let mut found: Vec<_> = paths
            .filter_map(|path| {
                let under = path.strip_prefix(folder.as_str())?.to_lowercase();
                let rank = (fit(&under, &rest)?, !self.changed.contains(path), under.matches('/').count(), path.len());
                Some((rank, path))
            })
            .collect();
        found.sort_unstable();
        found.into_iter().take(most).map(|(_, path)| path.clone()).collect()
    }

    /// A path as it is written in a comment: in code when it would not be a link as it is.
    pub fn written(&self, path: &str) -> String {
        let plain = self.link(path).is_some_and(|link| link == format!("[{path}](<{SCHEME}{path}>)"));
        if plain { path.to_string() } else { format!("`{path}`") }
    }

    /// The address of what a match names, and the part of the text it covers.
    fn address(&self, found: &regex::Captures) -> Option<(Range<usize>, String)> {
        let word = found.get(1)?;
        let line = found.get(2).or_else(|| found.get(3)).map(|line| line.as_str());
        // A sentence may end at the path.
        let trimmed = word.as_str().trim_end_matches('.');
        let path = self.find(trimmed).filter(|path| !path.contains(['<', '>', '\\', '&', '#', '\n']))?;
        let end = if line.is_some() { found.get(0)?.end() } else { word.start() + trimmed.len() };
        let line = line.map(|line| format!("#{line}")).unwrap_or_default();
        Some((word.start()..end, format!("{SCHEME}{path}{line}")))
    }

    /// Markdown with each file it names made into a link. `None` when it names none.
    pub fn link(&self, text: &str) -> Option<String> {
        let mentioned = |line: &str| {
            NAMED.captures_iter(line).any(|found| self.address(&found).is_some())
                || line.split('`').any(|part| ALONE.captures(part).is_some_and(|found| self.address(&found).is_some()))
        };
        if !text.lines().any(mentioned) {
            return None;
        }
        let root = to_mdast(text, &ParseOptions::gfm()).ok()?;
        let mut links = Vec::new();
        self.walk(&root, text, &mut links);
        let mut out = String::with_capacity(text.len() + links.len() * 64);
        let mut from = 0;
        for (at, address) in &links {
            out.push_str(&text[from..at.start]);
            out.push_str(&format!("[{}](<{address}>)", &text[at.clone()]));
            from = at.end;
        }
        out.push_str(&text[from..]);
        (!links.is_empty()).then_some(out)
    }

    fn walk(&self, node: &Node, text: &str, links: &mut Vec<(Range<usize>, String)>) {
        let at = node.position().map(|at| at.start.offset..at.end.offset);
        match (node, at) {
            (Node::Link(_) | Node::LinkReference(_), _) => {}
            (Node::Text(_), Some(at)) => {
                let Some(part) = text.get(at.clone()) else { return };
                links.extend(NAMED.captures_iter(part).filter_map(|found| {
                    let (range, address) = self.address(&found)?;
                    Some((at.start + range.start..at.start + range.end, address))
                }));
            }
            (Node::InlineCode(code), Some(at)) => {
                let address = ALONE.captures(code.value.trim()).and_then(|found| self.address(&found));
                links.extend(address.map(|(_, address)| (at, address)));
            }
            _ => node.children().into_iter().flatten().for_each(|child| self.walk(child, text, links)),
        }
    }
}

/// The folder a typed path starts from, as `a/b/`, and the rest of the path. `None` above the root.
fn from_folder<'a>(word: &'a str, open: Option<&str>) -> Option<(String, &'a str)> {
    let near = matches!(word, "." | "..") || word.starts_with("./") || word.starts_with("../");
    if !near {
        return Some((String::new(), word));
    }
    let mut folders: Vec<&str> = open.unwrap_or_default().split('/').collect();
    folders.pop();
    let mut rest = word;
    loop {
        let (step, after) = rest.split_once('/').unwrap_or((rest, ""));
        match step {
            "." => {}
            ".." => drop(folders.pop()?),
            _ => break,
        }
        rest = after;
    }
    Some((folders.iter().map(|folder| format!("{folder}/")).collect(), rest))
}

/// How well a path fits what is typed of it, the best being 0. Each part typed
/// is in a folder of its own, in order, and the last may be anywhere after them.
fn fit(path: &str, typed: &str) -> Option<usize> {
    let (folders, last) = typed.rsplit_once('/').unwrap_or(("", typed));
    let mut left = path;
    for folder in folders.split('/').filter(|folder| !folder.is_empty()) {
        let after = &left[left.find(folder)? + folder.len()..];
        left = after.split_once('/')?.1;
    }
    left.find(last)?;
    let name = path.rsplit('/').next().unwrap_or(path);
    Some(match name.find(last) {
        _ if path.starts_with(typed) => 0,
        Some(0) => 0,
        Some(_) => 1,
        None => 2,
    })
}

/// The file and the line that a link made here goes to.
pub fn target(address: &str) -> Option<(&str, Option<usize>)> {
    let place = address.strip_prefix(SCHEME)?;
    Some(match place.rsplit_once('#') {
        Some((path, line)) => (path, line.parse().ok()),
        None => (place, None),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names() -> Names {
        let paths =
            ["src/a.rs", "x/mod.rs", "y/mod.rs", "p/package.json", "package.json", "app/[id]/page.tsx", "Makefile"];
        let changed = |path: &str, old: Option<&str>| Changed {
            path: path.into(),
            old_path: old.map(String::from),
            kind: skbd_worktrees::changes::Kind::Modified,
            added: 0,
            removed: 0,
            binary: false,
            untracked: false,
            stamp: String::new(),
        };
        let files = [changed("y/mod.rs", None), changed("src/new.rs", Some("src/old.rs"))];
        Names::new(vec!["/home/me/repo".into()], paths.map(String::from).to_vec(), &files)
    }

    #[test]
    fn a_typed_path_is_looked_for_from_the_root_or_from_the_open_file() {
        let names = names();
        for (word, open, want) in [
            ("mod", None, &["y/mod.rs", "x/mod.rs"][..]),
            ("X/m", None, &["x/mod.rs"]),
            ("app/page", None, &["app/[id]/page.tsx"]),
            ("src/", None, &["src/new.rs", "src/a.rs"]),
            ("json", None, &["package.json", "p/package.json"]),
            ("./", Some("src/a.rs"), &["src/new.rs", "src/a.rs"]),
            (".", Some("p/b/c.rs"), &[]),
            ("..", Some("p/b/c.rs"), &["p/package.json"]),
            ("../x/m", Some("src/a.rs"), &["x/mod.rs"]),
            ("./Make", None, &["Makefile"]),
            ("../a", Some("Makefile"), &[]),
            ("jaysoo", None, &[]),
        ] {
            assert_eq!(names.offer(word, open, 10), want, "{word}");
        }
        assert_eq!(names.offer("", None, 2), ["y/mod.rs", "src/new.rs"], "what was changed comes first");
    }

    #[test]
    fn a_path_is_written_so_that_it_is_a_link() {
        let paths = ["src/a.rs", "src/__tests__/a.ts", "app/[id]/page.tsx"].map(String::from).to_vec();
        let names = Names::new(Vec::new(), paths, &[]);
        assert_eq!(names.written("src/a.rs"), "src/a.rs");
        for path in ["src/__tests__/a.ts", "app/[id]/page.tsx"] {
            let written = names.written(path);
            assert_eq!(written, format!("`{path}`"));
            assert!(names.link(&written).is_some_and(|link| link.contains(&format!("<{SCHEME}{path}>"))));
        }
    }

    #[test]
    fn a_word_names_a_file_only_when_one_file_fits() {
        let names = names();
        for (word, path) in [
            ("src/a.rs", Some("src/a.rs")),
            ("./src/a.rs", Some("src/a.rs")),
            ("a.rs", Some("src/a.rs")),
            ("/home/me/repo/src/a.rs", Some("src/a.rs")),
            ("/home/me/repo/package.json", Some("package.json")),
            ("/etc/src/a.rs", None),
            ("mod.rs", Some("y/mod.rs")),
            ("x/mod.rs", Some("x/mod.rs")),
            ("package.json", None),
            ("rc/a.rs", None),
            ("src/old.rs", Some("src/new.rs")),
            ("Makefile", None),
            ("Node.js", None),
            ("src/", None),
        ] {
            assert_eq!(names.find(word), path, "{word}");
        }
    }

    #[test]
    fn paths_become_links_and_the_rest_stays_as_written() {
        let names = names();
        let linked = |text: &str| names.link(text).unwrap_or_else(|| text.to_string());
        assert_eq!(linked("Moved to src/a.rs."), "Moved to [src/a.rs](<skbd-file:src/a.rs>).");
        assert_eq!(
            linked("é (a.rs:12-14), **a.rs#L3**"),
            "é ([a.rs:12-14](<skbd-file:src/a.rs#12>)), **[a.rs#L3](<skbd-file:src/a.rs#3>)**"
        );
        assert_eq!(linked("in `a.rs:7`"), "in [`a.rs:7`](<skbd-file:src/a.rs#7>)");
        assert_eq!(linked("`app/[id]/page.tsx`"), "[`app/[id]/page.tsx`](<skbd-file:app/[id]/page.tsx>)");
        for same in
            ["`cat src/a.rs`", "```\nsrc/a.rs\n```", "[src/a.rs](https://x.y)", "https://x.y/src/a.rs", "and/or"]
        {
            assert_eq!(linked(same), same);
        }
    }

    #[test]
    fn a_link_says_where_it_goes() {
        assert_eq!(target("skbd-file:src/a.rs#12"), Some(("src/a.rs", Some(12))));
        assert_eq!(target("skbd-file:a b.rs"), Some(("a b.rs", None)));
        assert_eq!(target("https://x.y"), None);
    }
}
