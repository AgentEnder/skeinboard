//! What a task's branch changes, read with git.
//!
//! The pushed changes are read from fetched objects, so a pull request needs
//! no worktree. The local changes are read from the task's worktree, with
//! unpushed commits and uncommitted edits in them.

use std::collections::{HashMap, HashSet};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, LazyLock, Mutex};

use regex::{Regex, RegexBuilder};
use serde::Serialize;

/// What can go wrong reading or writing changes.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Git(String),
    #[error("{0} is not a branch name")]
    NotABranch(String),
    #[error("{0} leads out of the worktree")]
    Outside(String),
    #[error("the edit changes nothing")]
    NoChange,
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Which version of a task's changes is read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Version {
    /// What the pull request holds.
    Pushed,
    /// What the worktree holds.
    #[default]
    Local,
}

/// The pull request whose changes are read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pull {
    pub number: u64,
    /// The branch it merges into.
    pub base: String,
}

/// Where one task's changes are read from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Place {
    pub checkout: PathBuf,
    pub worktree: Option<PathBuf>,
    pub pull: Option<Pull>,
    /// The ref the work was cut from, which is compared with when there is no pull request.
    pub cut_from: String,
}

/// Where a file's text is read from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum At {
    Commit(String),
    Tree(PathBuf),
}

/// The two ends of a comparison.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    /// A directory git runs in.
    pub dir: PathBuf,
    /// The commit both versions grew from.
    pub base: String,
    pub head: At,
    /// The commit the head is, or is an uncommitted edit of.
    pub commit: String,
}

/// How a file changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Added,
    Modified,
    Deleted,
    Renamed,
}

/// One file of a comparison.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Changed {
    pub path: String,
    /// Its path at the base, when it was renamed.
    pub old_path: Option<String>,
    pub kind: Kind,
    pub added: usize,
    pub removed: usize,
    pub binary: bool,
    pub untracked: bool,
    /// Differs whenever the file's text may differ, so an unchanged file is not read again.
    pub stamp: String,
}

/// One run of changed lines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    /// Its first and last line on each side.
    pub old: Option<(usize, usize)>,
    pub new: Option<(usize, usize)>,
    /// Names what changed, wherever in the file it is. A file that changed in
    /// some other way than its lines has one change with no lines.
    pub mark: String,
}

/// One commit, shortened to what a list shows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Commit {
    pub sha: String,
    pub subject: String,
}

/// How a worktree stands against its pull request.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Standing {
    /// The commits here that are not pushed, newest first.
    pub unpushed: Vec<Commit>,
    /// How many commits of the pull request the worktree lacks.
    pub behind: usize,
    /// How many files hold uncommitted edits.
    pub dirty: usize,
}

impl Standing {
    pub fn ahead(&self) -> bool {
        !self.unpushed.is_empty() || self.dirty > 0
    }
}

/// One line that holds a searched name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Hit {
    pub path: String,
    pub line: usize,
    pub text: String,
    /// The line looks like the place the name is defined.
    pub defines: bool,
}

/// A patch over this many bytes is read again with less around each change.
const MOST_PATCH: usize = 4_000_000;
/// The lines around a change in a file too large to read whole.
const AROUND: usize = 25;
/// The most lines a search answers with.
pub const MOST_HITS: usize = 300;
/// The most of a line a hit shows, and how much of it comes before the text.
const MOST_LINE: usize = 200;
const LEAD: usize = 40;

fn command(dir: &Path) -> Command {
    let mut git = skbd_config::command("git");
    // Reading never takes the index lock, so an agent's own git commands are not refused.
    git.current_dir(dir).env("GIT_OPTIONAL_LOCKS", "0").env("GIT_TERMINAL_PROMPT", "0").stdin(Stdio::null());
    git
}

fn said(out: &std::process::Output) -> Error {
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).trim().to_string();
    let err = text(&out.stderr);
    Error::Git(if err.is_empty() { text(&out.stdout) } else { err })
}

/// Run git and return what it printed, byte for byte.
fn raw(dir: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let out = command(dir).args(args).output()?;
    if out.status.success() { Ok(out.stdout) } else { Err(said(&out)) }
}

fn git(dir: &Path, args: &[&str]) -> Result<String> {
    Ok(String::from_utf8_lossy(&raw(dir, args)?).trim().to_string())
}

fn is_branch(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && !name.contains("..")
        && name.chars().all(|c| c.is_ascii_alphanumeric() || "_./-+@#".contains(c))
}

fn commit_of(dir: &Path, named: &str) -> Result<String> {
    git(dir, &["rev-parse", "--verify", "--quiet", &format!("{named}^{{commit}}")])
        .map_err(|_| Error::Git(format!("git has no commit named {named} here")))
}

/// The local ref a pull request's head is kept at.
fn head_ref(number: u64) -> String {
    format!("refs/skbd/pull/{number}")
}

impl Place {
    /// The ref both versions are compared with.
    fn base(&self) -> String {
        match &self.pull {
            Some(pull) => format!("refs/remotes/origin/{}", pull.base),
            None => self.cut_from.clone(),
        }
    }

    fn dir(&self) -> &Path {
        self.worktree.as_deref().unwrap_or(&self.checkout)
    }

    /// Fetch the pull request's head and its base.
    pub fn fetch(&self) -> Result<()> {
        let Some(pull) = &self.pull else { return Ok(()) };
        if !is_branch(&pull.base) {
            return Err(Error::NotABranch(pull.base.clone()));
        }
        let head = format!("+refs/pull/{0}/head:{1}", pull.number, head_ref(pull.number));
        let base = format!("+refs/heads/{0}:refs/remotes/origin/{0}", pull.base);
        git(&self.checkout, &["fetch", "--no-tags", "--quiet", "origin", &head, &base]).map(drop)
    }

    /// The commit the pull request was at when it was last fetched.
    pub fn pushed(&self) -> Option<String> {
        commit_of(&self.checkout, &head_ref(self.pull.as_ref()?.number)).ok()
    }

    /// The two ends of a version's comparison.
    pub fn span(&self, version: Version) -> Result<Span> {
        let (dir, head, commit) = match (version, &self.worktree) {
            (Version::Local, Some(tree)) => (tree.clone(), At::Tree(tree.clone()), commit_of(tree, "HEAD")?),
            (Version::Local, None) => return Err(Error::Git("this task has no worktree".to_string())),
            (Version::Pushed, _) => {
                let Some(pull) = &self.pull else {
                    return Err(Error::Git("this task has no pull request".to_string()));
                };
                let sha = commit_of(&self.checkout, &head_ref(pull.number))?;
                (self.checkout.clone(), At::Commit(sha.clone()), sha)
            }
        };
        let base = git(&dir, &["merge-base", &self.base(), &commit])
            .map_err(|_| Error::Git(format!("git finds no commit shared with {}", self.base())))?;
        Ok(Span { dir, base, head, commit })
    }

    /// How the worktree stands against the pull request, or against the base when there is none.
    pub fn standing(&self) -> Result<Standing> {
        let Some(tree) = &self.worktree else { return Ok(Standing::default()) };
        let pushed = match &self.pull {
            Some(pull) => head_ref(pull.number),
            None => self.cut_from.clone(),
        };
        let log = git(tree, &["log", "-n", "200", "--format=%H%x09%s", &format!("{pushed}..HEAD")])?;
        let unpushed = log
            .lines()
            .filter_map(|line| line.split_once('\t'))
            .map(|(sha, subject)| Commit { sha: sha.to_string(), subject: subject.to_string() })
            .collect();
        let behind = match &self.pull {
            Some(_) => git(tree, &["rev-list", "--count", &format!("HEAD..{pushed}")])?.parse().unwrap_or(0),
            None => 0,
        };
        let status = raw(tree, &["status", "--porcelain", "-z", "--no-renames"])?;
        let dirty = pieces(&status).filter(|entry| !linked(entry.get(3..).unwrap_or_default())).count();
        Ok(Standing { unpushed, behind, dirty })
    }

    /// Send the worktree's commits to a branch of `remote`, which is a remote's name or its address.
    pub fn push(&self, remote: &str, branch: &str) -> Result<()> {
        let tree = self.dir();
        if !is_branch(branch) || remote.starts_with('-') {
            return Err(Error::NotABranch(branch.to_string()));
        }
        git(tree, &["push", remote, &format!("HEAD:refs/heads/{branch}")])?;
        if let Some(pull) = &self.pull {
            git(tree, &["update-ref", &head_ref(pull.number), "HEAD"])?;
        }
        Ok(())
    }

    /// The address of `slug` in the form the checkout's `origin` is written in.
    pub fn address_of(&self, slug: &str) -> Result<String> {
        let origin = git(&self.checkout, &["remote", "get-url", "origin"])?;
        let plain = origin.trim_end_matches('/').trim_end_matches(".git");
        let cut = plain.rmatch_indices(['/', ':']).nth(1).map(|(at, _)| at + 1);
        let Some(cut) = cut else { return Err(Error::Git(format!("cannot tell where {slug} is from {origin}"))) };
        Ok(format!("{}{slug}.git", &plain[..cut]))
    }
}

/// A path as a patch's header writes it, which quotes some characters.
fn unquoted(path: &str) -> String {
    let path = path.trim_end_matches('\t');
    let Some(inner) = path.strip_prefix('"').and_then(|path| path.strip_suffix('"')) else { return path.to_string() };
    let mut out = String::new();
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        out.push(match (c, if c == '\\' { chars.next() } else { None }) {
            (_, Some('t')) => '\t',
            (_, Some('n')) => '\n',
            (_, Some(escaped)) => escaped,
            (plain, None) => plain,
        });
    }
    out
}

/// The runs of changed lines in a patch with no lines around its changes.
fn changes_in(patch: &str) -> HashMap<String, Vec<Change>> {
    let mut found = HashMap::new();
    let mut lines = patch.lines().peekable();
    while let Some(line) = lines.next() {
        let Some(names) = line.strip_prefix("diff --git ") else { continue };
        // Both halves are one path when nothing below names another.
        let half = names.get(names.len() / 2 + 1..).map(unquoted).unwrap_or_default();
        let mut path = half.strip_prefix("b/").unwrap_or(&half).to_string();
        let (mut head, mut changes) = (String::new(), Vec::new());
        let mut seen: HashMap<u64, usize> = HashMap::new();
        while let Some(line) = lines.next_if(|line| !line.starts_with("diff --git ")) {
            let Some(hunk) = hunk_of(line) else {
                let named = |lead: &str, side: &str| {
                    Some(unquoted(line.strip_prefix(lead)?)).and_then(|path| Some(path.strip_prefix(side)?.to_string()))
                };
                // The new path comes last, and a deleted file has only the old one.
                let name = named("--- ", "a/").or_else(|| named("+++ ", "b/")).or_else(|| named("rename to ", ""));
                path = name.unwrap_or(path);
                head.push_str(line);
                head.push('\n');
                continue;
            };
            let count = |lines: Option<(usize, usize)>| lines.map_or(0, |(first, last)| last + 1 - first);
            let mut text = String::new();
            // A changed line can look like a header, so the lines are counted.
            for line in lines.by_ref().filter(|line| !line.starts_with('\\')).take(count(hunk.old) + count(hunk.new)) {
                text.push_str(line);
                text.push('\n');
            }
            let name = hash(&text);
            let twins = seen.entry(name).or_default();
            changes.push(Change { old: hunk.old, new: hunk.new, mark: format!("{name:016x}.{twins}") });
            *twins += 1;
        }
        if changes.is_empty() {
            changes.push(Change { old: None, new: None, mark: format!("{:016x}", hash(&head)) });
        }
        found.insert(path, changes);
    }
    found
}

/// FNV-1a, which is the same in every build, so it can be kept.
fn hash(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3))
}

/// Text split at its NUL bytes, with nothing for the last one.
fn pieces(bytes: &[u8]) -> impl Iterator<Item = String> + '_ {
    bytes.split(|b| *b == 0).filter(|piece| !piece.is_empty()).map(|piece| String::from_utf8_lossy(piece).into_owned())
}

/// The links to `node_modules` that a worktree is given are not its changes.
fn linked(path: &str) -> bool {
    path == "node_modules" || path.ends_with("/node_modules")
}

/// The file at a path under `dir`, when the path stays under it.
fn within(dir: &Path, path: &str) -> Result<PathBuf> {
    let plain = Path::new(path).components().all(|part| matches!(part, std::path::Component::Normal(_)));
    let file = dir.join(path);
    // A link in the tree can lead anywhere, and what it leads to is not the change.
    let leads_out = || {
        let real = |p: &Path| std::fs::canonicalize(p).ok();
        match (real(dir), file.parent().and_then(real)) {
            (Some(dir), Some(parent)) => !parent.starts_with(dir),
            _ => false,
        }
    };
    if !plain || path.is_empty() || leads_out() {
        return Err(Error::Outside(path.to_string()));
    }
    Ok(file)
}

fn read_text(file: &Path) -> Option<String> {
    let about = std::fs::symlink_metadata(file).ok()?;
    if about.is_symlink() {
        return std::fs::read_link(file).ok().map(|to| to.to_string_lossy().into_owned());
    }
    let bytes = std::fs::read(file).ok()?;
    (!is_binary(&bytes)).then(|| String::from_utf8_lossy(&bytes).into_owned())
}

fn is_binary(bytes: &[u8]) -> bool {
    bytes.iter().take(8000).any(|b| *b == 0)
}

/// The arguments every diff is read with, whatever the person's own git settings say.
const DIFF: &[&str] = &[
    "-c",
    "core.quotePath=false",
    "-c",
    "diff.noprefix=false",
    "-c",
    "diff.mnemonicPrefix=false",
    "diff",
    "--no-ext-diff",
    "--no-textconv",
    "--no-color",
    "--find-renames",
];

impl Span {
    /// The arguments that name both ends to `git diff`.
    fn ends(&self) -> Vec<&str> {
        match &self.head {
            At::Commit(sha) => vec![&self.base, sha],
            At::Tree(_) => vec![&self.base],
        }
    }

    fn diff(&self, options: &[&str], paths: &[&str]) -> Result<Vec<u8>> {
        let mut args = DIFF.to_vec();
        args.extend(options);
        args.extend(self.ends());
        args.push("--");
        args.extend(paths);
        raw(&self.dir, &args)
    }

    /// Every file that differs, by path.
    pub fn files(&self) -> Result<Vec<Changed>> {
        let listed = self.diff(&["--raw", "--numstat", "--abbrev=16", "-z"], &[])?;
        let mut files = listed_files(&listed);
        if let At::Tree(tree) = &self.head {
            for file in files.iter_mut().filter(|file| file.kind != Kind::Deleted) {
                file.stamp = stamp_of(&tree.join(&file.path));
            }
            for path in pieces(&raw(tree, &["ls-files", "--others", "--exclude-standard", "-z"])?) {
                let file = tree.join(&path);
                if linked(&path) || file.is_dir() {
                    continue;
                }
                let text = read_text(&file);
                files.push(Changed {
                    old_path: None,
                    kind: Kind::Added,
                    added: text.as_ref().map_or(0, |text| text.lines().count()),
                    removed: 0,
                    binary: text.is_none(),
                    untracked: true,
                    stamp: stamp_of(&file),
                    path,
                });
            }
        }
        files.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(files)
    }

    /// The path of every file git tracks at the head.
    pub fn paths(&self) -> Result<Vec<String>> {
        let listed = match &self.head {
            At::Commit(sha) => raw(&self.dir, &["ls-tree", "-r", "-z", "--name-only", "--full-tree", sha])?,
            At::Tree(tree) => raw(tree, &["ls-files", "-z"])?,
        };
        Ok(pieces(&listed).collect())
    }

    /// One file's patch, with the whole file around its changes unless the file is very large.
    pub fn patch(&self, file: &Changed) -> Result<String> {
        if let (true, At::Tree(tree)) = (file.untracked, &self.head) {
            return Ok(added_patch(&file.path, &read_text(&within(tree, &file.path)?).unwrap_or_default()));
        }
        let paths: Vec<&str> = file.old_path.iter().map(String::as_str).chain([file.path.as_str()]).collect();
        let whole = self.diff(&["-U1000000"], &paths)?;
        let read = if whole.len() > MOST_PATCH { self.diff(&[&format!("-U{AROUND}")], &paths)? } else { whole };
        Ok(String::from_utf8_lossy(&read).into_owned())
    }

    /// Every run of changed lines, by the path of its file.
    pub fn changes(&self, files: &[Changed]) -> Result<HashMap<String, Vec<Change>>> {
        let patch = self.diff(&["-U0", "--full-index"], &[])?;
        let mut found = changes_in(&String::from_utf8_lossy(&patch));
        if let At::Tree(tree) = &self.head {
            for file in files.iter().filter(|file| file.untracked) {
                let text = within(tree, &file.path).ok().and_then(|at| read_text(&at));
                let patch = match &text {
                    Some(text) => added_patch(&file.path, text),
                    None => format!("diff --git a/{0} b/{0}\nbinary {1}\n", file.path, file.stamp),
                };
                // The path is as it is on disk, where a patch may quote it.
                found.extend(changes_in(&patch).into_values().next().map(|changes| (file.path.clone(), changes)));
            }
        }
        Ok(found)
    }

    /// The first and last line of each hunk on the old side and the new one,
    /// which are the only lines GitHub takes a comment on.
    pub fn hunks(&self, file: &Changed) -> Result<Vec<Hunk>> {
        let paths: Vec<&str> = file.old_path.iter().map(String::as_str).chain([file.path.as_str()]).collect();
        let patch = self.diff(&["-U3"], &paths)?;
        Ok(String::from_utf8_lossy(&patch).lines().filter_map(hunk_of).collect())
    }

    /// A file's text at the head. `None` when it is not there or is not text.
    pub fn text(&self, path: &str) -> Option<String> {
        match &self.head {
            At::Commit(sha) => text_at(&self.dir, sha, path),
            At::Tree(tree) => read_text(&within(tree, path).ok()?),
        }
    }

    /// Whether a file is there at the head.
    pub fn has(&self, path: &str) -> bool {
        match &self.head {
            At::Commit(sha) => raw(&self.dir, &["cat-file", "-e", &format!("{sha}:{path}")]).is_ok(),
            At::Tree(tree) => within(tree, path).is_ok_and(|file| file.symlink_metadata().is_ok()),
        }
    }

    /// Where a file that is not at the head has gone, when it was renamed on
    /// the way. The commits between are followed first, because a file that is
    /// renamed and then edited a lot no longer looks like the one it was. When
    /// they do not tell, `seen` is a commit that had the file.
    pub fn moved_to(&self, path: &str, seen: &str) -> Option<String> {
        let mut renames = self.renames_committed().to_vec();
        if let At::Tree(_) = &self.head {
            renames.extend(self.renames_since(&self.commit));
        }
        let along = |renames: &[(String, String)]| follow(renames, path).filter(|to| self.has(to));
        let is_commit = seen.len() >= 7 && seen.bytes().all(|b| b.is_ascii_hexdigit());
        along(&renames).or_else(|| along(&is_commit.then(|| self.renames_since(seen))?))
    }

    /// Every rename in the commits from the base to the head's, oldest first.
    /// Those never change, so they are read once.
    fn renames_committed(&self) -> Arc<Vec<(String, String)>> {
        type Read = HashMap<(PathBuf, String, String), Arc<Vec<(String, String)>>>;
        static READ: LazyLock<Mutex<Read>> = LazyLock::new(Mutex::default);
        let key = (self.dir.clone(), self.base.clone(), self.commit.clone());
        let read = || READ.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(had) = read().get(&key) {
            return had.clone();
        }
        let span = format!("{}..{}", self.base, self.commit);
        let args = ["log", "--format=", "--reverse", "--topo-order", "--find-renames", "--diff-filter=R"];
        let Ok(listed) = raw(&self.dir, &[&args[..], &["--name-status", "-z", &span, "--"]].concat()) else {
            return Arc::default();
        };
        let found = Arc::new(renames_in(&listed));
        read().insert(key, found.clone());
        found
    }

    /// The renames between a commit and the head, as one step.
    fn renames_since(&self, commit: &str) -> Vec<(String, String)> {
        let mut args = DIFF.to_vec();
        args.extend(["--diff-filter=R", "--name-status", "-z", commit]);
        if let At::Commit(sha) = &self.head {
            args.push(sha);
        }
        args.push("--");
        raw(&self.dir, &args).map(|listed| renames_in(&listed)).unwrap_or_default()
    }

    /// A file's text at the base. `None` when it is not there or is not text.
    pub fn base_text(&self, path: &str) -> Option<String> {
        text_at(&self.dir, &self.base, path)
    }

    /// The lines that hold a text, with the files in `first` ahead of the
    /// others. A `word` counts only where it stands alone, and its likely
    /// definitions lead.
    pub fn search(&self, text: &str, word: bool, first: &HashSet<String>) -> Result<Vec<Hit>> {
        let sought = if word { text.trim() } else { text };
        if sought.trim().is_empty() || sought.contains(['\n', '\0']) {
            return Ok(Vec::new());
        }
        let mut args = vec!["grep", "-n", "-z", "-I", "-F", "--no-color", "--full-name", "-m", "40"];
        if word {
            args.push("-w");
        } else if any_case(sought) {
            args.push("-i");
        }
        args.extend(["-e", sought]);
        let prefix = match &self.head {
            At::Commit(sha) => {
                args.push(sha);
                format!("{sha}:")
            }
            At::Tree(_) => {
                args.push("--untracked");
                String::new()
            }
        };
        let out = command(&self.dir).args(&args).output()?;
        // Status 1 with nothing on stderr is a search that found nothing.
        if !out.status.success() && !out.stderr.is_empty() {
            return Err(said(&out));
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let mut hits: Vec<Hit> = text
            .lines()
            .filter_map(|line| {
                let mut parts = line.splitn(3, '\0');
                let path = parts.next()?;
                let number = parts.next()?.parse().ok()?;
                let text = parts.next()?.trim();
                Some(Hit {
                    path: path.strip_prefix(&prefix).unwrap_or(path).to_string(),
                    line: number,
                    defines: word && defines(text, sought),
                    text: near(text, sought),
                })
            })
            .collect();
        hits.sort_by_key(|hit| (!hit.defines, !first.contains(&hit.path)));
        hits.truncate(MOST_HITS);
        Ok(hits)
    }
}

/// Whether a text is found in any case, which it is until it has a capital.
pub fn any_case(text: &str) -> bool {
    !text.chars().any(char::is_uppercase)
}

/// A line, or the part of a long one around the text.
fn near(line: &str, text: &str) -> String {
    if line.chars().count() <= MOST_LINE {
        return line.to_string();
    }
    let found = RegexBuilder::new(&regex::escape(text)).case_insensitive(any_case(text)).build().ok();
    let at = found.and_then(|found| found.find(line)).map_or(0, |found| line[..found.start()].chars().count());
    let skipped = if at + text.chars().count() <= MOST_LINE { 0 } else { at - LEAD.min(at) };
    let part: String = line.chars().skip(skipped).take(MOST_LINE).collect();
    if skipped > 0 { format!("\u{2026}{part}") } else { part }
}

/// The words that come before a name where it is defined, in the languages the pane highlights.
static DEFINING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"\b(?:fn|function\*?|class|struct|enum|union|trait|interface|type|const|let|var|val|static|def|func|fun|mod|module|namespace|object|record|macro_rules!|typedef|impl)\s+(?:mut\s+|\([^)]*\)\s*)?$",
    )
    .expect("a valid pattern")
});

/// Whether a line looks like the place a name is defined.
fn defines(line: &str, name: &str) -> bool {
    line.match_indices(name).any(|(at, _)| {
        let after = line[at + name.len()..].trim_start();
        // A method opens a body on the line that names it, with nothing assigned or called before it.
        let method = after.starts_with('(')
            && line.trim_end().ends_with('{')
            && !line[..at].contains(['=', '(', '.'])
            && !["if", "for", "while", "switch", "return", "match", "await"]
                .iter()
                .any(|word| line[..at].split_whitespace().any(|had| had == *word));
        method || DEFINING.is_match(&line[..at])
    })
}

/// One hunk: its first and last line on each side. A side it has no lines on is `None`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hunk {
    pub old: Option<(usize, usize)>,
    pub new: Option<(usize, usize)>,
}

fn hunk_of(line: &str) -> Option<Hunk> {
    let mut words = line.strip_prefix("@@ -")?.split(' ');
    let range = |word: &str| -> Option<Option<(usize, usize)>> {
        let (start, count) = word.split_once(',').unwrap_or((word, "1"));
        let (start, count): (usize, usize) = (start.parse().ok()?, count.parse().ok()?);
        Some((count > 0).then(|| (start, start + count - 1)))
    };
    Some(Hunk { old: range(words.next()?)?, new: range(words.next()?.strip_prefix('+')?)? })
}

/// The old and new paths `--name-status -z` lists for renames.
fn renames_in(listed: &[u8]) -> Vec<(String, String)> {
    let mut words =
        pieces(listed).map(|word| word.trim_start_matches('\n').to_string()).filter(|word| !word.is_empty());
    let mut found = Vec::new();
    while let (Some(_), Some(old), Some(new)) = (words.next(), words.next(), words.next()) {
        found.push((old, new));
    }
    found
}

/// Where a path ends up. A name that was used twice is the file that left it last.
fn follow(renames: &[(String, String)], path: &str) -> Option<String> {
    let first = renames.iter().rposition(|(old, _)| old == path)?;
    let after = renames[first..].iter();
    Some(after.fold(path, |at, (old, new)| if old == at { new } else { at }).to_string())
}

fn text_at(dir: &Path, commit: &str, path: &str) -> Option<String> {
    let bytes = raw(dir, &["cat-file", "blob", &format!("{commit}:{path}")]).ok()?;
    (!is_binary(&bytes)).then(|| String::from_utf8_lossy(&bytes).into_owned())
}

fn stamp_of(file: &Path) -> String {
    let Ok(about) = std::fs::symlink_metadata(file) else { return String::new() };
    let at = about.modified().ok().and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok());
    format!("{}-{}", at.map_or(0, |at| at.as_nanos()), about.len())
}

/// The files `git diff --raw --numstat -z` lists.
fn listed_files(listed: &[u8]) -> Vec<Changed> {
    // An empty piece is meaningful here: it is the path of a renamed file's counts.
    let mut words = listed.split(|b| *b == 0).map(|piece| String::from_utf8_lossy(piece).into_owned());
    let mut files: Vec<Changed> = Vec::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    while let Some(word) = words.next() {
        if let Some(about) = word.strip_prefix(':') {
            let fields: Vec<&str> = about.split(' ').collect();
            let [_, _, old, new, kind] = fields[..] else { continue };
            let Some(first) = words.next() else { break };
            let renamed = kind.starts_with(['R', 'C']);
            let (old_path, path) =
                if renamed { (Some(first), words.next().unwrap_or_default()) } else { (None, first) };
            at.insert(path.clone(), files.len());
            files.push(Changed {
                path,
                old_path,
                kind: match kind.chars().next() {
                    Some('A' | 'C') => Kind::Added,
                    Some('D') => Kind::Deleted,
                    Some('R') => Kind::Renamed,
                    _ => Kind::Modified,
                },
                added: 0,
                removed: 0,
                binary: false,
                untracked: false,
                stamp: format!("{old}-{new}"),
            });
            continue;
        }
        let mut counts = word.splitn(3, '\t');
        let (Some(added), Some(removed), Some(path)) = (counts.next(), counts.next(), counts.next()) else { continue };
        let path = if path.is_empty() {
            words.next();
            words.next().unwrap_or_default()
        } else {
            path.to_string()
        };
        if let Some(file) = at.get(&path).and_then(|at| files.get_mut(*at)) {
            file.binary = added == "-";
            file.added = added.parse().unwrap_or(0);
            file.removed = removed.parse().unwrap_or(0);
        }
    }
    files
}

/// The patch that adds a whole file.
fn added_patch(path: &str, text: &str) -> String {
    let head = format!("diff --git a/{path} b/{path}\nnew file mode 100644\n");
    let count = text.lines().count();
    if count == 0 {
        return head;
    }
    let mut patch = format!("{head}--- /dev/null\n+++ b/{path}\n@@ -0,0 +1,{count} @@\n");
    for line in text.split_inclusive('\n') {
        patch.push('+');
        patch.push_str(line);
    }
    if !text.ends_with('\n') {
        patch.push_str("\n\\ No newline at end of file\n");
    }
    patch
}

/// Keep a text in the repo's object store, and return the name git gives it.
pub fn keep(dir: &Path, text: &str) -> Result<String> {
    let mut git = command(dir)
        .args(["hash-object", "-w", "--stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    if let Some(mut stdin) = git.stdin.take() {
        stdin.write_all(text.as_bytes())?;
    }
    let out = git.wait_with_output()?;
    if out.status.success() { Ok(String::from_utf8_lossy(&out.stdout).trim().to_string()) } else { Err(said(&out)) }
}

/// A text [`keep`] stored, while git still has it.
pub fn kept(dir: &Path, name: &str) -> Option<String> {
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    raw(dir, &["cat-file", "blob", name]).ok().map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}

/// A file's text at a commit, with the name git keeps it under.
pub fn blob_at(dir: &Path, commit: &str, path: &str) -> Option<(String, String)> {
    if commit.is_empty() || !commit.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let name = git(dir, &["rev-parse", "--verify", "--quiet", &format!("{commit}:{path}")]).ok()?;
    Some((name, text_at(dir, commit, path)?))
}

/// Write one file and commit it alone. Edits in other files stay as they are.
pub fn commit_file(tree: &Path, path: &str, text: &str, message: &str) -> Result<String> {
    let file = within(tree, path)?;
    let had = std::fs::read(&file).ok();
    if had.as_deref() == Some(text.as_bytes()) {
        return Err(Error::NoChange);
    }
    std::fs::write(&file, text)?;
    let committed = git(tree, &["add", "--", path])
        .and_then(|_| git(tree, &["commit", "--quiet", "-m", message, "--only", "--", path]));
    if let Err(err) = committed {
        // A commit a hook refused leaves the file as it was.
        match had {
            Some(had) => std::fs::write(&file, had)?,
            None => std::fs::remove_file(&file)?,
        }
        let _ = git(tree, &["reset", "--quiet", "--", path]);
        return Err(err);
    }
    commit_of(tree, "HEAD")
}

/// Undo one commit with a commit of its own, so the ones after it stay.
pub fn undo(tree: &Path, sha: &str) -> Result<String> {
    if sha.is_empty() || !sha.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(Error::Git(format!("{sha} is not a commit")));
    }
    if let Err(err) = git(tree, &["revert", "--no-edit", sha]) {
        let _ = git(tree, &["revert", "--abort"]);
        return Err(err);
    }
    commit_of(tree, "HEAD")
}

/// What one commit changed, as a patch.
pub fn commit_patch(dir: &Path, sha: &str) -> Result<String> {
    let plain = ["-c", "core.quotePath=false", "-c", "diff.noprefix=false", "-c", "diff.mnemonicPrefix=false"];
    let show = ["show", "--format=", "--patch", "--no-color", "--no-ext-diff", "--no-textconv", "--find-renames", sha];
    Ok(String::from_utf8_lossy(&raw(dir, &[plain.as_slice(), &show].concat())?).into_owned())
}

/// The whole name of a commit given by part of it.
pub fn commit_named(tree: &Path, sha: &str) -> Result<String> {
    if sha.is_empty() || !sha.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(Error::Git(format!("{sha} is not a commit")));
    }
    commit_of(tree, sha)
}

/// Whether every commit of `HEAD` that no remote has is one of `known`, with nothing uncommitted.
pub fn only_unpushed(tree: &Path, known: &[String]) -> bool {
    let clean = raw(tree, &["status", "--porcelain", "-z", "--no-renames"])
        .is_ok_and(|status| pieces(&status).all(|entry| linked(entry.get(3..).unwrap_or_default())));
    let Ok(unpushed) = git(tree, &["rev-list", "-n", "200", "HEAD", "--not", "--remotes", "--glob=refs/skbd/pull"])
    else {
        return false;
    };
    clean && !unpushed.is_empty() && unpushed.lines().all(|sha| known.iter().any(|had| had == sha))
}

/// The text a new pull request starts from: the first commit's subject, and
/// the other messages above the repo's own template.
pub fn proposed(place: &Place) -> Result<(String, String)> {
    let tree = place.dir();
    let range = format!("{}..HEAD", place.cut_from);
    let log = git(tree, &["log", "-n", "50", "--reverse", "--format=%s%x1f%b%x1e", &range])?;
    let commits: Vec<(String, String)> = log
        .split('\u{1e}')
        .filter_map(|entry| entry.trim().split_once('\u{1f}'))
        .map(|(subject, body)| (subject.to_string(), body.trim().to_string()))
        .collect();
    let title = commits.first().map(|(subject, _)| subject.clone()).unwrap_or_default();
    let mut body = match commits.as_slice() {
        [] => String::new(),
        [(_, body)] => body.clone(),
        many => many.iter().map(|(subject, _)| format!("- {subject}")).collect::<Vec<_>>().join("\n"),
    };
    if let Some(template) = template(tree) {
        body = [body, template].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join("\n\n");
    }
    Ok((title, body))
}

/// The repo's pull request template, when it has one.
pub fn template(tree: &Path) -> Option<String> {
    ["", ".github", "docs"].iter().find_map(|dir| {
        let listed = std::fs::read_dir(tree.join(dir)).ok()?;
        let named = |name: &std::ffi::OsStr| {
            ["pull_request_template.md", "pull_request_template.txt"]
                .iter()
                .any(|want| name.to_string_lossy().eq_ignore_ascii_case(want))
        };
        let file = listed.flatten().find(|entry| named(&entry.file_name()))?;
        std::fs::read_to_string(file.path()).ok().map(|text| text.trim().to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Repo {
        _dir: tempfile::TempDir,
        origin: PathBuf,
        tree: PathBuf,
    }

    fn sh(dir: &Path, args: &[&str]) -> String {
        git(dir, args).unwrap_or_else(|err| panic!("git {args:?}: {err}"))
    }

    fn write(dir: &Path, path: &str, text: &str) {
        let file = dir.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }

    fn commit(dir: &Path, message: &str) -> String {
        sh(dir, &["add", "-A"]);
        sh(dir, &["commit", "-q", "-m", message]);
        sh(dir, &["rev-parse", "HEAD"])
    }

    fn settle(dir: &Path) {
        for (key, value) in [("user.name", "t"), ("user.email", "t@example.com"), ("commit.gpgsign", "false")] {
            sh(dir, &["config", key, value]);
        }
    }

    /// An origin with a base branch and pull request 7, and a clone on that request's branch.
    fn repo() -> Repo {
        let dir = tempfile::tempdir().unwrap();
        let origin = dir.path().join("o/r");
        std::fs::create_dir_all(&origin).unwrap();
        sh(&origin, &["init", "-q", "-b", "main"]);
        settle(&origin);
        write(&origin, "src/a.rs", "fn one() {}\nfn two() {}\nfn three() {}\n");
        write(&origin, "old name.txt", "one\ntwo\nthree\nfour\n");
        commit(&origin, "base");
        sh(&origin, &["checkout", "-q", "-b", "work"]);
        write(&origin, "src/a.rs", "fn one() {}\nfn second() {}\nfn three() {}\n");
        sh(&origin, &["mv", "old name.txt", "new name.txt"]);
        commit(&origin, "work");
        sh(&origin, &["update-ref", "refs/pull/7/head", "HEAD"]);
        let tree = dir.path().join("tree");
        sh(dir.path(), &["clone", "-q", "-b", "work", &origin.to_string_lossy(), &tree.to_string_lossy()]);
        settle(&tree);
        // The base moves on, which a pull request's own changes leave out.
        sh(&origin, &["checkout", "-q", "main"]);
        write(&origin, "later.txt", "later\n");
        commit(&origin, "later");
        Repo { origin, tree, _dir: dir }
    }

    fn place(repo: &Repo) -> Place {
        Place {
            checkout: repo.tree.clone(),
            worktree: Some(repo.tree.clone()),
            pull: Some(Pull { number: 7, base: "main".into() }),
            cut_from: "origin/main".into(),
        }
    }

    fn paths(files: &[Changed]) -> Vec<(&str, Kind)> {
        files.iter().map(|file| (file.path.as_str(), file.kind)).collect()
    }

    #[test]
    fn pushed_changes_are_read_without_a_worktree() {
        let repo = repo();
        let place = Place { worktree: None, ..place(&repo) };
        place.fetch().unwrap();
        let span = place.span(Version::Pushed).unwrap();
        let files = span.files().unwrap();
        assert_eq!(paths(&files), [("new name.txt", Kind::Renamed), ("src/a.rs", Kind::Modified)]);
        assert_eq!(files[0].old_path.as_deref(), Some("old name.txt"));
        assert_eq!((files[1].added, files[1].removed), (1, 1));
        let patch = span.patch(&files[1]).unwrap();
        assert!(patch.contains("-fn two() {}\n+fn second() {}\n fn three() {}"), "the whole file is around: {patch}");
        assert!(span.patch(&files[0]).unwrap().contains("rename to new name.txt"));
        assert_eq!(span.base_text("src/a.rs").unwrap().lines().nth(1), Some("fn two() {}"));
        assert_eq!(span.hunks(&files[1]).unwrap(), [Hunk { old: Some((1, 3)), new: Some((1, 3)) }]);
        assert!(place.span(Version::Local).is_err());
    }

    #[test]
    fn a_file_the_branch_made_and_renamed_is_found_by_its_first_name() {
        let repo = repo();
        let lines = |from: usize, to: usize| (from..to).map(|n| format!("line {n}\n")).collect::<String>();
        write(&repo.tree, "host.rs", &lines(0, 40));
        commit(&repo.tree, "a new file");
        let seen = sh(&repo.tree, &["rev-parse", "HEAD"]);
        sh(&repo.tree, &["mv", "host.rs", "client.rs"]);
        commit(&repo.tree, "a better name");
        // By now the two have little in common.
        write(&repo.tree, "client.rs", &format!("{}{}", lines(0, 8), lines(100, 180)));
        commit(&repo.tree, "much more");
        let place = place(&repo);
        place.fetch().unwrap();
        let span = place.span(Version::Local).unwrap();
        assert!(span.files().unwrap().iter().all(|file| file.old_path.as_deref() != Some("host.rs")));
        assert!(!span.has("host.rs") && span.has("client.rs"));
        assert_eq!(span.moved_to("host.rs", "").as_deref(), Some("client.rs"));

        // A rename that is not committed is followed from there.
        sh(&repo.tree, &["mv", "client.rs", "peer.rs"]);
        assert_eq!(span.moved_to("host.rs", "").as_deref(), Some("peer.rs"));
        assert_eq!(span.moved_to("never.rs", &seen), None);

        // History that was written over leaves the commit the file was seen in.
        write(&repo.tree, "peer.rs", &lines(0, 39));
        sh(&repo.tree, &["reset", "-q", "--soft", "origin/work"]);
        commit(&repo.tree, "all in one");
        let span = place.span(Version::Local).unwrap();
        assert_eq!(span.moved_to("host.rs", ""), None);
        assert_eq!(span.moved_to("host.rs", &seen).as_deref(), Some("peer.rs"));
    }

    #[test]
    fn a_name_used_twice_is_the_file_that_left_it_last() {
        let renames = [("a", "b"), ("a", "c"), ("c", "d")].map(|(old, new)| (old.to_string(), new.to_string()));
        assert_eq!(follow(&renames, "a").as_deref(), Some("d"));
        assert_eq!(follow(&renames, "b"), None);
    }

    #[test]
    fn local_changes_hold_unpushed_commits_and_uncommitted_edits() {
        let repo = repo();
        let place = place(&repo);
        place.fetch().unwrap();
        assert!(!place.standing().unwrap().ahead());
        write(&repo.tree, "src/b.rs", "fn four() {}");
        let sha = commit(&repo.tree, "four");
        write(&repo.tree, "src/a.rs", "fn one() {}\nfn edited() {}\nfn three() {}\n");
        write(&repo.tree, "notes/new.md", "# New\n");
        let standing = place.standing().unwrap();
        assert_eq!(standing.unpushed, [Commit { sha: sha.clone(), subject: "four".into() }]);
        assert_eq!((standing.behind, standing.dirty), (0, 2));

        let span = place.span(Version::Local).unwrap();
        let files = span.files().unwrap();
        let named: Vec<&str> = files.iter().map(|file| file.path.as_str()).collect();
        assert_eq!(named, ["new name.txt", "notes/new.md", "src/a.rs", "src/b.rs"]);
        assert!(files[1].untracked);
        assert!(span.patch(&files[1]).unwrap().ends_with("@@ -0,0 +1,1 @@\n+# New\n"));
        assert!(span.text("src/a.rs").unwrap().contains("edited"));
        assert_eq!(place.span(Version::Pushed).unwrap().files().unwrap().len(), 2, "the pushed side is as it was");

        // Only the file that was written gets a new stamp.
        write(&repo.tree, "src/a.rs", "fn one() {}\nfn edited_again() {}\nfn three() {}\n");
        let again = span.files().unwrap();
        let moved: Vec<&str> =
            files.iter().zip(&again).filter(|(a, b)| a.stamp != b.stamp).map(|(a, _)| a.path.as_str()).collect();
        assert_eq!(moved, ["src/a.rs"]);
    }

    #[test]
    fn a_push_sends_the_commits_and_the_worktree_is_level_again() {
        let repo = repo();
        let place = place(&repo);
        place.fetch().unwrap();
        let sha = commit_file(&repo.tree, "src/a.rs", "fn one() {}\n", "Trim").unwrap();
        assert_eq!(place.standing().unwrap().unpushed.len(), 1);
        assert!(only_unpushed(&repo.tree, std::slice::from_ref(&sha)));
        assert!(!only_unpushed(&repo.tree, &[]));
        place.push("origin", "work").unwrap();
        assert_eq!(sh(&repo.origin, &["rev-parse", "work"]), sha);
        assert!(!place.standing().unwrap().ahead());
        assert!(place.push("origin", "--force").is_err());
    }

    #[test]
    fn an_edit_is_committed_alone_and_undone_alone() {
        let repo = repo();
        write(&repo.tree, "new name.txt", "one\ntwo\nthree\nfive\n");
        let first = commit_file(&repo.tree, "src/a.rs", "fn first() {}\n", "First").unwrap();
        assert_eq!(sh(&repo.tree, &["show", "--name-only", "--format=", &first]), "src/a.rs");
        assert!(sh(&repo.tree, &["status", "--porcelain"]).contains("new name.txt"), "the other edit stays");
        commit_file(&repo.tree, "src/c.rs", "fn c() {}\n", "Second").unwrap();
        undo(&repo.tree, &first).unwrap();
        assert!(std::fs::read_to_string(repo.tree.join("src/a.rs")).unwrap().contains("second"));
        assert!(repo.tree.join("src/c.rs").exists());
        assert!(matches!(commit_file(&repo.tree, "src/c.rs", "fn c() {}\n", "Same"), Err(Error::NoChange)));
        assert!(matches!(commit_file(&repo.tree, "../out.rs", "x", "Out"), Err(Error::Outside(_))));
    }

    #[test]
    fn a_search_lists_definitions_before_uses() {
        let repo = repo();
        let none = HashSet::new();
        write(&repo.tree, "src/0.rs", "fn main() { second(); }\nlet seconds = 1;\n");
        commit(&repo.tree, "use");
        let place = place(&repo);
        place.fetch().unwrap();
        let hits = place.span(Version::Local).unwrap().search("second", true, &none).unwrap();
        let found: Vec<(&str, usize, bool)> =
            hits.iter().map(|hit| (hit.path.as_str(), hit.line, hit.defines)).collect();
        assert_eq!(found, [("src/a.rs", 2, true), ("src/0.rs", 1, false)]);
        let hits = place.span(Version::Pushed).unwrap().search("second", true, &none).unwrap();
        assert_eq!(hits.len(), 1, "the pushed side is searched at its own commit");
        assert_eq!(hits[0].path, "src/a.rs");
        assert!(place.span(Version::Local).unwrap().search("nowhere", true, &none).unwrap().is_empty());
    }

    #[test]
    fn a_text_is_found_inside_words_with_the_changed_files_first() {
        let repo = repo();
        write(&repo.tree, "src/0.rs", "let SECONDS = 1;\n");
        write(&repo.tree, "src/z.rs", "let seconds = 1;\n");
        commit(&repo.tree, "use");
        let place = place(&repo);
        place.fetch().unwrap();
        let span = place.span(Version::Local).unwrap();
        let paths = |text: &str| -> Vec<String> {
            let first = HashSet::from(["src/z.rs".to_string()]);
            span.search(text, false, &first).unwrap().into_iter().map(|hit| hit.path).collect()
        };
        assert_eq!(paths("seconds"), ["src/z.rs", "src/0.rs"]);
        assert_eq!(paths("SECONDS"), ["src/0.rs"], "a capital makes case count");
        assert_eq!(paths("s.c"), [""; 0], "the text is not a pattern");
        assert_eq!(paths("  "), [""; 0]);
    }

    #[test]
    fn a_change_keeps_its_mark_until_its_own_lines_change() {
        let repo = repo();
        let numbered = |edits: &[(usize, &str)]| -> String {
            (1..=40)
                .map(|at| match edits.iter().find(|(line, _)| *line == at) {
                    Some((_, text)) => format!("{text}\n"),
                    None => format!("{at}\n"),
                })
                .collect()
        };
        write(&repo.tree, "a b.txt", &numbered(&[]));
        commit(&repo.tree, "base");
        let base = sh(&repo.tree, &["rev-parse", "HEAD"]);
        let read = || {
            let head = At::Tree(repo.tree.clone());
            let span = Span { dir: repo.tree.clone(), base: base.clone(), head, commit: base.clone() };
            span.changes(&span.files().unwrap()).unwrap()
        };
        write(&repo.tree, "a b.txt", &numbered(&[(5, "-- x"), (20, "same"), (30, "same")]));
        write(&repo.tree, "new.txt", "one\ntwo\n");
        let first = read();
        let of = &first["a b.txt"];
        assert_eq!(
            of.iter().map(|change| change.new).collect::<Vec<_>>(),
            [Some((5, 5)), Some((20, 20)), Some((30, 30))]
        );
        assert_eq!(first["new.txt"].len(), 1);

        // Committing changes nothing, and neither does an edit elsewhere.
        commit(&repo.tree, "one");
        assert_eq!(read(), first);
        write(&repo.tree, "a b.txt", &format!("top\n{}", numbered(&[(5, "-- x"), (20, "other"), (30, "same")])));
        let then = &read()["a b.txt"];
        let marks = |changes: &[Change]| changes.iter().map(|change| change.mark.clone()).collect::<Vec<_>>();
        let (had, has) = (marks(of), marks(then));
        assert_eq!(has.len(), 4);
        assert_eq!((&has[1], &has[3]), (&had[0], &had[2]));
        assert!(!had.contains(&has[0]) && !had.contains(&has[2]));

        // A file that only moved has a change of its own, under its new name.
        sh(&repo.tree, &["checkout", "-q", "--", "."]);
        sh(&repo.tree, &["rm", "-q", "new.txt"]);
        write(&repo.tree, "a b.txt", &numbered(&[]));
        sh(&repo.tree, &["mv", "a b.txt", "c d.txt"]);
        let moved = read();
        assert_eq!(moved.keys().collect::<Vec<_>>(), ["c d.txt"]);
        assert_eq!((moved["c d.txt"][0].old, moved["c d.txt"][0].new), (None, None));
    }

    #[test]
    fn the_paths_are_those_of_the_version_on_screen() {
        let repo = repo();
        write(&repo.tree, "src/only here.rs", "");
        commit(&repo.tree, "one more");
        let place = place(&repo);
        place.fetch().unwrap();
        let has = |version| {
            let paths = place.span(version).unwrap().paths().unwrap();
            assert!(paths.contains(&"src/a.rs".to_string()), "{paths:?}");
            paths.contains(&"src/only here.rs".to_string())
        };
        assert!(has(Version::Local));
        assert!(!has(Version::Pushed));
    }

    #[test]
    fn a_long_line_is_shown_around_the_text() {
        let line = format!("{}Needle{}", "\u{e9}".repeat(500), "b".repeat(500));
        let shown = near(&line, "needle");
        assert!(shown.starts_with('\u{2026}') && shown.contains("Needle"), "{shown}");
        assert_eq!(shown.chars().count(), MOST_LINE + 1);
        assert_eq!(near("short needle", "needle"), "short needle");
    }

    #[test]
    fn a_definition_is_told_from_a_call() {
        assert!(defines("export async function load(id) {", "load"));
        assert!(defines("func (s *Server) Start() error {", "Start"));
        assert!(defines("  render() {", "render"));
        assert!(!defines("  if (render()) {", "render"));
        assert!(!defines("  this.render();", "render"));
        assert!(!defines("return load(id)", "load"));
    }

    #[test]
    fn a_kept_text_is_read_back() {
        let repo = repo();
        let name = keep(&repo.tree, "one\r\ntwo").unwrap();
        assert_eq!(kept(&repo.tree, &name).as_deref(), Some("one\r\ntwo"));
        assert_eq!(kept(&repo.tree, "--help"), None);
    }

    #[test]
    fn a_forks_address_is_written_as_origins_is() {
        let repo = repo();
        let place = place(&repo);
        for (origin, fork) in [
            ("git@github.com:o/r.git", "git@github.com:them/r.git"),
            ("https://github.com/o/r", "https://github.com/them/r.git"),
        ] {
            sh(&repo.tree, &["remote", "set-url", "origin", origin]);
            assert_eq!(place.address_of("them/r").unwrap(), fork);
        }
    }

    #[test]
    fn a_new_pull_request_starts_from_its_commits_and_the_template() {
        let repo = repo();
        write(&repo.tree, ".github/PULL_REQUEST_TEMPLATE.md", "## Why\n");
        commit(&repo.tree, "docs: template");
        let place = Place { pull: None, ..place(&repo) };
        let (title, body) = proposed(&place).unwrap();
        assert_eq!(title, "work");
        assert_eq!(body, "- work\n- docs: template\n\n## Why");
    }
}
