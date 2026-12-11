//! What the board itself knows of Linear's tickets. The Linear plugin asks Linear.

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;
use skbd_store::store::Record;

static TICKET_REF: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^linear:([A-Za-z][A-Za-z0-9]*-\d+)$").expect("a valid pattern"));

/// Whether a ref names a Linear ticket the way the store keys one.
pub(crate) fn is_ticket_ref(r: &str) -> bool {
    TICKET_REF.is_match(r)
}

/// A ticket's key, as Linear writes it.
pub(crate) fn ticket_key(r: &str) -> String {
    r.strip_prefix("linear:").unwrap_or(r).to_uppercase()
}

/// Unfinished items of one provider that the store holds and its sweep did not return.
///
/// A sweep asks only for what is unfinished and yours. An item that is
/// finished or handed to somebody else stops matching, and the stored copy
/// would say `In Review` forever, holding its task out of done.
pub fn strays_of<S: AsRef<str>>(records: &[Record], scanned: &[S], prefix: &str) -> Vec<String> {
    let seen: HashSet<String> = scanned.iter().map(|r| r.as_ref().to_lowercase()).collect();
    let mut out: Vec<String> = Vec::new();
    for r in records.iter().filter_map(|rec| rec.front.as_ref()).flat_map(|f| &f.refs) {
        if !r.r#ref.to_lowercase().starts_with(prefix) || seen.contains(&r.r#ref.to_lowercase()) {
            continue;
        }
        let finished = ["completed", "canceled", "duplicate"].contains(&r.state_type.as_deref().unwrap_or_default());
        if !finished && !out.contains(&r.r#ref) {
            out.push(r.r#ref.clone());
        }
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::{Value, json};
    use skbd_plugin_linear::{
        QUERY as LINEAR_QUERY, authorization, fold_tickets, only_related, parse as parse_linear,
        recheck_query as linear_recheck_query, task_query as linear_task_query,
    };
    use skbd_store::model::Ref;

    fn linear_strays<S: AsRef<str>>(records: &[Record], scanned: &[S]) -> Vec<String> {
        strays_of(records, scanned, "linear:")
    }
    use skbd_store::model::Front;

    pub(crate) fn lin_fixture() -> Value {
        json!({
            "data": {
                "viewer": {
                    "assignedIssues": {
                        "nodes": [
                            {
                                "identifier": "NXC-4730",
                                "title": "ticket title",
                                "url": "https://linear.app/nxdev/issue/NXC-4730/slug",
                                "state": { "name": "In Review", "type": "started" },
                                "attachments": {
                                    "nodes": [
                                        { "url": "https://github.com/nrwl/nx/pull/37730" },
                                        { "url": "https://nrwl.slack.com/archives/C123/p456" },
                                        null,
                                    ],
                                },
                            },
                            { "identifier": null },
                        ],
                    },
                },
            },
        })
    }

    fn edge(a: &str, b: &str) -> (String, String) {
        (a.to_string(), b.to_string())
    }

    fn keys(items: &[Ref]) -> Vec<&str> {
        items.iter().map(|i| i.r#ref.as_str()).collect()
    }

    #[test]
    fn parse_linear_reads_the_ticket_and_its_attachments() {
        let lin = parse_linear(&lin_fixture());
        assert_eq!(lin.items.len(), 1, "reads the ticket");
        assert_eq!(lin.items[0].r#ref, "linear:NXC-4730", "ref is the linear key");
        assert_eq!(lin.items[0].state.as_deref(), Some("In Review"), "state is the human name");
        assert_eq!(lin.items[0].state_type.as_deref(), Some("started"));
        assert_eq!(
            lin.edges,
            [edge("linear:NXC-4730", "github:nrwl/nx#37730")],
            "an attached pr becomes an edge, and a slack attachment does not"
        );
    }

    #[test]
    fn the_query_asks_for_every_field_the_parser_reads() {
        for field in ["assignedIssues", "identifier", "title", "url", "updatedAt", "state", "attachments"] {
            assert!(LINEAR_QUERY.contains(field), "{field}");
        }
        assert!(!LINEAR_QUERY.contains("recent:"), "the sweep no longer asks Linear for comment times");
        assert!(!LINEAR_QUERY.contains("comments("), "the sweep does not ask for comments");
        assert!(LINEAR_QUERY.contains("previousIdentifiers"), "the query asks for the old names");
    }

    #[test]
    fn an_empty_linear_response_yields_nothing() {
        assert_eq!(parse_linear(&json!({})), skbd_plugin_api::Scanned::default());
    }

    #[test]
    fn a_personal_key_goes_in_bare_and_an_oauth_token_as_a_bearer() {
        assert_eq!(authorization("lin_api_x"), "lin_api_x");
        assert_eq!(authorization("oauth"), "Bearer oauth");
    }

    fn rec(refs: Vec<Ref>) -> Record {
        Record { front: Some(Front { refs, ..Front::default() }), ..Record::default() }
    }

    fn ticket(r: &str, state_type: &str) -> Ref {
        Ref { state_type: Some(state_type.into()), ..Ref::new(r, "issue", None) }
    }

    fn linked(r: &str, url: &str) -> Ref {
        Ref::new(r, "pr", Some(url))
    }

    fn task_query() -> String {
        linear_task_query(&[
            Ref::new("linear:NXC-1", "issue", None),
            linked("github:o/r#7", "https://github.com/o/r/pull/7"),
            linked("github:o/r#8", "https://github.com/o/r/pull/9"),
            linked("github:o/r#9", "https://github.com/o/r/pull/9\") { x }"),
        ])
        .unwrap()
    }

    #[test]
    fn linear_tickets_that_left_the_sweep() {
        let stored = [
            rec(vec![
                ticket("linear:NXC-1", "started"),
                Ref { state: Some("open".into()), ..Ref::new("github:o/r#1", "pr", None) },
            ]),
            rec(vec![ticket("linear:NXC-2", "completed")]),
            rec(vec![ticket("linear:NXC-3", "started")]),
        ];
        assert_eq!(
            linear_strays(&stored, &["linear:nxc-3"]),
            ["linear:NXC-1"],
            "an unfinished ticket the sweep missed is rechecked"
        );
        let query = linear_recheck_query(&["linear:NXC-1", "linear:bad id\"", "github:o/r#1"]).unwrap();
        let named: Vec<&str> =
            Regex::new(r#"issue\(id: "[^"]*"\)"#).unwrap().find_iter(&query).map(|m| m.as_str()).collect();
        assert_eq!(named, ["issue(id: \"NXC-1\")"], "the query names only well-formed tickets");
        assert_eq!(linear_recheck_query(&["github:o/r#1"]), None, "and nothing to ask is no query");
        assert!(query.contains("assignee { isMe name }"), "the recheck asks who holds the ticket");
    }

    #[test]
    fn a_task_query_rereads_its_tickets_and_asks_who_attaches_its_links() {
        let query = task_query();
        assert!(query.contains("t0: issue(id: \"NXC-1\")"), "a task query rereads its tickets by name");
        let asked: Vec<&str> =
            Regex::new(r#"attachmentsForURL\(url: "[^"]*""#).unwrap().find_iter(&query).map(|m| m.as_str()).collect();
        assert_eq!(
            asked,
            ["attachmentsForURL(url: \"https://github.com/o/r/pull/7\""],
            "and asks who attaches its links, skipping a link that is not the ref"
        );
        assert!(query.contains("comments(last: 50)"), "a task query asks for the newest comments");
        assert_eq!(
            linear_task_query(&[Ref::new("github:o/r#1", "pr", None)]),
            None,
            "a task with nothing to ask Linear has no query"
        );
    }

    #[test]
    fn a_pr_the_github_integration_attached_is_the_tickets_work() {
        let at = |n: u32, extra: Value| {
            let mut a = json!({ "url": format!("https://github.com/o/r/pull/{n}") });
            a.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            a
        };
        let read = parse_linear(&json!({
            "data": {
                "t0": {
                    "identifier": "NXA-20",
                    "url": "https://linear.app/x/issue/NXA-20",
                    "attachments": {
                        "nodes": [
                            at(1, json!({ "sourceType": "github", "metadata": { "linkKind": "closes" } })),
                            at(2, json!({ "sourceType": "github", "metadata": { "linkKind": "contributes" } })),
                            at(3, json!({ "sourceType": "github", "metadata": { "linkKind": "links" } })),
                            at(4, json!({ "sourceType": "api", "metadata": {} })),
                            at(5, json!({})),
                        ],
                    },
                },
            },
        }));
        let to: Vec<&str> = read.edges.iter().map(|e| e.1.as_str()).collect();
        assert_eq!(to, ["github:o/r#1", "github:o/r#2", "github:o/r#3", "github:o/r#5"]);
        assert_eq!(
            read.items[0].extra["related"],
            json!(["github:o/r#4"]),
            "a link from anywhere else is kept as related"
        );
        let bare = parse_linear(
            &json!({ "data": { "t0": { "identifier": "NXA-21", "url": "https://linear.app/x/issue/NXA-21" } } }),
        );
        assert_eq!(
            bare.items[0].extra.get("related"),
            Some(&Value::Null),
            "a ticket with no citations says so, which clears an old list"
        );
    }

    #[test]
    fn comments_are_kept_oldest_first_under_who_wrote_them() {
        let read = parse_linear(&json!({
            "data": {
                "t0": {
                    "identifier": "NXA-9",
                    "url": "https://linear.app/x/issue/NXA-9",
                    "comments": {
                        "nodes": [
                            { "body": "second", "createdAt": "2026-11-02T00:00:00Z", "user": { "name": "Bo" } },
                            { "body": "first", "createdAt": "2026-11-01T00:00:00Z", "user": { "name": "Ada" } },
                            { "body": "  ", "createdAt": "2026-11-03T00:00:00Z" },
                        ],
                    },
                },
                "t1": { "identifier": "NXA-10", "url": "https://linear.app/x/issue/NXA-10", "comments": { "nodes": [] } },
                "t2": { "identifier": "NXA-11", "url": "https://linear.app/x/issue/NXA-11" },
            },
        }));
        assert_eq!(
            read.comments["linear:NXA-9"],
            "### Ada, 2026-11-01T00:00:00Z\n\nfirst\n\n### Bo, 2026-11-02T00:00:00Z\n\nsecond"
        );
        assert_eq!(read.comments["linear:NXA-10"], "", "a ticket read with no comments has an empty entry");
        assert!(!read.comments.contains_key("linear:NXA-11"), "a ticket whose comments were not asked for has none");
    }

    #[test]
    fn tickets_found_through_an_attachment_fold_in_beside_the_named_ones() {
        let folded = parse_linear(&json!({
            "data": fold_tickets(&json!({
                "t0": { "identifier": "NXC-1", "url": "https://linear.app/x/issue/NXC-1/a", "attachments": { "nodes": [{ "url": "https://github.com/o/r/pull/7" }] } },
                "a1": { "nodes": [{ "issue": { "identifier": "NXC-2", "url": "https://linear.app/x/issue/NXC-2/b", "assignee": { "isMe": false, "name": "Ann" } } }] },
                "a2": null,
            })),
        }));
        assert_eq!(keys(&folded.items), ["linear:NXC-1", "linear:NXC-2"]);
        assert_eq!(folded.edges, [edge("linear:NXC-1", "github:o/r#7")], "with the links they attach");
        assert_eq!(folded.items[1].handed_to.as_deref(), Some("Ann"), "and with who holds them");
    }

    #[test]
    fn a_recheck_answer_parses_like_a_sweep_and_keeps_text_apart() {
        let ticket = json!({ "identifier": "NXC-1", "title": "x", "url": "https://linear.app/a/issue/NXC-1/x", "state": { "name": "Done", "type": "completed" } });
        let answer = json!({ "data": { "t0": ticket, "t1": null } });
        let mut with_text = answer.clone();
        with_text["data"]["t0"]["description"] = json!("do the thing");
        let read = parse_linear(&with_text);
        assert_eq!(
            read.texts,
            std::collections::BTreeMap::from([("linear:NXC-1".to_string(), "do the thing".to_string())])
        );
        assert!(!read.items[0].extra.contains_key("description"), "and never lands on the item");
        let items = parse_linear(&answer).items;
        assert_eq!((items[0].r#ref.as_str(), items[0].state_type.as_deref()), ("linear:NXC-1", Some("completed")));
        assert_eq!(items.len(), 1);
    }

    #[test]
    fn linear_tickets_handed_to_somebody_else() {
        let owner = |assignee: Option<Value>| {
            let mut ticket = json!({ "identifier": "NXC-1", "title": "x", "url": "https://linear.app/a/issue/NXC-1/x", "state": { "name": "Todo", "type": "unstarted" } });
            if let Some(assignee) = assignee {
                ticket["assignee"] = assignee;
            }
            parse_linear(&json!({ "data": { "t0": ticket } })).items[0].handed_to.clone()
        };
        assert_eq!(
            owner(Some(json!({ "isMe": false, "name": "Sam" }))).as_deref(),
            Some("Sam"),
            "a new assignee is recorded"
        );
        assert_eq!(owner(Some(Value::Null)).as_deref(), Some("nobody"), "and so is nobody");
        assert_eq!(owner(Some(json!({ "isMe": true, "name": "Me" }))), None, "your own ticket carries no owner");
        assert_eq!(owner(None), None, "a sweep that did not ask is not read as unassigned");
    }

    #[test]
    fn a_ticket_that_moved_teams_says_what_it_used_to_be_called() {
        let moved = parse_linear(&json!({
            "data": { "viewer": { "assignedIssues": { "nodes": [{ "identifier": "NXC-5495", "previousIdentifiers": ["CLOUD-6718"], "title": "t", "url": "https://linear.app/x/issue/NXC-5495/t", "state": { "name": "Todo", "type": "unstarted" } }] } } },
        }))
        .items;
        assert_eq!(moved[0].extra["was"], json!(["linear:CLOUD-6718"]));
    }

    #[test]
    fn an_attachment_from_the_github_integration_is_work_and_any_other_is_a_citation() {
        assert!(!only_related(&json!({ "sourceType": "github" })));
        assert!(!only_related(&json!({ "sourceType": "githubPr" })));
        assert!(only_related(&json!({ "sourceType": "api" })));
        assert!(!only_related(&json!({ "sourceType": "" })));
        assert!(!only_related(&json!({})));
    }
}
