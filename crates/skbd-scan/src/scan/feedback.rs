//! What other people said on the refs a task holds.

use std::collections::HashMap;

use anyhow::Result;
use serde_json::{Value, json};

use skbd_plugin_api::{Heard, Provider};

use super::Env;
use super::gh::{Gh, first_line, parse_answer};
use super::github::GH_REF;
use super::linear::{LinearToken, comments_text, is_ticket_ref, linear_token, ticket_key};
use super::providers::{Github, Linear};
use skbd_store::model::{Extra, Front, Ref};
use skbd_store::store::{FeedbackItem, feedback_sources};

const COMMENT_FIELDS: &str = "url createdAt body author { login __typename }";

fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

fn written(v: &Value) -> Option<&str> {
    v.as_str().filter(|body| !body.trim().is_empty())
}

/// The first 4000 characters of a body.
fn clipped(body: &str) -> String {
    body.chars().take(4000).collect()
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

/// What other people said on one Linear ticket.
pub fn linear_feedback(nodes: &[Value]) -> Vec<FeedbackItem> {
    nodes
        .iter()
        .filter_map(|c| {
            let body = written(&c["body"])?;
            let dated = c["createdAt"].as_str().is_some_and(|at| !at.is_empty());
            if !dated || c["user"]["isMe"].as_bool() == Some(true) {
                return None;
            }
            let author = c["user"]["name"].as_str().unwrap_or("an integration");
            Some(item("comment", author, &c["createdAt"], &c["url"], body))
        })
        .collect()
}

/// A ref whose feedback is read again, and the `updatedAt` it is read at.
struct Wanted {
    r: Ref,
    stamp: Option<String>,
}

/// Save what was said on the refs that can hold feedback for these tasks.
///
/// A ref is read again only when its `updatedAt` moved since it was last read,
/// so a quiet board costs no extra call. `fresh` maps a ref to the `updatedAt`
/// this scan saw, which the stored record does not always carry. A failure
/// comes back as a note. It leaves the last answer in place and costs the scan
/// nothing else.
pub fn refresh_feedback(
    env: &Env,
    gh: &mut Gh,
    fronts: &[&Front],
    fresh: &HashMap<String, Option<String>>,
    no_linear: bool,
) -> Vec<String> {
    let mut want: Vec<(String, Wanted)> = Vec::new();
    for front in fronts {
        for r in feedback_sources(front) {
            let key = r.r#ref.to_lowercase();
            let stamp = fresh.get(&key).cloned().flatten().or_else(|| r.updated_at.clone());
            if env.store.read_feedback(&r.r#ref).is_some_and(|had| had.stamp == stamp) {
                continue;
            }
            let wanted = Wanted { r: r.clone(), stamp };
            match want.iter_mut().find(|(had, _)| *had == key) {
                Some((_, had)) => *had = wanted,
                None => want.push((key, wanted)),
            }
        }
    }

    let mut notes = Vec::new();
    let github: Vec<&Wanted> = want.iter().map(|(_, w)| w).filter(|w| w.r.is_github()).collect();
    let items = |batch: &[&Wanted]| batch.iter().map(|w| w.r.clone()).collect::<Vec<Ref>>();
    for batch in github.chunks(20) {
        let heard = Github::on(gh).heard(&items(batch)).and_then(|heard| keep(env, batch, heard, &mut notes));
        if let Err(err) = heard {
            notes.push(format!("comments not read: {}", first_line(&err.to_string())));
        }
    }

    let tickets: Vec<&Wanted> = want.iter().map(|(_, w)| w).filter(|w| is_ticket_ref(&w.r.r#ref)).collect();
    let token = if no_linear { LinearToken::Absent } else { linear_token(env.linear_token.as_deref()) };
    let LinearToken::Present(token) = token else { return notes };
    let mut linear = Linear { env, token: &token };
    for batch in tickets.chunks(25) {
        let heard = linear.heard(&items(batch)).and_then(|heard| keep(env, batch, heard, &mut notes));
        if let Err(err) = heard {
            notes.push(format!("linear comments not read: {err}"));
        }
    }
    notes
}

/// Keep what a provider heard, each item under the stamp it was asked at.
fn keep(env: &Env, batch: &[&Wanted], heard: Heard, notes: &mut Vec<String>) -> Result<()> {
    notes.extend(heard.notes);
    for w in batch {
        if let Some(said) = heard.said.get(&w.r.r#ref) {
            env.store.write_feedback(&w.r.r#ref, w.stamp.as_deref(), said)?;
        }
        if let Some(text) = heard.texts.get(&w.r.r#ref) {
            env.store.write_ticket_comments(&ticket_key(&w.r.r#ref), text)?;
        }
    }
    Ok(())
}

/// What was said on some GitHub issues and pull requests.
pub(crate) fn hear_github(gh: &mut Gh, items: &[Ref]) -> Result<Heard> {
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

/// What was said on some Linear tickets.
pub(crate) fn hear_linear(env: &Env, token: &str, items: &[Ref]) -> Result<Heard> {
    let mut heard = Heard::default();
    let parts: Vec<String> = items
        .iter()
        .enumerate()
        .map(|(n, item)| {
            format!(
                "  t{n}: issue(id: \"{}\") {{ comments(last: 50) {{ nodes {{ url body createdAt user {{ name isMe }} }} }} }}",
                ticket_key(&item.r#ref)
            )
        })
        .collect();
    let json = (env.linear)(token, &format!("query {{\n{}\n}}", parts.join("\n")), &json!({}))?;
    if let Some(first) = list(&json["errors"]).first() {
        heard.notes.push(format!("linear comments not read: {}", first["message"].as_str().unwrap_or("undefined")));
    }
    for (n, item) in items.iter().enumerate() {
        let Some(nodes) = json["data"][format!("t{n}")]["comments"]["nodes"].as_array() else { continue };
        heard.said.insert(item.r#ref.clone(), linear_feedback(nodes));
        heard.texts.insert(item.r#ref.clone(), comments_text(nodes));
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
    fn a_ticket_keeps_what_others_wrote() {
        let read = linear_feedback(&[
            json!({ "body": "mine", "createdAt": "2026-11-01T00:00:00Z", "user": { "isMe": true } }),
            json!({ "body": "the cache key is wrong", "createdAt": "2026-11-02T00:00:00Z", "url": "l1", "user": { "name": "Ada", "isMe": false } }),
        ]);
        assert_eq!(read.len(), 1);
        assert_eq!(read[0].author.as_deref(), Some("Ada"));
        assert_eq!(read[0].extra["url"], "l1");
        assert_eq!(read[0].extra["body"], "the cache key is wrong");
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
    fn a_long_body_is_cut_at_four_thousand_characters() {
        let node = json!({ "comments": { "nodes": [{ "body": "é".repeat(5000), "createdAt": "x", "author": { "login": "ada" } }] } });
        assert_eq!(github_feedback(&node, None)[0].extra["body"].as_str().unwrap().chars().count(), 4000);
    }
}
