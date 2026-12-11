//! The plugin as the board loads it.

use anyhow::{Result, anyhow};
use extism_pdk::{FnResult, HttpRequest, Json, plugin_fn};
use serde::Deserialize;
use skbd_plugin_api::{Heard, Provider, Ref, Scanned, Scope, raised};

use crate::{ENDPOINT, Host, Linear};

struct Board;

impl Host for Board {
    fn env(&self, name: &str) -> Option<String> {
        skbd_plugin_sdk::env(name)
    }

    fn post(&self, url: &str, authorization: &str, body: &str) -> Result<(u16, String)> {
        let request = HttpRequest::new(url)
            .with_method("POST")
            .with_header("content-type", "application/json")
            .with_header("authorization", authorization);
        let answer =
            extism_pdk::http::request(&request, Some(body)).map_err(|err| anyhow!("linear request failed: {err}"))?;
        Ok((answer.status_code(), String::from_utf8_lossy(&answer.body()).into_owned()))
    }
}

fn linear() -> Linear<Board> {
    let mut linear = Linear::new(Board);
    // A test points the plugin at a server of its own.
    linear.endpoint = extism_pdk::config::get("endpoint").ok().flatten().unwrap_or_else(|| ENDPOINT.to_string());
    linear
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
    Ok(Json(linear().sweep(&scope).map_err(raised)?))
}

#[plugin_fn]
pub fn fetch(Json(asked): Json<Refs>) -> FnResult<Json<Scanned>> {
    Ok(Json(linear().fetch(&asked.refs).map_err(raised)?))
}

#[plugin_fn]
pub fn for_task(Json(asked): Json<Items>) -> FnResult<Json<Scanned>> {
    Ok(Json(linear().for_task(&asked.items).map_err(raised)?))
}

#[plugin_fn]
pub fn heard(Json(asked): Json<Items>) -> FnResult<Json<Heard>> {
    Ok(Json(linear().heard(&asked.items).map_err(raised)?))
}
