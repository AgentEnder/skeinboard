//! Refs and correlation.
//!
//! A ref is `<adapter>:<id>`, such as `github:nrwl/nx#36629` or
//! `linear:NXC-4730`. The id grammar belongs to the provider, so
//! `nrwl/nx#36629` addresses an issue and a pull request identically and
//! nothing in the string says which. Kind is derived from the URL and never
//! from the ref.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::LazyLock;

use regex::Regex;

use crate::model::{Front, Ref};

static GH_URL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)github\.com/([\w.-]+)/([\w.-]+)/(issues|pull|discussions)/(\d+)").expect("a valid pattern")
});
static LINEAR_URL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)linear\.app/[\w-]+/issue/([A-Za-z][A-Za-z0-9]*-\d+)").expect("a valid pattern"));

pub const KINDS: &[&str] = &["issue", "pr"];

/// Order two strings the way a reader would: case aside first, then exactly.
pub fn locale_cmp(a: &str, b: &str) -> Ordering {
    a.to_lowercase().cmp(&b.to_lowercase()).then_with(|| a.cmp(b))
}

/// The ref a URL addresses, with its kind. `/pull/` is the only thing that
/// distinguishes a PR from an issue, which is why a bare number is never
/// classified.
pub fn ref_of_url(url: &str) -> Option<Ref> {
    if let Some(lin) = LINEAR_URL.captures(url) {
        return Some(Ref::new(format!("linear:{}", lin[1].to_uppercase()), "issue", Some(url)));
    }
    let gh = GH_URL.captures(url)?;
    let segment = gh[3].to_lowercase();
    if segment == "discussions" {
        return None;
    }
    let kind = if segment == "pull" { "pr" } else { "issue" };
    Some(Ref::new(format!("github:{}/{}#{}", &gh[1], &gh[2], &gh[4]), kind, Some(url)))
}

/// A ref split into its adapter and provider id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parsed {
    pub adapter: String,
    pub id: String,
}

/// Split a ref into its adapter and provider id. `None` if it is not a ref.
pub fn parse_ref(r: &str) -> Option<Parsed> {
    let (adapter, id) = r.split_once(':')?;
    // The adapter is the prefix a provider's plugin gives its ids.
    let plain = adapter.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    // A link has a scheme where a ref has its adapter.
    if adapter.is_empty() || id.is_empty() || !plain || id.starts_with("//") {
        return None;
    }
    Some(Parsed { adapter: adapter.to_string(), id: id.to_string() })
}

/// What a ticket's saved text and comments are kept under, or `None` for a
/// ref that has none. A GitHub issue is read from GitHub when it is needed.
/// A Linear ticket goes by its key, and any other provider's by its prefix and id.
pub fn text_key(r: &str) -> Option<String> {
    let Parsed { adapter, id } = parse_ref(r)?;
    let plain = id.chars().all(|c| c.is_ascii_alphanumeric() || ['.', '_', '-'].contains(&c));
    match adapter.as_str() {
        _ if !plain => None,
        "github" => None,
        "linear" => Some(id.to_uppercase()),
        _ => Some(format!("{adapter}.{id}")),
    }
}

/// Compare refs case-insensitively, because Linear uppercases and GitHub does not.
pub fn same_ref(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// A filesystem-safe slug for a ref, used to build a task id.
pub fn slug_of_ref(r: &str) -> String {
    let rest = match r.split_once(':') {
        Some((adapter, rest)) if !adapter.is_empty() && adapter.chars().all(|c| c.is_ascii_alphabetic()) => rest,
        _ => r,
    };
    let mut out = String::new();
    for c in rest.to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').to_string()
}

/// The ref a task is named after. An issue beats a pull request, because the
/// issue is the thing that outlives the attempts at it. Within a kind the
/// lowest-sorting ref wins, so the choice does not depend on scan order.
pub fn anchor_ref(refs: &[Ref]) -> Option<String> {
    let live: Vec<&Ref> = refs.iter().filter(|r| !r.r#ref.is_empty()).collect();
    let issues: Vec<&Ref> = live.iter().copied().filter(|r| r.kind == "issue").collect();
    let pool = if issues.is_empty() { live } else { issues };
    pool.into_iter().min_by(|a, b| locale_cmp(&a.r#ref, &b.r#ref)).map(|r| r.r#ref.clone())
}

/// The id of the task that holds these refs.
pub fn task_id_of(refs: &[Ref]) -> Option<String> {
    anchor_ref(refs).map(|anchor| format!("t-{}", slug_of_ref(&anchor)))
}

/// Put the work a person joined on one task back in one piece.
///
/// Nothing at a provider links it, so the sweep sorts it apart. Work an open PR
/// claims stays with that PR, so the rest moves to the PR that has the task's
/// own refs. Before there is one, it moves to the task's first piece. A PR that
/// was itself joined moves too, with everything it claims.
pub fn join_work(mut groups: Vec<Vec<Ref>>, tasks: &[&Front]) -> Vec<Vec<Ref>> {
    let has = |g: &[Ref], r: &Ref| g.iter().any(|m| same_ref(&m.r#ref, &r.r#ref));
    let claims = |g: &[Ref]| {
        g.iter().any(|r| r.is_pr() && !r.beyond && !r.unresolved && CLAIMS.contains(&r.state.as_deref().unwrap_or("")))
    };
    for front in tasks.iter().filter(|front| !front.joined.is_empty()) {
        // With every ref joined, none is the task's own and the first piece takes the rest.
        let by_hand = |g: &[Ref]| claims(g) && g.iter().any(|r| r.is_pr() && front.has_joined(&r.r#ref));
        let mut into: Vec<usize> = (0..groups.len())
            .filter(|at| {
                claims(&groups[*at]) && !by_hand(&groups[*at]) && front.own_refs().any(|r| has(&groups[*at], r))
            })
            .collect();
        let mut brought: Vec<usize> = (0..groups.len()).filter(|at| by_hand(&groups[*at])).collect();
        let mut loose: Vec<usize> = (0..groups.len())
            .filter(|at| !claims(&groups[*at]) && front.refs.iter().any(|r| has(&groups[*at], r)))
            .collect();
        if into.is_empty() {
            let first = if loose.is_empty() { &mut brought } else { &mut loose };
            into.extend((!first.is_empty()).then(|| first.remove(0)));
        }
        // Several PRs can claim the task's own issue. A joined one goes to the PR the task holds.
        let holds_pr =
            |g: &[Ref]| g.iter().any(|r| r.is_pr() && front.refs.iter().any(|m| same_ref(&m.r#ref, &r.r#ref)));
        let home = into.iter().copied().find(|at| holds_pr(&groups[*at])).or(into.first().copied());
        for at in brought {
            let Some(home) = home else { break };
            for r in std::mem::take(&mut groups[at]) {
                if !has(&groups[home], &r) {
                    groups[home].push(r);
                }
            }
        }
        for at in &loose {
            for r in std::mem::take(&mut groups[*at]) {
                for to in &into {
                    if !has(&groups[*to], &r) {
                        groups[*to].push(r.clone());
                    }
                }
            }
        }
        groups.retain(|g| !g.is_empty());
    }
    groups
}

/// A PR that still speaks for the issues it says it fixes. A closed one does not.
const CLAIMS: &[&str] = &["open", "draft", "merged"];

/// Sort scanned items into pieces of work.
///
/// A pull request is always its own piece of work. Two PRs are never joined,
/// however many issues or tickets they share. An issue or ticket stands alone
/// until a PR claims to fix it. From then on it is a reference on that PR's
/// task, and on every other PR's task that claims it too.
///
/// `edges` are pairs the provider itself recorded (`closingIssuesReferences`, a
/// Linear attachment), never a guess from a body. A closed, unmerged PR claims
/// nothing and stays as history on the issue it was for. A ref an edge names
/// that the scan never fetched rides along as a reference and links nothing
/// further. `beyond` holds what a lookup learned about those, so they can be
/// shown as what they are.
pub fn group_work(items: &[Ref], edges: &[(String, String)], beyond: &[Ref]) -> Vec<Vec<Ref>> {
    let key = |r: &str| r.to_lowercase();
    // Insertion order decides which group forms first, so it is kept.
    let mut order: Vec<String> = Vec::new();
    let mut by_key: HashMap<String, &Ref> = HashMap::new();
    for it in items {
        let k = key(&it.r#ref);
        if by_key.insert(k.clone(), it).is_none() {
            order.push(k);
        }
    }
    // Looked up only to say what they are. They are not yours, so they are
    // never work by themselves and link nothing further.
    let mut known: HashMap<String, &Ref> = HashMap::new();
    for it in beyond {
        let k = key(&it.r#ref);
        if !by_key.contains_key(&k) {
            known.insert(k, it);
        }
    }

    let mut named: HashMap<String, String> = HashMap::new();
    let mut next: HashMap<String, Vec<String>> = HashMap::new();
    let mut link = |a: &str, b: &str| {
        let list = next.entry(key(a)).or_default();
        if !list.contains(&key(b)) {
            list.push(key(b));
        }
        named.entry(key(a)).or_insert_with(|| a.to_string());
    };
    for (a, b) in edges {
        link(a, b);
        link(b, a);
    }

    let is_pr = |k: &str| by_key.get(k).is_some_and(|it| it.kind == "pr");
    let item_of = |k: &str| -> Ref {
        if let Some(it) = by_key.get(k) {
            return (*it).clone();
        }
        if let Some(it) = known.get(k) {
            return Ref { beyond: true, ..(*it).clone() };
        }
        // Never fetched, so its kind is only what the linking record implied.
        let name = named.get(k).cloned().unwrap_or_else(|| k.to_string());
        let kind = if name.contains('#') { "pr" } else { "issue" };
        Ref { unresolved: true, ..Ref::new(name, kind, None) }
    };

    // Everything reachable from `start` without passing through a pull request.
    let reach = |start: &str| -> Vec<String> {
        let mut seen: Vec<String> = vec![start.to_string()];
        let mut have: HashSet<String> = HashSet::from([start.to_string()]);
        let mut queue: VecDeque<String> = VecDeque::from([start.to_string()]);
        while let Some(at) = queue.pop_front() {
            // Only a fetched issue or ticket carries the walk onward.
            if at != start && (!by_key.contains_key(&at) || is_pr(&at)) {
                continue;
            }
            for k in next.get(&at).map(Vec::as_slice).unwrap_or_default() {
                if have.contains(k) || (by_key.contains_key(k) && is_pr(k)) {
                    continue;
                }
                have.insert(k.clone());
                seen.push(k.clone());
                queue.push_back(k.clone());
            }
        }
        seen
    };

    let mut groups: Vec<Vec<String>> = Vec::new();
    let mut claimed: HashSet<String> = HashSet::new();
    let mut spent: Vec<String> = Vec::new();
    for k in &order {
        let it = by_key[k];
        if it.kind != "pr" {
            continue;
        }
        if !CLAIMS.contains(&it.state.as_deref().unwrap_or_default()) {
            spent.push(k.clone());
            continue;
        }
        // Another PR is never a reference on this one, even one the sweep only
        // looked up: a ticket listing two PRs does not make one part of the other.
        let members: Vec<String> =
            reach(k).into_iter().filter(|m| m == k || known.get(m).is_none_or(|it| it.kind != "pr")).collect();
        for m in &members {
            if m != k {
                claimed.insert(m.clone());
            }
        }
        groups.push(members);
    }

    // What no PR claims: issues and tickets, joined only to each other.
    let mut placed: HashSet<String> = HashSet::new();
    for k in &order {
        if by_key[k].kind == "pr" || claimed.contains(k) || placed.contains(k) {
            continue;
        }
        let members: Vec<String> = reach(k).into_iter().filter(|m| !claimed.contains(m)).collect();
        placed.extend(members.iter().cloned());
        groups.push(members);
    }

    // A closed PR is history. It stays on whatever holds the issue it was for,
    // and is only a piece of work by itself when nothing does.
    for k in spent {
        let linked = next.get(&k);
        let mut homed = false;
        for g in &mut groups {
            if g.iter().any(|m| linked.is_some_and(|l| l.contains(m)) && by_key.contains_key(m)) {
                g.push(k.clone());
                homed = true;
            }
        }
        if !homed {
            groups.push(vec![k]);
        }
    }

    let mut out: Vec<Vec<Ref>> = groups
        .into_iter()
        .map(|members| {
            let mut refs: Vec<Ref> = members.iter().map(|m| item_of(m)).collect();
            refs.sort_by(|x, y| locale_cmp(&x.r#ref, &y.r#ref));
            refs
        })
        .collect();
    out.sort_by(|x, y| locale_cmp(&x[0].r#ref, &y[0].r#ref));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(r: &str, kind: &str, state: &str) -> Ref {
        Ref { state: Some(state.to_string()), ..Ref::new(r, kind, None) }
    }

    fn keys(groups: &[Vec<Ref>]) -> Vec<Vec<&str>> {
        groups.iter().map(|g| g.iter().map(|r| r.r#ref.as_str()).collect()).collect()
    }

    fn edge(a: &str, b: &str) -> (String, String) {
        (a.to_string(), b.to_string())
    }

    #[test]
    fn a_url_names_its_ref_and_kind() {
        let pr = ref_of_url("https://github.com/nrwl/nx/pull/36629").unwrap();
        assert_eq!((pr.r#ref.as_str(), pr.kind.as_str()), ("github:nrwl/nx#36629", "pr"));
        let issue = ref_of_url("https://github.com/nrwl/nx/issues/36629").unwrap();
        assert_eq!(issue.kind, "issue");
        let ticket = ref_of_url("https://linear.app/acme/issue/nxc-4730/some-title").unwrap();
        assert_eq!((ticket.r#ref.as_str(), ticket.kind.as_str()), ("linear:NXC-4730", "issue"));
        assert!(ref_of_url("https://github.com/nrwl/nx/discussions/1").is_none());
        assert!(ref_of_url("https://example.com").is_none());
    }

    #[test]
    fn a_ref_splits_into_adapter_and_id() {
        assert_eq!(parse_ref("github:o/r#1").unwrap().id, "o/r#1");
        assert_eq!(parse_ref("jira:X-1").unwrap().adapter, "jira");
        assert!(parse_ref("https://x").is_none());
        assert!(parse_ref("github:").is_none());
        assert!(parse_ref("nothing").is_none());
        assert!(same_ref("linear:nxc-1", "linear:NXC-1"));
        assert_eq!(text_key("linear:nxc-1").as_deref(), Some("NXC-1"));
        assert_eq!(text_key("tracker:TR-7").as_deref(), Some("tracker.TR-7"));
        assert_eq!(text_key("github:o/r#1"), None);
        assert_eq!(text_key("tracker:../x"), None, "a key is a file's name");
    }

    #[test]
    fn a_task_is_named_after_its_issue() {
        let refs = [Ref::new("github:nrwl/nx#40", "pr", None), Ref::new("github:nrwl/nx#36629", "issue", None)];
        assert_eq!(task_id_of(&refs).as_deref(), Some("t-nrwl-nx-36629"));
        assert_eq!(task_id_of(&refs[..1]).as_deref(), Some("t-nrwl-nx-40"));
        assert_eq!(task_id_of(&[]), None);
        assert_eq!(slug_of_ref("linear:NXC-4730"), "nxc-4730");
    }

    #[test]
    fn each_pr_is_its_own_piece_of_work() {
        let items = [
            item("github:o/r#1", "issue", "open"),
            item("github:o/r#2", "pr", "open"),
            item("github:o/r#3", "pr", "open"),
        ];
        let edges = [edge("github:o/r#2", "github:o/r#1"), edge("github:o/r#3", "github:o/r#1")];
        let groups = group_work(&items, &edges, &[]);
        assert_eq!(keys(&groups), vec![vec!["github:o/r#1", "github:o/r#2"], vec!["github:o/r#1", "github:o/r#3"]]);
    }

    #[test]
    fn an_unclaimed_issue_stands_alone_and_a_closed_pr_is_history() {
        let items = [
            item("github:o/r#1", "issue", "open"),
            item("github:o/r#2", "pr", "closed"),
            item("github:o/r#9", "pr", "closed"),
        ];
        let edges = [edge("github:o/r#2", "github:o/r#1")];
        let groups = group_work(&items, &edges, &[]);
        assert_eq!(keys(&groups), vec![vec!["github:o/r#1", "github:o/r#2"], vec!["github:o/r#9"]]);
    }

    #[test]
    fn an_unfetched_ref_rides_along_and_links_nothing_further() {
        let items = [item("github:o/r#2", "pr", "open")];
        let edges = [edge("github:o/r#2", "linear:NXC-1"), edge("linear:NXC-1", "github:o/r#7")];
        let groups = group_work(&items, &edges, &[]);
        assert_eq!(keys(&groups), vec![vec!["github:o/r#2", "linear:NXC-1"]]);
        assert!(groups[0][1].unresolved);

        let looked_up = [item("linear:NXC-1", "issue", "Todo")];
        let groups = group_work(&items, &edges, &looked_up);
        assert!(groups[0][1].beyond && !groups[0][1].unresolved);
    }
}
