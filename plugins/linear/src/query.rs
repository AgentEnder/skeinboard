//! The GraphQL the plugin sends.

use skbd_plugin_api::Ref;

use crate::read::ref_of_url;

/// Open tickets assigned to me, with the links Linear itself recorded.
///
/// Attachments are where a GitHub PR or issue linked to a ticket shows up, and
/// they are the only source of Linear edges.
pub const QUERY: &str = r#"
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
    &QUERY[QUERY.find("fragment Ticket").unwrap_or(0)..]
}

/// The key in a ticket ref such as `linear:NXC-12`, when it is shaped like one.
/// The key is written into a query, so nothing else may pass.
pub(crate) fn key_of(r: &str) -> Option<String> {
    let key = r.strip_prefix("linear:")?;
    let (team, number) = key.split_once('-')?;
    let team_ok =
        team.starts_with(|c: char| c.is_ascii_alphabetic()) && team.chars().all(|c| c.is_ascii_alphanumeric());
    let number_ok = !number.is_empty() && number.chars().all(|c| c.is_ascii_digit());
    (team_ok && number_ok).then(|| key.to_uppercase())
}

/// A ticket's key, as Linear writes it.
pub fn ticket_key(r: &str) -> String {
    r.strip_prefix("linear:").unwrap_or(r).to_uppercase()
}

/// A query for the named tickets, or `None` when none is well formed.
pub fn recheck_query<S: AsRef<str>>(refs: &[S]) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    for key in refs.iter().filter_map(|r| key_of(r.as_ref())) {
        parts.push(format!("  t{}: issue(id: \"{key}\") {{ ...Ticket }}", parts.len()));
    }
    if parts.is_empty() {
        return None;
    }
    Some(format!("query {{\n{}\n}}\n{}", parts.join("\n"), ticket_fragment()))
}

/// A query for one task. It asks for the task's tickets by name, and for
/// whichever tickets carry one of its GitHub links as an attachment.
pub fn task_query(refs: &[Ref]) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    for r in refs {
        if let Some(key) = key_of(&r.r#ref) {
            parts.push(format!("  t{}: issue(id: \"{key}\") {{ ...Ticket }}", parts.len()));
        }
        // The link is written into the query, so it has to read back as this ref.
        let url = r.url.as_deref().unwrap_or_default();
        let plain = !url.is_empty() && url.chars().all(|c| c.is_alphanumeric() || "_.:/-".contains(c));
        let linked = r.is_github() && plain && ref_of_url(url).is_some_and(|read| read.r#ref == r.r#ref);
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
