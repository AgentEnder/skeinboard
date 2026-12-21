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

pub use extism_pdk;
pub use serde;
pub use skbd_plugin_api as api;

#[host_fn]
extern "ExtismHost" {
    fn skbd_exec(request: String) -> String;
    fn skbd_read(request: String) -> String;
    fn skbd_list(request: String) -> String;
    fn skbd_write(request: String) -> String;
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

/// `exec` in an empty directory, ended after that many milliseconds. A
/// program that does not end well in that time is an error.
pub fn exec_within(program: &str, args: &[&str], milliseconds: u64) -> Result<Ran, Error> {
    let request = json!({ "program": program, "args": args, "within": milliseconds });
    answer(unsafe { skbd_exec(request.to_string())? })
}

/// One program of a name on `PATH`, and what it printed.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Found {
    pub path: String,
    pub ok: bool,
    pub stdout: String,
}

/// Run every program of a name on `PATH`, in the order a shell finds them. The first is the one a bare name runs.
pub fn exec_each(program: &str, args: &[&str]) -> Result<Vec<Found>, Error> {
    #[derive(Deserialize)]
    struct Each {
        each: Vec<Found>,
    }
    let request = json!({ "program": program, "args": args, "each": true });
    Ok(answer::<Each>(unsafe { skbd_exec(request.to_string())? })?.each)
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

/// One of the settings the manifest lists under `settings`, as the person
/// has it or as its default. Every kind arrives as text.
pub fn setting(key: &str) -> Option<String> {
    extism_pdk::config::get(key).ok().flatten().filter(|value| !value.is_empty())
}

/// Wait before trying something again. A plugin cannot sleep on its own, and
/// the board ends one wait after thirty seconds.
pub fn wait(milliseconds: u64) {
    let _ = unsafe { skbd_wait(milliseconds.to_string()) };
}

/// The `.jsonl` files under a directory the manifest lists under `read`,
/// `depth` levels down.
pub fn list(dir: &str, depth: usize) -> Result<Vec<api::sessions::Found>, Error> {
    #[derive(Deserialize)]
    struct Listed {
        files: Vec<api::sessions::Found>,
    }
    let listed: Listed = answer(unsafe { skbd_list(json!({ "dir": dir, "depth": depth }).to_string())? })?;
    Ok(listed.files)
}

/// Write a file the manifest lists under `write`.
pub fn write(path: &str, text: &str) -> Result<(), Error> {
    let _: Value = answer(unsafe { skbd_write(json!({ "path": path, "text": text }).to_string())? })?;
    Ok(())
}

/// The board, as an agent plugin reaches the machine through it.
pub struct Board;

impl api::sessions::Machine for Board {
    fn list(&self, dir: &str, depth: usize) -> Vec<api::sessions::Found> {
        list(dir, depth).unwrap_or_default()
    }

    fn read(&self, reading: &api::sessions::Reading) -> Option<api::sessions::Part> {
        answer(unsafe { skbd_read(serde_json::to_string(reading).ok()?) }.ok()?).ok()
    }

    fn env(&self, name: &str) -> Option<String> {
        env(name)
    }

    fn run(&self, program: &str, args: &[&str]) -> Option<String> {
        exec(program, args).ok().map(|ran| ran.stdout)
    }

    fn write(&self, path: &str, text: &str) -> Result<(), String> {
        write(path, text).map_err(|err| err.to_string())
    }

    fn run_within(&self, program: &str, args: &[&str], milliseconds: u64) -> Option<String> {
        exec_within(program, args, milliseconds).ok().map(|ran| ran.stdout)
    }
}

/// Export an [`Adapter`](api::agent::Adapter) as the functions the board
/// asks an agent plugin. The expression makes the adapter, and is run for
/// each call.
#[macro_export]
macro_rules! export_agent {
    ($make:expr) => {
        mod exported_agent {
            use std::path::Path;

            use $crate::api::agent::{About, Activity, Adapter, Asked, Opening, Said, Transcript};
            use $crate::extism_pdk::{self, FnResult, Json, plugin_fn};

            use super::*;

            #[derive($crate::serde::Deserialize)]
            #[serde(crate = "skbd_plugin_sdk::serde")]
            pub struct File {
                file: String,
            }

            #[plugin_fn]
            pub fn about(_: ()) -> FnResult<Json<About>> {
                let agent = $make;
                let (title, bin) = (agent.title().to_string(), agent.bin().to_string());
                Ok(Json(About { title, bin, takes_settings: agent.takes_settings() }))
            }

            #[plugin_fn]
            pub fn prompt_args(Json(asked): Json<Asked>) -> FnResult<Json<Vec<String>>> {
                Ok(Json($make.prompt_args(&asked.first, &asked.opts())))
            }

            #[plugin_fn]
            pub fn resume_args(Json(asked): Json<Asked>) -> FnResult<Json<Vec<String>>> {
                Ok(Json($make.resume_args(&asked.first, &asked.opts())))
            }

            #[plugin_fn]
            pub fn hosted_args(_: ()) -> FnResult<Json<Vec<String>>> {
                Ok(Json($make.hosted_args()))
            }

            #[plugin_fn]
            pub fn session_here(_: ()) -> FnResult<Json<Option<String>>> {
                Ok(Json($make.session_here()))
            }

            #[plugin_fn]
            pub fn transcripts(_: ()) -> FnResult<Json<Vec<Transcript>>> {
                Ok(Json($make.transcripts()))
            }

            #[plugin_fn]
            pub fn opening(Json(asked): Json<File>) -> FnResult<Json<Opening>> {
                Ok(Json($make.opening(Path::new(&asked.file))))
            }

            #[plugin_fn]
            pub fn said(Json(asked): Json<File>) -> FnResult<Json<Vec<Said>>> {
                Ok(Json($make.said(Path::new(&asked.file))))
            }

            #[plugin_fn]
            pub fn activity(Json(asked): Json<File>) -> FnResult<Json<Option<Activity>>> {
                Ok(Json($make.activity(Path::new(&asked.file))))
            }

            #[plugin_fn]
            pub fn session_name(Json(asked): Json<File>) -> FnResult<Json<Option<String>>> {
                Ok(Json($make.session_name(Path::new(&asked.file))))
            }

            #[derive($crate::serde::Deserialize)]
            #[serde(crate = "skbd_plugin_sdk::serde")]
            pub struct Event {
                event: String,
            }

            #[derive($crate::serde::Deserialize)]
            #[serde(crate = "skbd_plugin_sdk::serde")]
            pub struct Hook {
                command: Option<String>,
            }

            #[derive($crate::serde::Deserialize)]
            #[serde(crate = "skbd_plugin_sdk::serde")]
            pub struct Run {
                command: String,
            }

            #[plugin_fn]
            pub fn settings(Json(asked): Json<Run>) -> FnResult<Json<Option<String>>> {
                Ok(Json($make.settings(&asked.command)))
            }

            #[derive($crate::serde::Deserialize)]
            #[serde(crate = "skbd_plugin_sdk::serde")]
            pub struct Why {
                reason: String,
            }

            #[plugin_fn]
            pub fn asking(Json(asked): Json<Event>) -> FnResult<Json<Option<$crate::api::agent::Asking>>> {
                Ok(Json($make.asking(&asked.event)))
            }

            #[plugin_fn]
            pub fn turn_away(Json(asked): Json<Why>) -> FnResult<Json<Option<String>>> {
                Ok(Json($make.turn_away(&asked.reason)))
            }

            #[plugin_fn]
            pub fn hook_state(Json(asked): Json<Event>) -> FnResult<Json<Option<String>>> {
                Ok(Json($make.hook_state(&asked.event).map(str::to_string)))
            }

            #[plugin_fn]
            pub fn set_hooks(Json(asked): Json<Hook>) -> FnResult<Json<Option<$crate::api::agent::Hooked>>> {
                Ok(Json($make.set_hooks(asked.command.as_deref())))
            }

            #[plugin_fn]
            pub fn usage(_: ()) -> FnResult<Json<Vec<$crate::api::Plan>>> {
                Ok(Json($make.usage()))
            }

            #[plugin_fn]
            pub fn state(Json(asked): Json<File>) -> FnResult<Json<Option<String>>> {
                Ok(Json($make.state(Path::new(&asked.file)).map(str::to_string)))
            }
        }
    };
}
