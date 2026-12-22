//! Skeinboard's Linear plugin: what Linear says is yours, read from its GraphQL API.
//!
//! The plugin is written against [`Host`], which is all it needs from the
//! machine: one environment variable and one HTTP call. The board runs it as
//! WebAssembly, where the host is the board. The same code runs natively
//! under a test with a host that answers from a fixture.

mod query;
mod read;
#[cfg(target_arch = "wasm32")]
mod wasm;

use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};
use skbd_plugin_api::{Heard, Manifest, Provider, Ref, Scanned, Scope, failure};

pub use query::{QUERY, recheck_query, task_query, ticket_key};
pub use read::{comments_text, feedback, fold_tickets, only_related, parse, ref_of_url};

pub const ENDPOINT: &str = "https://api.linear.app/graphql";
const TOKEN: &str = "LINEAR_TOKEN";

/// What the plugin needs from the machine.
pub trait Host {
    /// An environment variable, when it is set.
    fn env(&self, name: &str) -> Option<String>;
    /// POST a JSON body and answer with the status and the body that came back.
    fn post(&self, url: &str, authorization: &str, body: &str) -> Result<(u16, String)>;
}

/// The `authorization` header for a token. A personal API key goes in bare,
/// and an OAuth access token needs `Bearer`.
pub fn authorization(token: &str) -> String {
    if token.starts_with("lin_api_") { token.to_string() } else { format!("Bearer {token}") }
}

/// What this plugin says of itself.
pub fn manifest() -> Manifest {
    serde_json::from_str(include_str!("../plugin.json")).expect("plugin.json is a manifest")
}

pub struct Linear<H: Host> {
    pub host: H,
    pub endpoint: String,
    manifest: Manifest,
}

fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

impl<H: Host> Linear<H> {
    pub fn new(host: H) -> Self {
        Linear { host, endpoint: ENDPOINT.to_string(), manifest: manifest() }
    }

    /// The token, when one is set. A `secret://` ref that was never resolved is not one.
    fn token(&self) -> Result<Option<String>> {
        match self.host.env(TOKEN) {
            None => Ok(None),
            Some(value) if value.is_empty() => Ok(None),
            Some(value) if value.starts_with("secret://") => {
                // Skipping Linear would hide a broken setup, so this stops the sweep.
                let message = format!("{TOKEN} holds a secret:// reference and not a token, so Linear cannot be read");
                Err(failure("", message, Vec::new()).into())
            }
            Some(value) => Ok(Some(value)),
        }
    }

    /// One GraphQL call. The token travels only in the request's header.
    fn graphql(&self, token: &str, query: &str, variables: &Value) -> Result<Value> {
        let body = json!({ "query": query, "variables": variables }).to_string();
        let (status, text) = self.host.post(&self.endpoint, &authorization(token), &body)?;
        if !(200..300).contains(&status) {
            bail!("linear HTTP {status}");
        }
        serde_json::from_str(&text)
            .map_err(|_| anyhow!("linear HTTP {status} answered {} char(s) that are not JSON", text.chars().count()))
    }
}

impl<H: Host> Provider for Linear<H> {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// Every unfinished ticket assigned to you.
    fn sweep(&mut self, scope: &Scope) -> Result<Scanned> {
        let Some(token) = self.token()? else { bail!("{TOKEN} not set, so tickets are missing") };
        let json = self.graphql(&token, QUERY, &json!({ "n": scope.limit }))?;
        if let Some(first) = list(&json["errors"]).first() {
            bail!("linear: {}", first["message"].as_str().unwrap_or("undefined"));
        }
        Ok(parse(&json))
    }

    /// The named tickets, a small batch at a time. A ticket that was deleted
    /// makes Linear answer with an error beside the rest, so whatever came
    /// back is used and the error is counted in a note.
    fn fetch(&mut self, refs: &[String]) -> Result<Scanned> {
        let Some(token) = self.token()? else { bail!("{TOKEN} not set") };
        let (mut found, mut failed) = (Scanned::default(), 0);
        for batch in refs.chunks(25) {
            let Some(query) = recheck_query(batch) else { continue };
            let json = self.graphql(&token, &query, &json!({}))?;
            failed += list(&json["errors"]).len();
            found.absorb(parse(&json));
        }
        if failed > 0 {
            found.notes.push(format!("{failed} could not be read"));
        }
        Ok(found)
    }

    /// What Linear holds for one task: its tickets by name, with their
    /// comments, and whichever tickets carry one of its GitHub links.
    fn for_task(&mut self, items: &[Ref]) -> Result<Scanned> {
        let Some(token) = self.token()? else {
            return Ok(Scanned { notes: vec![format!("not checked: {TOKEN} not set")], ..Scanned::default() });
        };
        let Some(query) = task_query(items) else { return Ok(Scanned::default()) };
        let json = self.graphql(&token, &query, &json!({}))?;
        let failed = list(&json["errors"]).len();
        let mut found = parse(&json!({ "data": fold_tickets(&json["data"]) }));
        if failed > 0 {
            found.notes.push(format!("could not read {failed} lookup(s)"));
        }
        Ok(found)
    }

    /// What other people said on some tickets. With no token nothing is asked.
    fn heard(&mut self, items: &[Ref]) -> Result<Heard> {
        let mut heard = Heard::default();
        let Some(token) = self.token()? else { return Ok(heard) };
        // A key is written into the query, so only a well-formed one is asked about.
        let items: Vec<&Ref> = items.iter().filter(|item| query::key_of(&item.r#ref).is_some()).collect();
        if items.is_empty() {
            return Ok(heard);
        }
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
        let json = self.graphql(&token, &format!("query {{\n{}\n}}", parts.join("\n")), &json!({}))?;
        if let Some(first) = list(&json["errors"]).first() {
            heard.notes.push(format!("linear comments not read: {}", first["message"].as_str().unwrap_or("undefined")));
        }
        for (n, item) in items.iter().enumerate() {
            let Some(nodes) = json["data"][format!("t{n}")]["comments"]["nodes"].as_array() else { continue };
            heard.said.insert(item.r#ref.clone(), feedback(nodes));
            heard.texts.insert(item.r#ref.clone(), comments_text(nodes));
        }
        Ok(heard)
    }
}
