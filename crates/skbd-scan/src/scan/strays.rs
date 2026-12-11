//! The items a task holds that a provider's sweep no longer returns.

use std::collections::HashSet;

use skbd_store::model::Ref;
use skbd_store::store::Record;

/// Whether an item still has somewhere to go. A provider with workflow states
/// says so in `state_type`. One without them has open, draft, closed and merged.
fn unfinished(r: &Ref) -> bool {
    match r.state_type.as_deref() {
        Some(kind) => !["completed", "canceled", "duplicate"].contains(&kind),
        None => !(r.state_is("closed") || r.state_is("merged")),
    }
}

/// Unfinished items under one provider's prefix that the store holds and the
/// provider's sweep did not return.
///
/// A sweep asks only for what is open and yours. An item that merges, closes,
/// finishes or is handed to somebody else stops matching, and the stored copy
/// would say `open` forever. Whatever fell out of the sweep's scope has to be
/// asked about by name.
pub fn strays_of<S: AsRef<str>>(records: &[Record], scanned: &[S], prefix: &str) -> Vec<String> {
    let seen: HashSet<String> = scanned.iter().map(|r| r.as_ref().to_lowercase()).collect();
    let mut out: Vec<String> = Vec::new();
    for r in records.iter().filter_map(|rec| rec.front.as_ref()).flat_map(|f| &f.refs) {
        let key = r.r#ref.to_lowercase();
        if key.starts_with(prefix) && !seen.contains(&key) && unfinished(r) && !out.contains(&r.r#ref) {
            out.push(r.r#ref.clone());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use skbd_store::model::Front;

    fn held(refs: Vec<Ref>) -> Record {
        Record { front: Some(Front { refs, ..Front::default() }), ..Record::default() }
    }

    fn stored(r: &str, kind: &str, state: &str) -> Ref {
        Ref { state: Some(state.into()), ..Ref::new(r, kind, None) }
    }

    #[test]
    fn refs_that_left_the_sweep() {
        let records = [
            held(vec![stored("github:o/r#1", "pr", "open"), stored("github:o/r#2", "issue", "open")]),
            held(vec![stored("github:o/r#3", "pr", "merged"), stored("linear:A-1", "issue", "open")]),
        ];
        assert_eq!(
            strays_of(&records, &["github:o/r#2"], "github:"),
            ["github:o/r#1"],
            "an open pr the sweep no longer returns is asked about by name"
        );
        let both = ["github:O/R#1", "github:o/r#2"];
        assert!(strays_of(&records, &both, "github:").is_empty(), "a ref the sweep did return is not");
        let none: [&str; 0] = [];
        let left = strays_of(&records, &none, "github:");
        assert!(!left.contains(&"github:o/r#3".to_string()), "an already-merged pr is not rechecked forever");
        assert!(!left.contains(&"linear:A-1".to_string()), "another provider's refs are not this one's to answer for");
    }
}
