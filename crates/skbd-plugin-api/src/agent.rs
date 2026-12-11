//! A coding agent as the board asks about it: how to start it and pick a
//! session back up, where its sessions are kept, and what was said in one.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// What goes on an agent's command line beside the prompt or the session.
#[derive(Clone, Copy, Debug, Default)]
pub struct ArgOpts<'a> {
    /// Hooks as `claude --settings` takes them.
    pub settings: Option<&'a str>,
    /// What a resumed session is told first.
    pub prompt: Option<&'a str>,
}

/// One saved session.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Transcript {
    pub id: String,
    pub file: PathBuf,
    /// When the session began, in milliseconds.
    pub born: f64,
}

/// One side of a session's conversation: something the person typed, or the
/// answer the agent ended a turn with.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Said {
    pub at: String,
    /// Whether the agent said it. The person did otherwise.
    pub agent: bool,
    pub text: String,
}

/// What an agent is doing right now, as the end of its session tells it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Activity {
    Thinking,
    /// Writing its answer.
    Typing,
    /// Running the tool of this name.
    Running(String),
    /// Its turn has ended, and something it started is still going. Names what, as in `a command`.
    Waiting(String),
    Idle,
}

/// What a session began with.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Opening {
    pub prompts: Vec<String>,
    pub cwd: Option<String>,
}

/// What an agent plugin says of its program.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct About {
    pub title: String,
    pub bin: String,
    pub takes_settings: bool,
}

/// A question tool of the agent's own, caught as it is about to run.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Asking {
    pub tool: String,
    /// `{ "questions": [{ "question", "header", "options", "multiSelect" }] }`,
    /// or null when the questions cannot be read.
    pub questions: serde_json::Value,
}

/// What became of an agent's hooks file.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hooked {
    pub file: String,
    pub changed: bool,
    /// Why the file was left alone, when it was.
    pub problem: Option<String>,
}

/// What a plugin is given to build an agent's command line from.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Asked {
    /// The prompt to start on, or the session to pick back up.
    pub first: String,
    pub settings: Option<String>,
    pub prompt: Option<String>,
}

impl Asked {
    pub fn opts(&self) -> ArgOpts<'_> {
        ArgOpts { settings: self.settings.as_deref(), prompt: self.prompt.as_deref() }
    }
}

/// One agent program. Asked only with [`Capability::Agent`](crate::Capability::Agent).
pub trait Adapter: Send + Sync {
    /// What records and settings call it.
    fn name(&self) -> &str;
    /// What a person calls it, as in `Claude`. Its record name when it gives none.
    fn title(&self) -> &str {
        self.name()
    }
    /// The name the person gave a session, when the agent lets them name one.
    fn session_name(&self, _file: &Path) -> Option<String> {
        None
    }
    /// Its program.
    fn bin(&self) -> &str;
    /// Whether `--settings` hooks can report its state.
    fn takes_settings(&self) -> bool;
    /// Arguments that start it on a prompt.
    fn prompt_args(&self, prompt: &str, opts: &ArgOpts) -> Vec<String>;
    /// Arguments that pick a session back up.
    fn resume_args(&self, id: &str, opts: &ArgOpts) -> Vec<String>;
    /// The session this process runs inside, or `None`.
    fn session_here(&self) -> Option<String>;
    /// Every saved session.
    fn transcripts(&self) -> Vec<Transcript>;
    /// The prompts and directory a session began with.
    fn opening(&self, file: &Path) -> Opening;
    /// What the person typed in a session and what the agent ended each turn
    /// with, oldest first, when its transcript tells those apart from the rest.
    fn said(&self, _file: &Path) -> Vec<Said> {
        Vec::new()
    }
    /// Arguments it takes ahead of the rest when a terminal of the daemon's hosts it.
    fn hosted_args(&self) -> Vec<String> {
        Vec::new()
    }
    /// What the agent in a session is doing. It reads the end of the file and
    /// not the whole of it, because it is asked every few seconds.
    fn activity(&self, _file: &Path) -> Option<Activity> {
        None
    }
    /// `working`, `blocked` or `idle`, when a session's transcript says
    /// which. An agent that reports its state some other way says nothing.
    fn state(&self, _file: &Path) -> Option<&'static str> {
        None
    }
    /// The settings that have the agent run `command` on each of its hook
    /// events, for an agent that takes its hooks as it starts.
    fn settings(&self, _command: &str) -> Option<String> {
        None
    }
    /// What one of the agent's hook events says its session is doing, for an
    /// agent that reports through a hook the board is run from. `gone` says
    /// the session ended.
    fn hook_state(&self, _event: &str) -> Option<&'static str> {
        None
    }
    /// The questions the agent is about to ask with its own question tool,
    /// when a hook event says so, and what that tool is called. The board
    /// asks them in its own window.
    fn asking(&self, _event: &str) -> Option<Asking> {
        None
    }
    /// What the hook prints to turn that tool away, giving the agent `reason`.
    fn turn_away(&self, _reason: &str) -> Option<String> {
        None
    }
    /// Put the board's state hook in the agent's own hooks file, or take it
    /// out when no command is given, leaving every other hook as it is.
    /// `None` from an agent that keeps no such file.
    fn set_hooks(&self, _command: Option<&str>) -> Option<Hooked> {
        None
    }
    /// What is left of the plan the agent runs on, where it can say.
    fn usage(&self) -> Vec<crate::Plan> {
        Vec::new()
    }
}
