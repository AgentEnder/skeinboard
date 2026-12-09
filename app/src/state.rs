//! What the board is showing: filters, order and the selected card.
//!
//! None of this touches the window, so it can be tested on its own.

use crate::derive::epoch_of;
use crate::model::{Board, COLUMNS, Task};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PriorityFilter {
    #[default]
    Any,
    Urgent,
    High,
    Medium,
    Set,
    Unset,
}

impl PriorityFilter {
    pub const ALL: [Self; 6] = [Self::Any, Self::Urgent, Self::High, Self::Medium, Self::Set, Self::Unset];

    pub fn label(self) -> &'static str {
        match self {
            Self::Any => "any priority",
            Self::Urgent => "urgent",
            Self::High => "high and up",
            Self::Medium => "medium and up",
            Self::Set => "has a priority",
            Self::Unset => "no priority",
        }
    }

    pub fn passes(self, t: &Task) -> bool {
        let rank = t.priority.as_ref().map(|p| p.rank);
        let ceiling = match self {
            Self::Any => return true,
            Self::Unset => return rank.is_none(),
            Self::Urgent => 1,
            Self::High => 2,
            Self::Medium => 3,
            Self::Set => 4,
        };
        rank.is_some_and(|r| r <= ceiling)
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
    pub priority: PriorityFilter,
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
    pub fn keeps(&self, t: &Task) -> bool {
        let q = self.text.trim().to_lowercase();
        (q.is_empty() || haystack(t).contains(&q))
            && self.priority.passes(t)
            && (!self.own_prs || t.prs.iter().any(|r| !r.theirs))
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

    #[test]
    fn priority_filters_use_the_rank_as_a_ceiling() {
        let (urgent, low, none) = (task("a", Some(1), None), task("b", Some(4), None), task("c", None, None));
        assert!(PriorityFilter::High.passes(&urgent) && !PriorityFilter::High.passes(&low));
        assert!(PriorityFilter::Set.passes(&low) && !PriorityFilter::Set.passes(&none));
        assert!(PriorityFilter::Unset.passes(&none) && !PriorityFilter::Unset.passes(&urgent));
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
        f.priority = PriorityFilter::Urgent;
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
