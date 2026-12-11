//! What a Skeinboard plugin written in Rust calls to reach the machine.
//!
//! A plugin has no access of its own. Each function here asks the board,
//! which answers only for what the plugin's `plugin.json` lists under
//! `permissions`, and refuses the rest with a message that says which entry
//! is missing. The network is the exception: use `extism_pdk::http`, which
//! reaches only the hosts the manifest lists.

use extism_pdk::{Error, host_fn};
use serde::Deserialize;
use serde_json::{Value, json};

pub use skbd_plugin_api as api;

#[host_fn]
extern "ExtismHost" {
    fn skbd_exec(request: String) -> String;
    fn skbd_read(request: String) -> String;
    fn skbd_env(name: String) -> String;
    fn skbd_wait(milliseconds: String) -> String;
}

/// A program that ran to its end.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Ran {
    /// Whether it exited with zero.
    pub ok: bool,
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

/// Part of a file, and how long the whole file is.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Part {
    pub text: String,
    pub size: u64,
}

/// The board's answer, or its refusal as an error.
fn answer<T: for<'de> Deserialize<'de>>(answer: String) -> Result<T, Error> {
    let value: Value = serde_json::from_str(&answer)?;
    if let Some(why) = value["refused"].as_str() {
        return Err(Error::msg(why.to_string()));
    }
    Ok(serde_json::from_value(value)?)
}

/// Run a program the manifest lists under `exec`, by its bare name.
pub fn exec(program: &str, args: &[&str]) -> Result<Ran, Error> {
    answer(unsafe { skbd_exec(json!({ "program": program, "args": args }).to_string())? })
}

/// Read a file under a directory the manifest lists under `read`.
pub fn read(path: &str) -> Result<String, Error> {
    Ok(read_part(path, 0, None)?.text)
}

/// Read part of a file. A negative `offset` counts back from the end, which
/// reads the tail of a long session without the rest of it.
pub fn read_part(path: &str, offset: i64, length: Option<u64>) -> Result<Part, Error> {
    answer(unsafe { skbd_read(json!({ "path": path, "offset": offset, "length": length }).to_string())? })
}

/// An environment variable the manifest lists under `env`, when it is set.
pub fn env(name: &str) -> Option<String> {
    unsafe { skbd_env(name.to_string()) }.ok().filter(|value| !value.is_empty())
}

/// Wait before trying something again. A plugin cannot sleep on its own, and
/// the board ends one wait after thirty seconds.
pub fn wait(milliseconds: u64) {
    let _ = unsafe { skbd_wait(milliseconds.to_string()) };
}
