//! A Skeinboard plugin. As scaffolded it reports the issues listed in
//! `~/.skeinboard/starter/issues.json`, such as
//! `[{ "id": "STARTER-1", "title": "Tidy the shed", "state": "open" }]`.
//!
//! Replace `issues` with a call to your tracker. `plugin.json` must list
//! every program, directory, host and variable the plugin reaches.

use std::collections::BTreeMap;

use extism_pdk::{Error, FnResult, Json, host_fn, plugin_fn};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const FILE: &str = "~/.skeinboard/starter/issues.json";

// What the board lends a plugin. Each call is checked against `plugin.json`.
#[host_fn]
extern "ExtismHost" {
    fn skbd_exec(request: String) -> String;
    fn skbd_read(request: String) -> String;
    fn skbd_env(name: String) -> String;
}

/// The board's answer, or its refusal as an error.
fn answered(answer: String) -> Result<Value, Error> {
    let value: Value = serde_json::from_str(&answer)?;
    match value["refused"].as_str() {
        Some(why) => Err(Error::msg(why.to_string())),
        None => Ok(value),
    }
}

/// Run a program listed under `exec`. The answer holds `ok`, `code`, `stdout` and `stderr`.
#[allow(dead_code)]
fn exec(program: &str, args: &[&str]) -> Result<Value, Error> {
    answered(unsafe { skbd_exec(json!({ "program": program, "args": args }).to_string())? })
}

/// Read a file under a directory listed under `read`.
fn read(path: &str) -> Result<String, Error> {
    let answer = answered(unsafe { skbd_read(json!({ "path": path }).to_string())? })?;
    Ok(answer["text"].as_str().unwrap_or_default().to_string())
}

/// A variable listed under `env`, when it is set.
#[allow(dead_code)]
fn env(name: &str) -> Option<String> {
    unsafe { skbd_env(name.to_string()) }.ok().filter(|value| !value.is_empty())
}

/// One issue or change as the board keeps it. `ref` is this plugin's prefix, a colon and the id.
#[derive(Serialize, Default)]
struct Item {
    r#ref: String,
    /// `issue` or `pr`.
    kind: String,
    title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    state: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    url: Option<String>,
}

#[derive(Serialize, Default)]
struct Scanned {
    items: Vec<Item>,
    /// Pairs of refs that belong to one job.
    edges: Vec<(String, String)>,
    /// An item's description by its ref.
    texts: BTreeMap<String, String>,
    /// What the person should know about this answer.
    notes: Vec<String>,
}

#[derive(Deserialize)]
struct Scope {
    limit: usize,
}

#[derive(Deserialize)]
struct Fetch {
    refs: Vec<String>,
}

#[derive(Deserialize)]
struct Issue {
    id: String,
    title: String,
    #[serde(default)]
    state: Option<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    body: String,
}

/// Every issue `keep` wants, as the board's items.
fn issues(keep: impl Fn(&Issue, &str) -> bool) -> Scanned {
    let mut scanned = Scanned::default();
    let listed = read(FILE).and_then(|text| Ok(serde_json::from_str::<Vec<Issue>>(&text)?));
    let all = match listed {
        Ok(all) => all,
        Err(err) => {
            scanned.notes.push(format!("no issues were read: {err}"));
            return scanned;
        }
    };
    for issue in all {
        let named = format!("starter:{}", issue.id);
        if !keep(&issue, &named) {
            continue;
        }
        if !issue.body.is_empty() {
            scanned.texts.insert(named.clone(), issue.body);
        }
        scanned.items.push(Item {
            r#ref: named,
            kind: "issue".into(),
            title: issue.title,
            state: issue.state,
            url: issue.url,
        });
    }
    scanned
}

/// Everything of the person's that is still open.
#[plugin_fn]
pub fn sweep(Json(scope): Json<Scope>) -> FnResult<Json<Scanned>> {
    let mut scanned = issues(|issue, _| issue.state.as_deref() != Some("closed"));
    scanned.items.truncate(scope.limit);
    Ok(Json(scanned))
}

/// The items the board asked for by ref, whatever their state.
#[plugin_fn]
pub fn fetch(Json(asked): Json<Fetch>) -> FnResult<Json<Scanned>> {
    Ok(Json(issues(|_, named| asked.refs.iter().any(|r| r.eq_ignore_ascii_case(named)))))
}
