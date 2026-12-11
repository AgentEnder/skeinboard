//! Reading what Linear answered.

use serde_json::{Map, Value, json};
use skbd_plugin_api::item::Extra;
use skbd_plugin_api::{FeedbackItem, Ref, Scanned};

fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

fn text(v: &Value) -> Option<String> {
    v.as_str().map(str::to_string)
}

fn word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The text after the first `marker` in a URL, whatever case the marker is in.
fn after<'a>(url: &'a str, marker: &str) -> Option<&'a str> {
    url.to_ascii_lowercase().find(marker).map(|at| &url[at + marker.len()..])
}

/// The ref a GitHub or Linear URL addresses, with its kind. `/pull/` is the
/// only thing that tells a PR from an issue.
pub fn ref_of_url(url: &str) -> Option<Ref> {
    if let Some(rest) = after(url, "linear.app/") {
        let mut parts = rest.split('/');
        let workspace = parts.next()?;
        let named = !workspace.is_empty() && workspace.chars().all(|c| word(c) || c == '-');
        if named && parts.next()?.eq_ignore_ascii_case("issue") {
            let key = parts.next()?;
            let (team, tail) = key.split_once('-')?;
            let team_ok =
                team.starts_with(|c: char| c.is_ascii_alphabetic()) && team.chars().all(|c| c.is_ascii_alphanumeric());
            let number: String = tail.chars().take_while(char::is_ascii_digit).collect();
            if team_ok && !number.is_empty() {
                return Some(Ref::new(format!("linear:{}-{number}", team.to_uppercase()), "issue", Some(url)));
            }
        }
    }
    let rest = after(url, "github.com/")?;
    let mut parts = rest.split('/');
    let (owner, repo, segment, tail) = (parts.next()?, parts.next()?, parts.next()?.to_lowercase(), parts.next()?);
    let named = |s: &str| !s.is_empty() && s.chars().all(|c| word(c) || c == '.' || c == '-');
    let number: String = tail.chars().take_while(char::is_ascii_digit).collect();
    if !named(owner) || !named(repo) || number.is_empty() {
        return None;
    }
    let kind = match segment.as_str() {
        "pull" => "pr",
        "issues" => "issue",
        _ => return None,
    };
    Some(Ref::new(format!("github:{owner}/{repo}#{number}"), kind, Some(url)))
}

/// Whether a Linear attachment only cites a GitHub link.
///
/// A PR that Linear's GitHub integration attached is the ticket's work,
/// whatever kind of link it recorded. Your own PR for a ticket is often linked
/// without a closing keyword. A link that came from anywhere else is a
/// reference. An attachment that does not say where it came from counts as
/// work.
pub fn only_related(attachment: &Value) -> bool {
    attachment["sourceType"]
        .as_str()
        .is_some_and(|source| !source.is_empty() && !source.to_ascii_lowercase().starts_with("github"))
}

/// A ticket's comments as text, oldest first, each under who wrote it and when.
pub fn comments_text(nodes: &[Value]) -> String {
    let mut said: Vec<(&str, &Value)> =
        nodes.iter().filter_map(|c| Some((c["body"].as_str().filter(|b| !b.trim().is_empty())?, c))).collect();
    said.sort_by_key(|(_, c)| c["createdAt"].as_str().unwrap_or("undefined").to_string());
    said.iter()
        .map(|(body, c)| {
            let who = c["user"]["name"].as_str().unwrap_or("somebody");
            let when = c["createdAt"].as_str().unwrap_or("undated");
            format!("### {who}, {when}\n\n{}", body.trim())
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// What other people said on one ticket.
pub fn feedback(nodes: &[Value]) -> Vec<FeedbackItem> {
    nodes
        .iter()
        .filter_map(|c| {
            let body = c["body"].as_str().filter(|body| !body.trim().is_empty())?;
            let dated = c["createdAt"].as_str().is_some_and(|at| !at.is_empty());
            if !dated || c["user"]["isMe"].as_bool() == Some(true) {
                return None;
            }
            let mut extra = Extra::new();
            extra.insert("kind".into(), json!("comment"));
            extra.insert("url".into(), c["url"].clone());
            extra.insert("body".into(), json!(body.chars().take(24_000).collect::<String>()));
            let author = c["user"]["name"].as_str().unwrap_or("an integration");
            Some(FeedbackItem { r#ref: None, author: Some(author.to_string()), at: text(&c["createdAt"]), extra })
        })
        .collect()
}

/// Turn a Linear GraphQL response into items and the links between them.
pub fn parse(json: &Value) -> Scanned {
    let mut out = Scanned::default();
    let data = &json["data"];
    // A recheck answers with one aliased ticket for each key instead of a list.
    let nodes: Vec<&Value> = match data["viewer"]["assignedIssues"]["nodes"].as_array() {
        Some(nodes) => nodes.iter().collect(),
        None => data.as_object().map(|keyed| keyed.values().collect()).unwrap_or_default(),
    };
    for n in nodes {
        let Some(identifier) = n["identifier"].as_str().filter(|id| !id.is_empty()) else { continue };
        let key = identifier.to_uppercase();
        let url = n["url"].as_str();
        let mut item = url.and_then(ref_of_url).unwrap_or_else(|| Ref::new(format!("linear:{key}"), "issue", url));
        item.title = text(&n["title"]);
        item.state = Some(n["state"]["name"].as_str().unwrap_or("unknown").to_string());
        item.state_type = text(&n["state"]["type"]);
        item.updated_at = text(&n["updatedAt"]);
        item.created_at = text(&n["createdAt"]).filter(|at| !at.is_empty());
        // Linear's scale: 1 urgent, 2 high, 3 medium, 4 low, 0 not set.
        item.priority = n["priority"].as_i64().filter(|p| *p != 0);
        item.project = text(&n["project"]["name"]).filter(|p| !p.is_empty());
        item.labels = list(&n["labels"]["nodes"]).iter().filter_map(|l| text(&l["name"])).collect();
        // Only a recheck can answer with a ticket that is no longer yours.
        let unassigned = n.get("assignee").is_some_and(Value::is_null);
        if unassigned || n["assignee"]["isMe"].as_bool() == Some(false) {
            item.handed_to = Some(n["assignee"]["name"].as_str().unwrap_or("nobody").to_string());
        }
        // A ticket moved to another team keeps the names it had before.
        let was: Vec<Value> = list(&n["previousIdentifiers"])
            .iter()
            .map(|id| {
                json!(format!("linear:{}", id.as_str().map_or_else(|| id.to_string(), str::to_string).to_uppercase()))
            })
            .collect();
        if !was.is_empty() {
            item.extra.insert("was".into(), Value::Array(was));
        }
        if let Some(description) = n["description"].as_str().filter(|d| !d.trim().is_empty()) {
            out.texts.insert(item.r#ref.clone(), description.to_string());
        }
        // Only a one-task query asks for comments, and a ticket it read has
        // an entry even when nobody has commented.
        if n["comments"].is_object() {
            out.comments.insert(item.r#ref.clone(), comments_text(list(&n["comments"]["nodes"])));
        }
        let mut related: Vec<Value> = Vec::new();
        for a in list(&n["attachments"]["nodes"]) {
            // An attachment can be a Slack thread or a doc. Only a ref is an edge.
            let Some(linked) = a["url"].as_str().and_then(ref_of_url) else { continue };
            // A link the ticket only cites does not make that PR part of its work.
            if only_related(a) {
                related.push(json!(linked.r#ref));
            } else {
                out.edges.push((item.r#ref.clone(), linked.r#ref));
            }
        }
        // Set either way, so a link that stops being a citation is dropped from the record.
        item.extra.insert("related".into(), if related.is_empty() { Value::Null } else { Value::Array(related) });
        out.items.push(item);
    }
    out
}

/// Fold a task query's answer into one aliased ticket for each key, as a recheck answers.
pub fn fold_tickets(data: &Value) -> Value {
    let mut out = Map::new();
    for (key, value) in data.as_object().into_iter().flatten() {
        if value["identifier"].as_str().is_some_and(|id| !id.is_empty()) {
            out.insert(key.clone(), value.clone());
        }
        for (i, n) in list(&value["nodes"]).iter().enumerate() {
            if n["issue"]["identifier"].as_str().is_some_and(|id| !id.is_empty()) {
                out.insert(format!("{key}_{i}"), n["issue"].clone());
            }
        }
    }
    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_ticket_keeps_what_others_wrote() {
        let read = feedback(&[
            json!({ "body": "mine", "createdAt": "2026-11-01T00:00:00Z", "user": { "isMe": true } }),
            json!({ "body": "the cache key is wrong", "createdAt": "2026-11-02T00:00:00Z", "url": "l1", "user": { "name": "Ada", "isMe": false } }),
        ]);
        assert_eq!(read.len(), 1);
        assert_eq!(read[0].author.as_deref(), Some("Ada"));
        assert_eq!(read[0].extra["url"], "l1");
        assert_eq!(read[0].extra["body"], "the cache key is wrong");
    }
}
