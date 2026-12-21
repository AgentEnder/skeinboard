//! Which tasks a `git push` concerns, so the board reads them again as soon as it lands.

use std::path::Path;

use skbd_store::model::Front;

use crate::Ops;

/// What a push sent, as git's `pre-push` hook is told it.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Push {
    /// The checkout it ran in.
    pub dir: String,
    /// The repo's name on the remote, without its owner. A fork carries the same one.
    pub repo: String,
    pub branches: Vec<String>,
}

/// The name of the repo at a remote's URL.
pub fn repo_of(url: &str) -> String {
    let path = url.trim_end_matches('/').trim_end_matches(".git");
    path.rsplit(['/', ':']).next().unwrap_or_default().to_lowercase()
}

/// The branches on a `pre-push` hook's input, where each line reads
/// `<local ref> <local sha> <remote ref> <remote sha>`.
pub fn branches_of(input: &str) -> Vec<String> {
    let branch = |line: &str| line.split_whitespace().nth(2)?.strip_prefix("refs/heads/").map(str::to_string);
    input.lines().filter_map(branch).collect()
}

fn same_dir(a: &str, b: &str) -> bool {
    let real = |dir: &str| std::fs::canonicalize(dir).unwrap_or_else(|_| Path::new(dir).to_path_buf());
    !a.is_empty() && real(a) == real(b)
}

/// A push concerns a task when it ran in one of the task's worktrees, or sent the branch of one of its PRs.
pub fn concerns(front: &Front, push: &Push) -> bool {
    let further = front.worktrees.iter().filter_map(|tree| tree.get("path")?.as_str());
    if front.worktree.as_deref().into_iter().chain(further).any(|dir| same_dir(dir, &push.dir)) {
        return true;
    }
    front.refs.iter().filter(|r| r.kind == "pr").any(|r| {
        let repo = r.r#ref.split('#').next().and_then(|repo| repo.rsplit('/').next()).unwrap_or_default();
        let head = r.head_ref_name.as_deref().unwrap_or_default();
        !push.repo.is_empty() && repo.to_lowercase() == push.repo && push.branches.iter().any(|branch| branch == head)
    })
}

/// The tasks a push concerns, with the task of the agent that pushed first.
pub fn tasks_of(ops: &Ops, push: &Push) -> Vec<String> {
    let mut tasks: Vec<String> = crate::agents::task_here(ops).into_iter().collect();
    for record in ops.store.list(false) {
        if record.front.as_ref().is_some_and(|front| concerns(front, push)) && !tasks.contains(&record.id) {
            tasks.push(record.id);
        }
    }
    tasks
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use skbd_store::model::Ref;

    use super::*;

    #[test]
    fn a_remote_is_known_by_its_repos_name_however_its_url_is_written() {
        for url in ["git@github.com:nrwl/nx.git", "https://github.com/Fork/NX", "ssh://git@github.com/nrwl/nx.git/"] {
            assert_eq!(repo_of(url), "nx", "{url}");
        }
    }

    #[test]
    fn only_branches_are_read_from_what_a_push_sends() {
        let input = "refs/heads/fix abc refs/heads/fix-it 000\nrefs/tags/v1 abc refs/tags/v1 000\n(delete) 000 refs/heads/old abc\n";
        assert_eq!(branches_of(input), ["fix-it", "old"]);
    }

    #[test]
    fn a_push_concerns_the_task_of_its_worktree_or_of_its_branchs_pr() {
        let dir = tempfile::tempdir().unwrap();
        let here = dir.path().to_str().unwrap();
        let pr = Ref { head_ref_name: Some("fix-it".into()), ..Ref::new("github:nrwl/nx#7".to_string(), "pr", None) };
        let push = Push { dir: here.into(), repo: "nx".into(), branches: vec!["fix-it".into()] };
        let elsewhere = Push { dir: "/nowhere".into(), ..push.clone() };

        let in_tree = Front { worktree: Some(here.into()), ..Front::default() };
        assert!(concerns(&in_tree, &push) && !concerns(&in_tree, &elsewhere));
        let in_second = Front { worktrees: vec![json!({ "repo": "o/r", "path": here })], ..Front::default() };
        assert!(concerns(&in_second, &push));

        // A fork's remote carries the repo's name, so a push there counts for the PR.
        let with_pr = Front { refs: vec![pr], ..Front::default() };
        assert!(concerns(&with_pr, &elsewhere));
        assert!(!concerns(&with_pr, &Push { branches: vec!["main".into()], ..elsewhere.clone() }));
        assert!(!concerns(&with_pr, &Push { repo: "ocean".into(), ..elsewhere }));
        assert!(!concerns(&Front::default(), &push));
    }
}
