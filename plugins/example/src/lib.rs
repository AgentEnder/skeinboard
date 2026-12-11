//! An example plugin: issues kept in `~/.skeinboard/example/issues.json`.
//!
//! The file is a list such as
//! `[{ "id": "EX-1", "title": "Tidy the shed", "state": "open", "body": "After NXC-12." }]`.
//! Each open issue becomes an item the board shows. A pull request whose
//! description names `EX-1` joins that issue's task, because `plugin.json`
//! says what these ids look like.

use extism_pdk::{FnResult, Json, plugin_fn};
use serde::Deserialize;
use skbd_plugin_sdk::api::{Ref, Scanned, Scope};

const FILE: &str = "~/.skeinboard/example/issues.json";

#[derive(Deserialize)]
struct Issue {
    id: String,
    title: String,
    #[serde(default)]
    state: Option<String>,
    #[serde(default)]
    body: String,
}

#[derive(Deserialize)]
struct Fetch {
    refs: Vec<String>,
}

/// Every issue in the file that `keep` wants, as the board's items.
fn issues(keep: impl Fn(&Issue, &str) -> bool) -> FnResult<Scanned> {
    let all: Vec<Issue> = serde_json::from_str(&skbd_plugin_sdk::read(FILE)?)?;
    let mut scanned = Scanned::default();
    for issue in all {
        let named = format!("example:{}", issue.id);
        if !keep(&issue, &named) {
            continue;
        }
        if !issue.body.is_empty() {
            scanned.texts.insert(named.clone(), issue.body);
        }
        scanned.items.push(Ref {
            r#ref: named,
            kind: "issue".to_string(),
            title: Some(issue.title),
            state: issue.state,
            ..Ref::default()
        });
    }
    Ok(scanned)
}

/// The open issues, which are the ones the person still has to do.
#[plugin_fn]
pub fn sweep(Json(scope): Json<Scope>) -> FnResult<Json<Scanned>> {
    let mut scanned = issues(|issue, _| issue.state.as_deref() != Some("closed"))?;
    scanned.items.truncate(usize::try_from(scope.limit).unwrap_or(0));
    Ok(Json(scanned))
}

/// The issues the board asked for by ref, whatever their state.
#[plugin_fn]
pub fn fetch(Json(asked): Json<Fetch>) -> FnResult<Json<Scanned>> {
    Ok(Json(issues(|_, named| asked.refs.iter().any(|r| r.eq_ignore_ascii_case(named)))?))
}
