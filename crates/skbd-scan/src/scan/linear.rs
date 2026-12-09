//! What Linear says is yours, read from its GraphQL API.

use std::collections::{BTreeMap, HashSet};
use std::sync::LazyLock;

use anyhow::{Result, anyhow, bail};
use regex::Regex;
use serde_json::{Map, Value, json};

use super::Env;
use skbd_store::model::Ref;
use skbd_store::refs::ref_of_url;
use skbd_store::store::Record;

const SECRET_REF: &str = "secret://";
const ENDPOINT: &str = "https://api.linear.app/graphql";

static TICKET_REF: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^linear:([A-Za-z][A-Za-z0-9]*-\d+)$").expect("a valid pattern"));
static PLAIN_URL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[\w.:/-]+$").expect("a valid pattern"));
static FROM_GITHUB: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^github").expect("a valid pattern"));

/// Whether a ref names a Linear ticket the way a query can take it.
pub(crate) fn is_ticket_ref(r: &str) -> bool {
    TICKET_REF.is_match(r)
}

/// A ticket's key, as Linear writes it.
pub(crate) fn ticket_key(r: &str) -> String {
    r.strip_prefix("linear:").unwrap_or(r).to_uppercase()
}

fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

fn text(v: &Value) -> Option<String> {
    v.as_str().map(str::to_string)
}

/// Why Linear might be unreachable, without failing to find out.
///
/// `Absent` and `Unresolved` are not interchangeable. Absent means no credential
/// was ever configured, and a GitHub-only board is a defensible answer.
/// Unresolved means one was configured and the wrap did not resolve it, which
/// is a broken `secreq` setup and must keep surfacing.
#[derive(Clone, PartialEq)]
pub enum LinearToken {
    Absent,
    Unresolved,
    Present(String),
}

impl LinearToken {
    /// `absent`, `unresolved` or `present`.
    pub fn state(&self) -> &'static str {
        match self {
            LinearToken::Absent => "absent",
            LinearToken::Unresolved => "unresolved",
            LinearToken::Present(_) => "present",
        }
    }
}

/// The token never shows in a debug line.
impl std::fmt::Debug for LinearToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.state())
    }
}

/// What the value of `LINEAR_TOKEN` amounts to.
pub fn linear_token(value: Option<&str>) -> LinearToken {
    match value {
        None | Some("") => LinearToken::Absent,
        Some(value) if value.starts_with(SECRET_REF) => LinearToken::Unresolved,
        Some(value) => LinearToken::Present(value.to_string()),
    }
}

/// What a scan says when the token was configured and never resolved.
pub(crate) const UNRESOLVED: &str = "LINEAR_TOKEN is an unresolved secret:// ref — run this under `secreq wrap`";

/// Open tickets assigned to me, with the links Linear itself recorded.
///
/// Attachments are where a GitHub PR or issue linked to a ticket shows up, and
/// they are the only source of Linear edges.
pub const LINEAR_QUERY: &str = r#"
query ($n: Int!) {
  viewer {
    assignedIssues(
      first: $n
      orderBy: updatedAt
      filter: { state: { type: { nin: ["completed", "canceled", "duplicate"] } } }
    ) {
      nodes { ...Ticket }
    }
  }
}
fragment Ticket on Issue {
  identifier
  previousIdentifiers
  title
  description
  url
  createdAt
  updatedAt
  state { name type }
  assignee { isMe name }
  priority
  project { name }
  labels(first: 10) { nodes { name } }
  attachments(first: 20) { nodes { url sourceType metadata } }
}"#;

fn ticket_fragment() -> &'static str {
    &LINEAR_QUERY[LINEAR_QUERY.find("fragment Ticket").unwrap_or(0)..]
}

/// Whether a Linear attachment only cites a GitHub link.
///
/// A PR that Linear's GitHub integration attached is the ticket's work,
/// whatever kind of link it recorded. Your own PR for a ticket is often linked
/// without a closing keyword. A link that came from anywhere else is a
/// reference. An attachment that does not say where it came from counts as
/// work.
pub fn only_related(attachment: &Value) -> bool {
    attachment["sourceType"].as_str().is_some_and(|source| !source.is_empty() && !FROM_GITHUB.is_match(source))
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

/// What one Linear answer holds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LinearScan {
    pub items: Vec<Ref>,
    pub edges: Vec<(String, String)>,
    /// A ticket's text by its key. It is kept out of the item, which becomes frontmatter.
    pub texts: BTreeMap<String, String>,
    /// A ticket's comments by its key. Only a one-task query asks for them, and
    /// a ticket it read has an entry here even when nobody has commented.
    pub comments: BTreeMap<String, String>,
}

/// Turn a Linear GraphQL response into items and correlation edges.
pub fn parse_linear(json: &Value) -> LinearScan {
    let mut out = LinearScan::default();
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
            out.texts.insert(key.clone(), description.to_string());
        }
        if n["comments"].is_object() {
            out.comments.insert(key.clone(), comments_text(list(&n["comments"]["nodes"])));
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

/// A Linear query for one task. It asks for the task's tickets by name, and for
/// whichever tickets carry one of its GitHub links as an attachment.
pub fn linear_task_query(refs: &[Ref]) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    for r in refs {
        if let Some(ticket) = TICKET_REF.captures(&r.r#ref) {
            parts.push(format!("  t{}: issue(id: \"{}\") {{ ...Ticket }}", parts.len(), ticket[1].to_uppercase()));
        }
        // The link is written into the query, so it has to read back as this ref.
        let url = r.url.as_deref().unwrap_or_default();
        let linked =
            r.is_github() && PLAIN_URL.is_match(url) && ref_of_url(url).is_some_and(|read| read.r#ref == r.r#ref);
        if linked {
            parts.push(format!(
                "  a{}: attachmentsForURL(url: \"{url}\", first: 10) {{ nodes {{ issue {{ ...Ticket }} }} }}",
                parts.len()
            ));
        }
    }
    if parts.is_empty() {
        return None;
    }
    // Comments are asked for here and not in the sweep, which reads too many
    // tickets at once to afford them.
    let fragment = ticket_fragment().replacen(
        "  attachments(first: 20)",
        "  comments(last: 50) { nodes { body createdAt user { name isMe } } }\n  attachments(first: 20)",
        1,
    );
    Some(format!("query {{\n{}\n}}\n{fragment}", parts.join("\n")))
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

/// Unfinished Linear tickets the store holds that the sweep did not return.
///
/// The sweep asks only for unfinished tickets assigned to you. A ticket that is
/// completed, canceled or handed to somebody else stops matching, and the
/// stored copy would say `In Review` forever, holding its task out of done.
pub fn linear_strays<S: AsRef<str>>(records: &[Record], scanned: &[S]) -> Vec<String> {
    let seen: HashSet<String> = scanned.iter().map(|r| r.as_ref().to_lowercase()).collect();
    let mut out: Vec<String> = Vec::new();
    for r in records.iter().filter_map(|rec| rec.front.as_ref()).flat_map(|f| &f.refs) {
        if !r.is_linear() || seen.contains(&r.r#ref.to_lowercase()) {
            continue;
        }
        let finished = ["completed", "canceled", "duplicate"].contains(&r.state_type.as_deref().unwrap_or_default());
        if !finished && !out.contains(&r.r#ref) {
            out.push(r.r#ref.clone());
        }
    }
    out
}

/// A query for the named Linear tickets, or `None` when none is well formed.
pub fn linear_recheck_query<S: AsRef<str>>(refs: &[S]) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    for r in refs {
        if let Some(m) = TICKET_REF.captures(r.as_ref()) {
            parts.push(format!("  t{}: issue(id: \"{}\") {{ ...Ticket }}", parts.len(), m[1].to_uppercase()));
        }
    }
    if parts.is_empty() {
        return None;
    }
    Some(format!("query {{\n{}\n}}\n{}", parts.join("\n"), ticket_fragment()))
}

/// The `authorization` header for a token. A personal API key goes in bare,
/// and an OAuth access token needs `Bearer`.
pub fn authorization(token: &str) -> String {
    if token.starts_with("lin_api_") { token.to_string() } else { format!("Bearer {token}") }
}

/// One GraphQL call to Linear. The token travels only in the request's header.
pub fn linear_graphql(token: &str, query: &str, variables: &Value) -> Result<Value> {
    linear_graphql_at(ENDPOINT, token, query, variables)
}

/// `linear_graphql` against the given endpoint.
pub fn linear_graphql_at(endpoint: &str, token: &str, query: &str, variables: &Value) -> Result<Value> {
    let body = json!({ "query": query, "variables": variables }).to_string();
    let sent = ureq::post(endpoint)
        .header("content-type", "application/json")
        .header("authorization", authorization(token))
        .send(body);
    let mut res = match sent {
        Ok(res) => res,
        Err(ureq::Error::StatusCode(status)) => bail!("linear HTTP {status}"),
        Err(err) => bail!("linear request failed: {err}"),
    };
    let status = res.status().as_u16();
    let text =
        res.body_mut().read_to_string().map_err(|err| anyhow!("linear HTTP {status} could not be read: {err}"))?;
    serde_json::from_str(&text)
        .map_err(|_| anyhow!("linear HTTP {status} answered {} char(s) that are not JSON", text.chars().count()))
}

fn first_error(json: &Value) -> Option<&str> {
    list(&json["errors"]).first().map(|err| err["message"].as_str().unwrap_or("undefined"))
}

/// The sweep asks for every unfinished ticket assigned to you.
pub fn scan_linear(env: &Env, token: &str) -> Result<LinearScan> {
    let json = (env.linear)(token, LINEAR_QUERY, &json!({ "n": env.linear_limit }))?;
    if let Some(message) = first_error(&json) {
        bail!("linear: {message}");
    }
    Ok(parse_linear(&json))
}

/// What a recheck found, and how many lookups Linear could not answer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rechecked {
    pub found: LinearScan,
    pub failed: usize,
}

/// Look up tickets that left the sweep's scope, one small batch at a time.
///
/// A ticket that was deleted makes Linear answer with an error beside the rest,
/// so whatever did come back is used and the error is only counted.
pub fn recheck_linear(env: &Env, token: &str, refs: &[String]) -> Result<Rechecked> {
    let mut out = Rechecked::default();
    for batch in refs.chunks(25) {
        let Some(query) = linear_recheck_query(batch) else { continue };
        let json = (env.linear)(token, &query, &json!({}))?;
        out.failed += list(&json["errors"]).len();
        let part = parse_linear(&json);
        out.found.items.extend(part.items);
        out.found.edges.extend(part.edges);
        out.found.texts.extend(part.texts);
    }
    Ok(out)
}

/// What Linear says about one task, and why it could not say, if it could not.
pub fn linear_for_task(env: &Env, refs: &[Ref], skip: bool) -> Result<(LinearScan, Option<String>)> {
    let none = LinearScan::default;
    if skip {
        return Ok((none(), Some("linear skipped (--no-linear)".to_string())));
    }
    let token = match linear_token(env.linear_token.as_deref()) {
        LinearToken::Unresolved => bail!(UNRESOLVED),
        LinearToken::Absent => return Ok((none(), Some("linear not checked: LINEAR_TOKEN not set".to_string()))),
        LinearToken::Present(token) => token,
    };
    let Some(query) = linear_task_query(refs) else { return Ok((none(), None)) };
    // A Linear outage should not cost the GitHub half of the refetch.
    match (env.linear)(&token, &query, &json!({})) {
        Ok(json) => {
            let failed = list(&json["errors"]).len();
            let note = (failed > 0).then(|| format!("linear could not read {failed} lookup(s)"));
            Ok((parse_linear(&json!({ "data": fold_tickets(&json["data"]) })), note))
        }
        Err(err) => Ok((none(), Some(format!("linear skipped: {err}")))),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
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
        assert_eq!(parse_linear(&json!({})), LinearScan::default());
    }

    #[test]
    fn linear_token_states() {
        assert_eq!(linear_token(None).state(), "absent", "no variable is absent");
        assert_eq!(linear_token(Some("")).state(), "absent");
        assert_eq!(linear_token(Some("secret://op/x")).state(), "unresolved", "an unresolved ref is its own state");
        assert_eq!(linear_token(Some("lin_api_x")).state(), "present", "a real value is present");
        assert_eq!(format!("{:?}", linear_token(Some("lin_api_x"))), "present");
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
            read.comments["NXA-9"],
            "### Ada, 2026-11-01T00:00:00Z\n\nfirst\n\n### Bo, 2026-11-02T00:00:00Z\n\nsecond"
        );
        assert_eq!(read.comments["NXA-10"], "", "a ticket read with no comments has an empty entry");
        assert!(!read.comments.contains_key("NXA-11"), "a ticket whose comments were not asked for has none");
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
        assert_eq!(read.texts, BTreeMap::from([("NXC-1".to_string(), "do the thing".to_string())]));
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
