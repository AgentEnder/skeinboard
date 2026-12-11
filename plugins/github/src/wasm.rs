//! The plugin as the board loads it.

use std::sync::Mutex;

use extism_pdk::{FnResult, Json, plugin_fn};
use serde::Deserialize;
use skbd_plugin_api::{Action, Actor, Allowance, Done, Heard, Provider, Ref, Scanned, Scope, Spent, raised};

use crate::{Failed, Github, Host, Output};

struct Board;

impl Host for Board {
    fn gh(&self, args: &[String]) -> Result<Output, Failed> {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let unknown = || Output { code: "unknown".into(), ..Output::default() };
        let ran = skbd_plugin_sdk::exec("gh", &args)
            .map_err(|refused| Failed { message: refused.to_string(), output: unknown() })?;
        let code = ran.code.map_or_else(|| "unknown".to_string(), |code| code.to_string());
        let output = Output { stdout: ran.stdout, stderr: ran.stderr, code };
        if ran.ok {
            return Ok(output);
        }
        let message = match output.stderr.trim() {
            "" => format!("Command failed: gh {}", args.join(" ")),
            said => said.to_string(),
        };
        Err(Failed { message, output })
    }

    fn wait(&self, milliseconds: u64) {
        skbd_plugin_sdk::wait(milliseconds);
    }
}

/// What the calls cost since the board last asked. Each call of the plugin
/// builds its own runner, so the cost is kept here between them.
static SPENT: Mutex<(Vec<(String, i64)>, Vec<Allowance>)> = Mutex::new((Vec::new(), Vec::new()));

fn github() -> Github {
    let mut github = Github::new(Board);
    if let Some(retry) = extism_pdk::config::get("retry").ok().flatten().and_then(|ms| ms.parse().ok()) {
        github.gh.retry = retry;
    }
    github
}

/// Ask GitHub one thing and keep what it cost, whether or not it answered.
fn asked<T>(ask: impl FnOnce(&mut Github) -> anyhow::Result<T>) -> FnResult<Json<T>> {
    let mut github = github();
    let answer = ask(&mut github);
    let Spent { steps, left } = github.spent();
    let mut kept = SPENT.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    for (step, cost) in steps {
        match kept.0.iter_mut().find(|(name, _)| *name == step) {
            Some((_, total)) => *total += cost,
            None => kept.0.push((step, cost)),
        }
    }
    kept.1.extend(left);
    Ok(Json(answer.map_err(raised)?))
}

#[derive(Deserialize)]
struct Refs {
    refs: Vec<String>,
}

#[derive(Deserialize)]
struct Items {
    items: Vec<Ref>,
}

#[plugin_fn]
pub fn sweep(Json(scope): Json<Scope>) -> FnResult<Json<Scanned>> {
    asked(|github| github.sweep(&scope))
}

#[plugin_fn]
pub fn fetch(Json(named): Json<Refs>) -> FnResult<Json<Scanned>> {
    asked(|github| github.fetch(&named.refs))
}

#[plugin_fn]
pub fn detail(Json(mut held): Json<Items>) -> FnResult<Json<Vec<Ref>>> {
    asked(|github| github.detail(&mut held.items).map(|()| held.items))
}

#[plugin_fn]
pub fn heard(Json(held): Json<Items>) -> FnResult<Json<Heard>> {
    asked(|github| github.heard(&held.items))
}

#[plugin_fn]
pub fn act(Json(action): Json<Action>) -> FnResult<Json<Done>> {
    asked(|github| github.act(&action))
}

#[plugin_fn]
pub fn usage(_: ()) -> FnResult<Json<Vec<skbd_plugin_api::Plan>>> {
    asked(|github| Ok(github.usage()))
}

#[plugin_fn]
pub fn allowance(_: ()) -> FnResult<Json<Option<serde_json::Value>>> {
    asked(|github| Ok(github.allowance()))
}

#[plugin_fn]
pub fn spent(_: ()) -> FnResult<Json<Spent>> {
    let mut kept = SPENT.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    Ok(Json(Spent { steps: std::mem::take(&mut kept.0), left: std::mem::take(&mut kept.1) }))
}
