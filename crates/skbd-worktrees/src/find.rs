//! Finding a repo's checkout on disk, for whoever is asked to name one.
//!
//! Nothing here runs git. A checkout is known by its `.git`, and its remotes
//! are read from its config file, so a directory of many repos lists at once.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use skbd_config::paths;

/// How many entries of one directory are offered.
const MOST: usize = 200;

/// What a directory is, best first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// A checkout with a remote that is the repo asked for.
    Match,
    /// A checkout named as the repo is, whose remotes are another repo's or nobody's.
    Namesake,
    /// A checkout of something else.
    Checkout,
    /// A directory that may hold checkouts.
    Dir,
}

/// One directory on offer.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Candidate {
    pub path: PathBuf,
    pub name: String,
    pub kind: Kind,
    /// The `owner/repo` of its first remote, when it is a checkout with one.
    pub remote: Option<String>,
}

impl Candidate {
    /// Whether choosing it names a checkout, as opposed to stepping into it.
    pub fn is_checkout(&self) -> bool {
        self.kind != Kind::Dir
    }
}

/// What to offer for what has been typed so far.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct Completion {
    /// The directory whose children are listed.
    pub dir: PathBuf,
    /// What the listed names were narrowed by.
    pub narrowed_by: String,
    /// What was typed, when it is itself a checkout.
    pub here: Option<Candidate>,
    pub candidates: Vec<Candidate>,
}

/// `owner/repo`, lowercased, from a remote's URL in any of the forms git takes.
pub fn slug_of(url: &str) -> Option<String> {
    let url = url.trim().trim_end_matches('/');
    let url = url.strip_suffix(".git").unwrap_or(url);
    // `git@host:owner/repo` has no scheme, and its path starts at the colon.
    let path = match url.split_once("://") {
        Some((_, rest)) => rest.split_once('/')?.1,
        None => url.split_once(':')?.1,
    };
    let mut parts = path.rsplit('/');
    let (repo, owner) = (parts.next()?, parts.next()?);
    (!repo.is_empty() && !owner.is_empty()).then(|| format!("{owner}/{repo}").to_lowercase())
}

/// The config file of the repo a directory is a checkout of. A linked
/// worktree's `.git` is a file that points into the main checkout's.
fn config_of(dir: &Path) -> Option<PathBuf> {
    let dot_git = dir.join(".git");
    if dot_git.is_dir() {
        return Some(dot_git.join("config"));
    }
    let text = std::fs::read_to_string(&dot_git).ok()?;
    let git_dir = dir.join(text.strip_prefix("gitdir:")?.trim());
    // `<main>/.git/worktrees/<name>` keeps its config two levels up.
    let common = git_dir.parent().filter(|p| p.file_name().is_some_and(|n| n == "worktrees"))?.parent()?;
    Some(common.join("config"))
}

/// Every remote's `owner/repo` in a git config, in the order written.
fn remotes_in(config: &str) -> Vec<String> {
    let mut in_remote = false;
    let mut found = Vec::new();
    for line in config.lines().map(str::trim) {
        if line.starts_with('[') {
            in_remote = line.starts_with("[remote ");
        } else if in_remote
            && let Some((key, value)) = line.split_once('=')
            && key.trim() == "url"
        {
            found.extend(slug_of(value));
        }
    }
    found
}

/// What a directory is to someone looking for `slug`.
fn judge(path: &Path, slug: &str) -> Candidate {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let (kind, remote) = match config_of(path) {
        None => (Kind::Dir, None),
        Some(config) => {
            let remotes = remotes_in(&std::fs::read_to_string(config).unwrap_or_default());
            let wanted = slug.to_lowercase();
            let repo = wanted.rsplit('/').next().unwrap_or_default();
            let kind = if remotes.contains(&wanted) {
                Kind::Match
            } else if name.eq_ignore_ascii_case(repo) {
                Kind::Namesake
            } else {
                Kind::Checkout
            };
            let shown = remotes.iter().find(|r| **r == wanted).or(remotes.first()).cloned();
            (kind, shown)
        }
    };
    Candidate { path: path.to_path_buf(), name, kind, remote }
}

/// The directories inside `dir`, judged and best first. Hidden ones are left
/// out unless `hidden` asks for them.
fn children(dir: &Path, slug: &str, hidden: bool) -> Vec<Candidate> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut found: Vec<Candidate> = entries
        .flatten()
        .filter(|entry| hidden || !entry.file_name().to_string_lossy().starts_with('.'))
        // A symlink to a directory counts, so the path is asked and not the entry.
        .filter(|entry| entry.path().is_dir())
        .map(|entry| judge(&entry.path(), slug))
        .collect();
    found.sort_by_key(|a| (a.kind, a.name.to_lowercase()));
    found
}

/// A typed path with `~` opened out. Anything not rooted is taken from `home`.
pub fn expand(typed: &str, home: &Path) -> PathBuf {
    let rest = typed.strip_prefix('~').map(|rest| rest.trim_start_matches(std::path::is_separator));
    // Collected from its parts, so a path typed with `/` on Windows comes back as Windows writes it.
    home.join(rest.unwrap_or(typed)).components().collect()
}

/// What to offer for `typed`. A path that ends in `/` lists that directory.
/// Anything after the last `/` narrows its parent's listing: names that start
/// with it come first, then names that contain it.
pub fn complete(typed: &str, slug: &str, home: &Path) -> Completion {
    let full = expand(typed, home);
    // Split the text and not the path, which would read a lone `.` as nothing typed.
    let (dir, narrowed_by) = match typed.rsplit_once(std::path::is_separator) {
        _ if typed.is_empty() || typed == "~" => (full.clone(), String::new()),
        Some((before, last)) => (expand(&format!("{before}/"), home), last.to_string()),
        None => (home.to_path_buf(), typed.to_string()),
    };
    let here = Some(judge(&full, slug)).filter(|c| c.is_checkout() && full.is_dir());
    let needle = narrowed_by.to_lowercase();
    let mut candidates = children(&dir, slug, needle.starts_with('.'));
    candidates.retain(|c| c.name.to_lowercase().contains(&needle));
    // The sort is stable, so each group keeps the best-first order it came in.
    candidates.sort_by_key(|c| !c.name.to_lowercase().starts_with(&needle));
    candidates.truncate(MOST);
    Completion { dir, narrowed_by, here, candidates }
}

/// Checkouts of `slug` found without anything typed: the children of each
/// root, and their children, so `<root>/<repo>` and `<root>/<owner>/<repo>`
/// are both seen. A match by remote comes before one by name alone.
pub fn suggest(slug: &str, roots: &[PathBuf]) -> Vec<Candidate> {
    let mut found: Vec<Candidate> = Vec::new();
    for root in roots {
        for child in children(root, slug, false) {
            let deeper = if child.is_checkout() { Vec::new() } else { children(&child.path, slug, false) };
            found.extend(
                std::iter::once(child).chain(deeper).filter(|c| matches!(c.kind, Kind::Match | Kind::Namesake)),
            );
        }
    }
    found.sort_by(|a, b| (a.kind, &a.path).cmp(&(b.kind, &b.path)));
    found.dedup_by(|a, b| a.path == b.path);
    found
}

/// A checkout found for a repo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub path: PathBuf,
    /// Whether the repo is its first remote, which is where it was cloned
    /// from. A checkout can have a remote for every fork it ever fetched.
    pub cloned_from: bool,
}

/// Every main checkout one and two levels under `roots`, under each repo one
/// of its remotes names. A fork is listed under its own repo and the one it
/// tracks. A repo's checkouts come with the ones cloned from it ahead of the
/// rest. A linked worktree is no main checkout and is left out.
pub fn detect(roots: &[PathBuf]) -> BTreeMap<String, Vec<Found>> {
    let dirs_in = |dir: &Path| -> Vec<PathBuf> {
        let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
        let shown = entries.flatten().filter(|entry| !entry.file_name().to_string_lossy().starts_with('.'));
        shown.map(|entry| entry.path()).filter(|path| path.is_dir()).collect()
    };
    let is_main = |dir: &Path| dir.join(".git").is_dir();
    let mut ranked: BTreeMap<String, Vec<(usize, PathBuf)>> = BTreeMap::new();
    // Two roots can be one directory spelt two ways, as `/tmp` and `/private/tmp` are.
    let mut seen = HashSet::new();
    for child in roots.iter().flat_map(|root| dirs_in(root)) {
        let checkouts =
            if is_main(&child) { vec![child] } else { dirs_in(&child).into_iter().filter(|d| is_main(d)).collect() };
        for checkout in checkouts.into_iter().filter(|c| seen.insert(paths::real(c))) {
            let config = std::fs::read_to_string(checkout.join(".git/config")).unwrap_or_default();
            let mut listed = HashSet::new();
            for (at, slug) in
                remotes_in(&config).into_iter().enumerate().filter(|(_, slug)| listed.insert(slug.clone()))
            {
                ranked.entry(slug).or_default().push((at, checkout.clone()));
            }
        }
    }
    let ordered = |mut found: Vec<(usize, PathBuf)>| {
        found.sort();
        found.into_iter().map(|(at, path)| Found { path, cloned_from: at == 0 }).collect()
    };
    ranked.into_iter().map(|(slug, found)| (slug, ordered(found))).collect()
}

/// Where checkouts usually are: the configured directory, beside the
/// checkouts already named, and the common places under `home`.
pub fn roots(repos_dir: Option<&Path>, named: &[PathBuf], home: &Path) -> Vec<PathBuf> {
    let usual = ["repos", "code", "src", "dev", "Developer", "projects", "work", "git"].map(|name| home.join(name));
    let beside = named.iter().filter_map(|checkout| checkout.parent().map(Path::to_path_buf));
    let mut all: Vec<PathBuf> = repos_dir.map(Path::to_path_buf).into_iter().chain(beside).chain(usual).collect();
    all.retain(|dir| dir.is_dir());
    let mut seen = Vec::new();
    all.retain(|dir| {
        !seen.contains(dir) && {
            seen.push(dir.clone());
            true
        }
    });
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checkout(dir: &Path, remotes: &[(&str, &str)]) {
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        let config: String = remotes
            .iter()
            .map(|(name, url)| format!("[remote \"{name}\"]\n\turl = {url}\n\tfetch = +refs\n"))
            .collect();
        std::fs::write(dir.join(".git/config"), format!("[core]\n\tbare = false\n{config}[branch \"main\"]\n"))
            .unwrap();
    }

    /// `home/repos` with a match under another name, a namesake, a stranger, a plain directory and a hidden one.
    fn home() -> tempfile::TempDir {
        let home = tempfile::tempdir().unwrap();
        let repos = home.path().join("repos");
        checkout(
            &repos.join("plat"),
            &[("origin", "git@github.com:me/platform.git"), ("upstream", "https://github.com/Acme/Platform")],
        );
        checkout(&repos.join("platform"), &[("origin", "https://github.com/other/thing.git")]);
        checkout(&repos.join("nx"), &[("origin", "git@github.com:nrwl/nx.git")]);
        std::fs::create_dir_all(repos.join("plans")).unwrap();
        std::fs::create_dir_all(repos.join(".cache")).unwrap();
        std::fs::write(repos.join("notes.txt"), "").unwrap();
        home
    }

    fn names(found: &[Candidate]) -> Vec<(&str, Kind)> {
        found.iter().map(|c| (c.name.as_str(), c.kind)).collect()
    }

    #[test]
    fn a_remote_names_its_repo_in_every_form_git_takes() {
        for url in [
            "git@github.com:Acme/Platform.git",
            "https://github.com/acme/platform",
            "https://github.com/acme/platform.git/",
            "ssh://git@github.com/acme/platform.git",
            "https://token@ghe.example.com/acme/platform",
        ] {
            assert_eq!(slug_of(url).as_deref(), Some("acme/platform"), "{url}");
        }
        assert_eq!(slug_of("/local/path"), None);
        assert_eq!(slug_of("https://github.com/acme"), None);
    }

    #[test]
    fn a_trailing_slash_lists_a_directory_with_the_checkout_of_the_repo_first() {
        let home = home();
        let said = complete("~/repos/", "acme/platform", home.path());
        assert_eq!(said.dir, home.path().join("repos"));
        assert_eq!(
            names(&said.candidates),
            [("plat", Kind::Match), ("platform", Kind::Namesake), ("nx", Kind::Checkout), ("plans", Kind::Dir)],
            "matched by any remote, then by name, then other checkouts, then plain directories",
        );
        assert_eq!(
            said.candidates[0].remote.as_deref(),
            Some("acme/platform"),
            "the remote that matched is the one shown"
        );
        assert_eq!(said.candidates[1].remote.as_deref(), Some("other/thing"));
        assert_eq!(said.here, None);
    }

    #[test]
    fn what_follows_the_last_slash_narrows_the_listing() {
        let home = home();
        let said = complete("~/repos/pla", "nrwl/nx", home.path());
        assert_eq!((said.dir.clone(), said.narrowed_by.as_str()), (home.path().join("repos"), "pla"));
        assert_eq!(
            names(&said.candidates),
            [("plat", Kind::Checkout), ("platform", Kind::Checkout), ("plans", Kind::Dir)]
        );
        // A name that starts with what was typed comes before one that only contains it.
        let said = complete("~/repos/LA", "nrwl/nx", home.path());
        assert_eq!(names(&said.candidates).iter().map(|c| c.0).collect::<Vec<_>>(), ["plat", "platform", "plans"]);
        let said = complete("~/repos/n", "nrwl/nx", home.path());
        assert_eq!(names(&said.candidates)[0], ("nx", Kind::Match));
        // Hidden directories are offered only to someone who typed the dot.
        assert_eq!(names(&complete("~/repos/.", "nrwl/nx", home.path()).candidates), [(".cache", Kind::Dir)]);
        assert!(complete("~/nowhere/", "nrwl/nx", home.path()).candidates.is_empty());
    }

    #[test]
    fn a_typed_path_that_is_a_checkout_can_be_taken_as_it_is() {
        let home = home();
        let whole = home.path().join("repos/nx");
        let said = complete(whole.to_str().unwrap(), "nrwl/nx", home.path());
        assert_eq!(said.here.as_ref().map(|c| c.kind), Some(Kind::Match));
        assert_eq!(complete("~/repos/nx/", "nrwl/nx", home.path()).here.map(|c| c.path), Some(whole));
        assert_eq!(complete("~/repos/plans", "nrwl/nx", home.path()).here, None);
    }

    #[test]
    fn a_linked_worktree_is_known_by_the_repo_it_belongs_to() {
        let home = home();
        let linked = home.path().join("trees/fix");
        std::fs::create_dir_all(&linked).unwrap();
        let main = home.path().join("repos/nx/.git/worktrees/fix");
        std::fs::create_dir_all(&main).unwrap();
        std::fs::write(linked.join(".git"), format!("gitdir: {}\n", main.display())).unwrap();
        assert_eq!(names(&complete("~/trees/", "nrwl/nx", home.path()).candidates), [("fix", Kind::Match)]);
    }

    #[test]
    fn checkouts_are_detected_by_every_remote_they_have() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("repos");
        checkout(&root.join("nx"), &[("origin", "git@github.com:nrwl/nx.git")]);
        checkout(
            &root.join("fork"),
            &[("origin", "git@github.com:me/nx.git"), ("upstream", "https://github.com/nrwl/NX")],
        );
        checkout(&root.join("acme/platform"), &[("origin", "git@github.com:acme/platform.git")]);
        std::fs::create_dir_all(root.join("notes")).unwrap();
        // A linked worktree is found by its `.git` file and is nobody's main checkout.
        std::fs::create_dir_all(root.join("nx-wt")).unwrap();
        std::fs::write(root.join("nx-wt/.git"), "gitdir: ../nx/.git/worktrees/nx-wt\n").unwrap();

        let found = detect(&[root.clone(), root.clone()]);
        let at = |slug: &str| found[slug].iter().map(|f| (f.path.clone(), f.cloned_from)).collect::<Vec<_>>();
        assert_eq!(found.keys().collect::<Vec<_>>(), ["acme/platform", "me/nx", "nrwl/nx"]);
        assert_eq!(
            at("nrwl/nx"),
            [(root.join("nx"), true), (root.join("fork"), false)],
            "the one cloned from it is first"
        );
        assert_eq!(at("me/nx"), [(root.join("fork"), true)]);
        assert_eq!(at("acme/platform"), [(root.join("acme/platform"), true)]);
    }

    #[test]
    fn checkouts_of_the_repo_are_found_one_and_two_levels_under_the_usual_places() {
        let home = home();
        checkout(&home.path().join("code/acme/platform"), &[("origin", "git@github.com:acme/platform.git")]);
        let roots = roots(Some(&home.path().join("repos")), &[home.path().join("repos/nx")], home.path());
        assert_eq!(
            roots,
            [home.path().join("repos"), home.path().join("code")],
            "each place once, and only those that exist"
        );
        let found = suggest("acme/platform", &roots);
        let said: Vec<(PathBuf, Kind)> = found.iter().map(|c| (c.path.clone(), c.kind)).collect();
        assert_eq!(
            said,
            [
                (home.path().join("code/acme/platform"), Kind::Match),
                (home.path().join("repos/plat"), Kind::Match),
                (home.path().join("repos/platform"), Kind::Namesake),
            ]
        );
        assert!(suggest("nobody/nothing", &roots).is_empty());
    }
}
