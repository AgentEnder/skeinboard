//! What the board is showing: filters, order and the selected card.
//!
//! None of this touches the window, so it can be tested on its own.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::derive::epoch_of;
use crate::model::{Board, COLUMNS, OPEN, Ref, Task};

/// One way to slice the board. A task carries some values in each, or none.
/// `Of` is a facet a plugin declares, by its key. The rest are the board's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Facet {
    Of(&'static str),
    Priority,
    Project,
    Label,
}

/// A key as a value that lives as long as the program. There are only as
/// many as plugins declare facets.
pub fn kept(key: &str) -> &'static str {
    static KEYS: std::sync::Mutex<BTreeSet<&'static str>> = std::sync::Mutex::new(BTreeSet::new());
    let mut keys = KEYS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(known) = keys.get(key) {
        return known;
    }
    let known: &'static str = Box::leak(key.to_string().into_boxed_str());
    keys.insert(known);
    known
}

impl Facet {
    const OWN: [Self; 3] = [Self::Priority, Self::Project, Self::Label];

    /// The facet a key names.
    pub fn of(key: &str) -> Self {
        Self::OWN.into_iter().find(|own| own.key() == key).unwrap_or_else(|| Self::Of(kept(key)))
    }

    /// Every facet of a board: what its plugins declare, then the board's own.
    pub fn all(board: &Board) -> Vec<Self> {
        board.facets.iter().map(|spec| Self::of(&spec.key)).chain(Self::OWN).collect()
    }

    /// Its name in the settings file and in selectors.
    pub fn key(self) -> &'static str {
        match self {
            Self::Of(key) => key,
            Self::Priority => "priority",
            Self::Project => "project",
            Self::Label => "label",
        }
    }

    /// What the empty value is called, in the facets that give a task without a value one.
    fn none(self) -> Option<&'static str> {
        match self {
            Self::Priority => Some("no priority"),
            Self::Project => Some("no project"),
            Self::Label => Some("no label"),
            Self::Of(_) => None,
        }
    }

    /// A value as a row shows it.
    pub fn name(self, value: &str) -> &str {
        if value.is_empty() { self.none().unwrap_or_default() } else { value }
    }

    /// A task's values, each once. Priority, project and label give a task
    /// with none the empty value, so it can be hidden too.
    pub fn values(self, t: &Task) -> Vec<String> {
        let mut found: Vec<String> = match self {
            Self::Of(key) => t.issues.iter().chain(&t.prs).filter_map(|r: &Ref| r.facets.get(key).cloned()).collect(),
            Self::Priority => t.priority.iter().map(|p| p.name.clone()).collect(),
            Self::Project => t.projects.clone(),
            Self::Label => t.labels.clone(),
        };
        if found.is_empty() && self.none().is_some() {
            found.push(String::new());
        }
        found.sort();
        found.dedup();
        found
    }
}

/// `Smart` is the order the CLI computed, which also keeps a stack together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Sort {
    #[default]
    Smart,
    Updated,
    Commit,
    Priority,
}

impl Sort {
    pub const ALL: [Self; 4] = [Self::Smart, Self::Updated, Self::Commit, Self::Priority];

    pub fn label(self) -> &'static str {
        match self {
            Self::Smart => "smart order",
            Self::Updated => "last update",
            Self::Commit => "last commit",
            Self::Priority => "priority",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Smart => Self::Updated,
            Self::Updated => Self::Commit,
            Self::Commit => Self::Priority,
            Self::Priority => Self::Smart,
        }
    }

    fn key(self, t: &Task) -> i64 {
        let newest =
            |stamps: &mut dyn Iterator<Item = Option<&str>>| stamps.flatten().filter_map(epoch_of).max().unwrap_or(0);
        match self {
            Self::Smart => 0,
            Self::Updated => newest(&mut t.prs.iter().chain(&t.issues).map(|r| r.updated_at.as_deref())),
            Self::Commit => newest(&mut t.prs.iter().map(|r| r.last_commit_at.as_deref())),
            // Urgent first and unset last. Equal priorities keep the smart order.
            Self::Priority => t.priority.as_ref().map_or(0, |p| 10 - i64::from(p.rank)),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Filters {
    pub text: String,
    /// The values turned off, by facet. A facet with nothing off has no entry.
    pub hidden: BTreeMap<Facet, BTreeSet<String>>,
    pub own_prs: bool,
    pub sort: Sort,
}

fn haystack(t: &Task) -> String {
    let mut parts = vec![t.title.clone(), t.id.clone(), t.status.clone().unwrap_or_default()];
    if let Some(p) = &t.priority {
        parts.push(format!("priority:{}", p.name));
    }
    parts.extend(t.projects.iter().cloned());
    parts.extend(t.labels.iter().cloned());
    for r in t.issues.iter().chain(&t.prs) {
        parts.push(format!("{} {}", r.label, r.title.as_deref().unwrap_or("")));
    }
    parts.join(" ").to_lowercase()
}

impl Filters {
    /// Whether a task is shown.
    ///
    /// The text must match. Then each facet is asked in turn, and every one
    /// must pass. A facet passes a task when any of the task's values in it
    /// is on, and also when the task has no value in it. So a task with only
    /// a Linear ticket passes the repository facet whatever is off there.
    /// What is stored is what is off, so a value first seen after a sweep is on.
    pub fn keeps(&self, t: &Task) -> bool {
        let q = self.text.trim().to_lowercase();
        (q.is_empty() || haystack(t).contains(&q))
            && self.hidden.iter().all(|(facet, off)| {
                let values = facet.values(t);
                values.is_empty() || values.iter().any(|v| !off.contains(v))
            })
            && (!self.own_prs || t.prs.iter().any(|r| !r.theirs))
    }

    pub fn is_off(&self, facet: Facet, value: &str) -> bool {
        self.hidden.get(&facet).is_some_and(|off| off.contains(value))
    }

    pub fn toggle(&mut self, facet: Facet, value: &str) {
        let off = self.hidden.entry(facet).or_default();
        if !off.remove(value) {
            off.insert(value.to_string());
        }
        self.hidden.retain(|_, off| !off.is_empty());
    }

    /// Turn off exactly these values of a facet. None of them turns the whole facet on.
    pub fn hide(&mut self, facet: Facet, values: impl IntoIterator<Item = String>) {
        self.hidden.insert(facet, values.into_iter().collect());
        self.hidden.retain(|_, off| !off.is_empty());
    }

    /// Leave one value of a facet on and turn every other one off.
    pub fn only(&mut self, board: &Board, facet: Facet, value: &str) {
        let others = self.tally(board, facet).into_iter().map(|row| row.0).filter(|v| v != value);
        self.hide(facet, others.collect::<Vec<_>>());
    }

    /// How many values are off, over every facet.
    pub fn off(&self) -> usize {
        self.hidden.values().map(BTreeSet::len).sum()
    }

    /// A facet's values with how many tasks carry each, done ones included.
    /// The most common comes first, priorities go by rank, and the empty
    /// value is last. A value that is off stays listed when no task has it.
    pub fn tally(&self, board: &Board, facet: Facet) -> Vec<(String, usize)> {
        let mut counts: BTreeMap<String, usize> =
            self.hidden.get(&facet).into_iter().flatten().map(|v| (v.clone(), 0)).collect();
        let mut ranks: HashMap<&str, u8> = HashMap::new();
        for t in OPEN.iter().chain(&["done"]).flat_map(|lane| board.lane(lane)) {
            for value in facet.values(t) {
                *counts.entry(value).or_default() += 1;
            }
            if let Some(p) = &t.priority {
                ranks.insert(&p.name, p.rank);
            }
        }
        let mut rows: Vec<(String, usize)> = counts.into_iter().collect();
        rows.sort_by_key(|(value, count)| {
            let rank = if facet == Facet::Priority { ranks.get(value.as_str()).copied().unwrap_or(u8::MAX) } else { 0 };
            (value.is_empty(), rank, Reverse(*count), value.clone())
        });
        rows
    }

    /// One column's cards, filtered and in the chosen order.
    pub fn lane<'a>(&self, board: &'a Board, lane: &str) -> Vec<&'a Task> {
        let mut kept: Vec<&Task> = board.lane(lane).iter().filter(|t| self.keeps(t)).collect();
        if self.sort != Sort::Smart {
            // Stable, so a task with no date keeps its smart position at the end.
            kept.sort_by_key(|t| std::cmp::Reverse(self.sort.key(t)));
        }
        kept
    }
}

/// The columns on screen. `ready` appears only when something is in it.
pub fn columns(board: &Board) -> Vec<&'static str> {
    COLUMNS.iter().copied().filter(|l| *l != "ready" || !board.lane("ready").is_empty()).collect()
}

/// The card `delta` steps from the selected one, clamped to the column.
pub fn step<'a>(cards: &[&'a Task], selected: Option<&str>, delta: i32) -> Option<&'a str> {
    if cards.is_empty() {
        return None;
    }
    let last = cards.len() as i32 - 1;
    let next = match selected.and_then(|id| cards.iter().position(|t| t.id == id)) {
        Some(at) => at as i32 + delta,
        None if delta > 0 => 0,
        None => last,
    };
    Some(cards[next.clamp(0, last) as usize].id.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Priority, Ref};

    fn task(id: &str, rank: Option<u8>, theirs: Option<bool>) -> Task {
        Task {
            id: id.into(),
            title: format!("title of {id}"),
            priority: rank.map(|rank| Priority { rank, name: "x".into() }),
            prs: theirs
                .map(|theirs| Ref { kind: "pr".into(), label: "o/r#1".into(), theirs, ..Ref::default() })
                .into_iter()
                .collect(),
            ..Task::default()
        }
    }

    fn board(tasks: Vec<Task>) -> Board {
        let mut b = Board::default();
        b.groups.insert("mine".into(), tasks);
        b
    }

    /// A ref with the facet values the built-in plugins give one like it.
    fn on(provider: &str, label: &str) -> Ref {
        let sliced: Vec<(&str, &str)> = match (provider, label.split_once('#'), label.split_once('-')) {
            ("github", Some((repo, _)), _) => vec![("org", repo.split('/').next().unwrap_or_default()), ("repo", repo)],
            ("linear", _, Some((team, _))) => vec![("team", team)],
            _ => Vec::new(),
        };
        let facets = sliced.into_iter().map(|(key, value)| (key.to_string(), value.to_string())).collect();
        Ref { provider: provider.into(), label: label.into(), theirs: true, facets, ..Ref::default() }
    }

    /// A task with these refs, and a priority when a rank is given.
    fn held(id: &str, refs: &[(&str, &str)], rank: Option<u8>) -> Task {
        let names = ["urgent", "high", "medium", "low"];
        Task {
            id: id.into(),
            priority: rank.map(|rank| Priority { rank, name: names[usize::from(rank) - 1].into() }),
            issues: refs.iter().map(|(provider, label)| on(provider, label)).collect(),
            ..Task::default()
        }
    }

    #[test]
    fn a_task_has_the_values_of_its_refs_and_of_its_record() {
        let mut t = held("t", &[("github", "nrwl/nx#1"), ("github", "nrwl/nx#2"), ("linear", "NXC-9")], Some(2));
        t.prs = vec![on("github", "nrwl/nx-console#7"), on("github", "me/dotfiles#3")];
        t.labels = vec!["bug".into()];
        assert_eq!(Facet::Of("org").values(&t), ["me", "nrwl"]);
        assert_eq!(Facet::Of("repo").values(&t), ["me/dotfiles", "nrwl/nx", "nrwl/nx-console"]);
        assert_eq!(Facet::Of("team").values(&t), ["NXC"]);
        assert_eq!(Facet::Priority.values(&t), ["high"]);
        assert_eq!(Facet::Label.values(&t), ["bug"]);
        assert_eq!(Facet::Project.values(&t), [""], "no project is a value of its own");

        let bare = Task::default();
        assert!(Facet::Of("org").values(&bare).is_empty() && Facet::Of("repo").values(&bare).is_empty());
        assert!(Facet::Of("team").values(&bare).is_empty());
        assert_eq!(
            (Facet::Priority.values(&bare), Facet::Label.values(&bare)),
            (vec![String::new()], vec![String::new()])
        );
        assert_eq!((Facet::Label.name(""), Facet::Label.name("bug")), ("no label", "bug"));
    }

    #[test]
    fn a_tally_counts_tasks_and_keeps_what_is_off() {
        let mut b = board(vec![
            held("a", &[("github", "nrwl/nx#1")], Some(4)),
            held("b", &[("github", "nrwl/nx#2"), ("github", "nrwl/nx#3")], Some(1)),
            held("c", &[("github", "acme/app#1")], None),
        ]);
        b.groups.insert("done".into(), vec![held("d", &[("linear", "NXC-1")], Some(1))]);
        let mut f = Filters::default();
        let row = |value: &str, count: usize| (value.to_string(), count);
        assert_eq!(f.tally(&b, Facet::Of("org")), [row("nrwl", 2), row("acme", 1)], "a task counts once per value");
        assert_eq!(f.tally(&b, Facet::Of("repo")), [row("nrwl/nx", 2), row("acme/app", 1)]);
        assert_eq!(f.tally(&b, Facet::Of("team")), [row("NXC", 1)], "done tasks count");
        assert_eq!(f.tally(&b, Facet::Priority), [row("urgent", 2), row("low", 1), row("", 1)]);
        assert!(f.tally(&Board::default(), Facet::Of("org")).is_empty());

        f.toggle(Facet::Of("org"), "gone");
        assert_eq!(f.tally(&b, Facet::Of("org")), [row("nrwl", 2), row("acme", 1), row("gone", 0)]);
    }

    #[test]
    fn a_facet_passes_a_task_with_any_value_on_or_with_none_and_the_facets_all_have_to_pass() {
        let b = board(vec![
            held("nx", &[("github", "nrwl/nx#1")], Some(1)),
            held("both", &[("github", "nrwl/nx#2"), ("github", "acme/app#2")], None),
            held("app", &[("github", "acme/app#1")], Some(1)),
            held("ticket", &[("linear", "NXC-1")], None),
        ]);
        let ids = |f: &Filters| f.lane(&b, "mine").iter().map(|t| t.id.clone()).collect::<Vec<_>>();
        let mut f = Filters::default();
        assert_eq!(ids(&f).len(), 4);

        // One value on is enough, and a task with no repository is not judged by them.
        f.toggle(Facet::Of("repo"), "acme/app");
        assert_eq!(ids(&f), ["nx", "both", "ticket"]);
        assert!(f.is_off(Facet::Of("repo"), "acme/app") && !f.is_off(Facet::Of("repo"), "nrwl/nx"));
        f.toggle(Facet::Of("repo"), "nrwl/nx");
        assert_eq!(ids(&f), ["ticket"]);
        assert_eq!(f.off(), 2);

        // An organization that is off hides its repositories' tasks, whatever the repositories say.
        f.hide(Facet::Of("repo"), []);
        f.toggle(Facet::Of("org"), "nrwl");
        assert_eq!(ids(&f), ["both", "app", "ticket"]);

        // Every facet has to pass.
        f.toggle(Facet::Priority, "");
        assert_eq!(ids(&f), ["app"]);
        f.toggle(Facet::Priority, "");
        f.toggle(Facet::Of("team"), "NXC");
        assert_eq!(ids(&f), ["both", "app"]);

        // A value nobody has turned off is on, so a new one shows.
        let fresh = held("new", &[("github", "fresh/repo#1")], None);
        assert!(f.keeps(&fresh));

        f.toggle(Facet::Of("org"), "nrwl");
        f.toggle(Facet::Of("team"), "NXC");
        assert!(f.hidden.is_empty() && f.off() == 0, "a facet with nothing off leaves no entry behind");
    }

    #[test]
    fn only_leaves_one_value_of_a_facet_on() {
        let b = board(vec![
            held("nx", &[("github", "nrwl/nx#1")], None),
            held("app", &[("github", "acme/app#1")], None),
            held("lib", &[("github", "acme/lib#1")], None),
        ]);
        let mut f = Filters::default();
        f.toggle(Facet::Of("repo"), "acme/app");
        f.only(&b, Facet::Of("repo"), "acme/app");
        let ids: Vec<_> = f.lane(&b, "mine").iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["app"]);
        assert_eq!(f.off(), 2);
    }

    #[test]
    fn the_filters_combine() {
        let b = board(vec![
            task("t-1", Some(1), Some(false)),
            task("t-2", Some(1), Some(true)),
            task("t-3", None, Some(false)),
        ]);
        let ids = |f: &Filters| f.lane(&b, "mine").iter().map(|t| t.id.clone()).collect::<Vec<_>>();
        let mut f = Filters::default();
        assert_eq!(ids(&f).len(), 3);
        f.own_prs = true;
        assert_eq!(ids(&f), ["t-1", "t-3"]);
        f.toggle(Facet::Priority, "");
        assert_eq!(ids(&f), ["t-1"]);
        f.text = "  TITLE OF T-2 ".into();
        assert!(ids(&f).is_empty());
    }

    #[test]
    fn sorting_by_update_puts_the_newest_first_and_undated_last() {
        let mut old = task("old", None, Some(false));
        old.prs[0].updated_at = Some("2026-11-01T00:00:00Z".into());
        let mut new = task("new", None, Some(false));
        new.prs[0].updated_at = Some("2026-11-20T00:00:00Z".into());
        let b = board(vec![task("undated", None, None), old, new]);
        let f = Filters { sort: Sort::Updated, ..Filters::default() };
        let ids: Vec<_> = f.lane(&b, "mine").iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["new", "old", "undated"]);
    }

    #[test]
    fn sorting_by_priority_puts_urgent_first_and_unset_last_keeping_the_order_within_one() {
        let b = board(vec![
            task("none", None, None),
            task("low", Some(4), None),
            task("high-a", Some(2), None),
            task("urgent", Some(1), None),
            task("high-b", Some(2), None),
        ]);
        let f = Filters { sort: Sort::Priority, ..Filters::default() };
        let ids: Vec<_> = f.lane(&b, "mine").iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["urgent", "high-a", "high-b", "low", "none"]);
    }

    #[test]
    fn stepping_clamps_and_starts_from_the_near_end() {
        let (a, b) = (task("a", None, None), task("b", None, None));
        let cards = [&a, &b];
        assert_eq!(step(&cards, None, 1), Some("a"));
        assert_eq!(step(&cards, None, -1), Some("b"));
        assert_eq!(step(&cards, Some("a"), 1), Some("b"));
        assert_eq!(step(&cards, Some("b"), 1), Some("b"));
        assert_eq!(step(&[], Some("a"), 1), None);
    }

    #[test]
    fn the_ready_column_shows_only_when_it_has_cards() {
        let mut b = Board::default();
        assert_eq!(columns(&b).len(), 5);
        b.groups.insert("ready".into(), vec![task("r", None, None)]);
        assert_eq!(columns(&b).last(), Some(&"ready"));
    }
}
