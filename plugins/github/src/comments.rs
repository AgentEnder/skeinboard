//! What other people said on GitHub's issues and pull requests.

use anyhow::Result;
use serde_json::{Value, json};
use skbd_plugin_api::item::Extra;
use skbd_plugin_api::{FeedbackItem, Heard, Ref};

use crate::gh::{Gh, parse_answer};
use crate::github::GH_REF;

const COMMENT_FIELDS: &str = "url createdAt body author { login __typename }";

fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

fn written(v: &Value) -> Option<&str> {
    v.as_str().filter(|body| !body.trim().is_empty())
}

/// The most of a body that is kept. A review's body holds every line comment
/// it made, so this is room for a long review.
const MOST_BODY: usize = 24_000;

/// A body, cut at the end of a line and marked when it is over the most kept.
fn clipped(body: &str) -> String {
    if body.chars().count() <= MOST_BODY {
        return body.to_string();
    }
    let kept: String = body.chars().take(MOST_BODY).collect();
    let whole = kept.rfind('\n').map_or(kept.as_str(), |end| &kept[..end]);
    format!("{whole}\n… (the rest is on GitHub)")
}

fn item(kind: &str, author: &str, at: &Value, url: &Value, body: &str) -> FeedbackItem {
    let mut extra = Extra::new();
    extra.insert("kind".into(), json!(kind));
    extra.insert("url".into(), url.clone());
    extra.insert("body".into(), json!(clipped(body)));
    FeedbackItem { r#ref: None, author: Some(author.to_string()), at: at.as_str().map(str::to_string), extra }
}

/// A query for what was said on a batch of GitHub PRs and issues. A reply in a
/// review thread arrives as a review of its own, so reviews cover the threads.
pub fn feedback_query(refs: &[Ref]) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    for r in refs {
        let Some(m) = GH_REF.captures(&r.r#ref) else { continue };
        let number = &m[3];
        let said = if r.kind == "pr" {
            format!(
                "pullRequest(number: {number}) {{
      comments(last: 30) {{ nodes {{ {COMMENT_FIELDS} }} }}
      reviews(last: 30) {{ nodes {{ url submittedAt state body author {{ login __typename }}
        comments(first: 20) {{ nodes {{ path body }} }} }} }}
    }}"
            )
        } else {
            format!("issue(number: {number}) {{ comments(last: 30) {{ nodes {{ {COMMENT_FIELDS} }} }} }}")
        };
        parts.push(format!("  f{}: repository(owner: \"{}\", name: \"{}\") {{ {said} }}", parts.len(), &m[1], &m[2]));
    }
    (!parts.is_empty()).then(|| format!("query {{\n  viewer {{ login }}\n{}\n}}", parts.join("\n")))
}

/// What other people said on one PR or issue. Your own comments are left out.
/// So is a bot's comment, which is a deploy preview or a CI report. A bot's
/// review stays, because a review bot writes critiques.
pub fn github_feedback(node: &Value, viewer: Option<&str>) -> Vec<FeedbackItem> {
    let me = |author: &Value| {
        viewer.is_some_and(|me| {
            !me.is_empty() && author["login"].as_str().is_some_and(|by| by.to_lowercase() == me.to_lowercase())
        })
    };
    let by = |author: &Value| author["login"].as_str().unwrap_or("somebody").to_string();
    let mut items = Vec::new();
    for c in list(&node["comments"]["nodes"]) {
        let Some(body) = written(&c["body"]) else { continue };
        if me(&c["author"]) || c["author"]["__typename"].as_str() == Some("Bot") {
            continue;
        }
        items.push(item("comment", &by(&c["author"]), &c["createdAt"], &c["url"], body));
    }
    for r in list(&node["reviews"]["nodes"]) {
        if r["submittedAt"].as_str().is_none_or(str::is_empty) || me(&r["author"]) {
            continue;
        }
        let inline = list(&r["comments"]["nodes"]).iter().filter_map(|c| {
            let body = written(&c["body"])?;
            Some(format!("{}\n{}", c["path"].as_str().unwrap_or("undefined"), body.trim()))
        });
        let own = r["body"].as_str().map(str::trim).filter(|b| !b.is_empty()).map(str::to_string);
        let body = own.into_iter().chain(inline).collect::<Vec<_>>().join("\n\n");
        let state = r["state"].as_str().unwrap_or_default();
        // An approval with nothing written asks for nothing.
        if body.is_empty() && state != "CHANGES_REQUESTED" {
            continue;
        }
        let kind = match state {
            "CHANGES_REQUESTED" => "changes requested",
            "APPROVED" => "approval",
            _ => "review",
        };
        let body = if body.is_empty() { "Changes requested, with nothing written." } else { &body };
        items.push(item(kind, &by(&r["author"]), &r["submittedAt"], &r["url"], body));
    }
    items
}

/// What was said on some GitHub issues and pull requests.
pub fn hear_github(gh: &mut Gh, items: &[Ref]) -> Result<Heard> {
    let mut heard = Heard::default();
    let Some(first) = items.first() else { return Ok(heard) };
    let step = format!("read of comments ({} ref(s) from {})", items.len(), first.r#ref);
    let Some(query) = feedback_query(items) else { return Ok(heard) };
    // One ref that is gone makes `gh` exit non-zero while still printing the rest.
    let res = gh.partial("read of comments", &query)?;
    let answer = parse_answer(&step, &res)?;
    let viewer = answer["data"]["viewer"]["login"].as_str();
    for (n, item) in items.iter().enumerate() {
        let node = &answer["data"][format!("f{n}")];
        let said = if node["pullRequest"].is_null() { &node["issue"] } else { &node["pullRequest"] };
        if !said.is_null() {
            heard.said.insert(item.r#ref.clone(), github_feedback(said, viewer));
        }
    }
    Ok(heard)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(items: &[FeedbackItem]) -> Vec<(String, String, String)> {
        items
            .iter()
            .map(|i| {
                let field = |key: &str| i.extra[key].as_str().unwrap_or_default().to_string();
                (field("kind"), i.author.clone().unwrap_or_default(), field("body"))
            })
            .collect()
    }

    #[test]
    fn other_peoples_comments_and_reviews_are_kept_yours_a_bots_comment_and_a_bare_approval_are_not() {
        let read = github_feedback(
            &json!({
                "comments": {
                    "nodes": [
                        { "url": "u1", "createdAt": "2026-11-01T00:00:00Z", "body": "please rename this", "author": { "login": "ada", "__typename": "User" } },
                        { "url": "u2", "createdAt": "2026-11-02T00:00:00Z", "body": "my own reply", "author": { "login": "Me", "__typename": "User" } },
                        { "url": "u3", "createdAt": "2026-11-03T00:00:00Z", "body": "deploy preview ready", "author": { "login": "netlify", "__typename": "Bot" } },
                    ],
                },
                "reviews": {
                    "nodes": [
                        { "url": "r1", "submittedAt": "2026-11-04T00:00:00Z", "state": "APPROVED", "body": "", "author": { "login": "bo" }, "comments": { "nodes": [] } },
                        { "url": "r2", "submittedAt": "2026-11-05T00:00:00Z", "state": "COMMENTED", "body": "", "author": { "login": "copilot", "__typename": "Bot" }, "comments": { "nodes": [{ "path": "a.ts", "body": "off by one" }] } },
                        { "url": "r3", "submittedAt": "2026-11-06T00:00:00Z", "state": "CHANGES_REQUESTED", "body": "", "author": { "login": "bo" }, "comments": { "nodes": [] } },
                        { "url": "r4", "submittedAt": null, "state": "PENDING", "body": "draft", "author": { "login": "bo" } },
                    ],
                },
            }),
            Some("me"),
        );
        let row = |kind: &str, author: &str, body: &str| (kind.to_string(), author.to_string(), body.to_string());
        assert_eq!(
            shown(&read),
            [
                row("comment", "ada", "please rename this"),
                row("review", "copilot", "a.ts\noff by one"),
                row("changes requested", "bo", "Changes requested, with nothing written."),
            ]
        );
        assert_eq!(read[0].at.as_deref(), Some("2026-11-01T00:00:00Z"));
        assert_eq!(read[0].extra["url"], "u1");
    }

    #[test]
    fn the_comments_query_reads_a_pr_as_a_pr_and_an_issue_as_an_issue() {
        let asked = feedback_query(&[
            Ref::new("github:o/r#1", "pr", None),
            Ref::new("github:o/r#2", "issue", None),
            Ref::new("linear:NXA-1", "issue", None),
        ])
        .unwrap();
        assert!(regex::Regex::new(r"f0: .*pullRequest\(number: 1\)").unwrap().is_match(&asked));
        assert!(regex::Regex::new(r"f1: .*issue\(number: 2\)").unwrap().is_match(&asked));
        assert!(!asked.contains("NXA"));
        assert_eq!(feedback_query(&[Ref::new("linear:NXA-1", "issue", None)]), None);
    }

    #[test]
    fn a_long_review_is_kept_whole_and_a_longer_one_is_cut_at_a_line_end() {
        let body_of = |body: String| {
            let node =
                json!({ "comments": { "nodes": [{ "body": body, "createdAt": "x", "author": { "login": "ada" } }] } });
            github_feedback(&node, None)[0].extra["body"].as_str().unwrap().to_string()
        };
        let long = "é".repeat(5000);
        assert_eq!(body_of(long.clone()), long, "a review of a few findings is kept whole");

        let line = format!("{}\n", "é".repeat(999));
        let kept = body_of(line.repeat(30));
        assert!(kept.ends_with("\n… (the rest is on GitHub)"), "what is cut is marked");
        let lines: Vec<&str> = kept.lines().collect();
        assert_eq!(lines.len(), 25);
        assert!(lines[..24].iter().all(|line| line.chars().count() == 999), "no line is cut part way");
    }
}
