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
#[derive(Clone, Debug, PartialEq)]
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
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Opening {
    pub prompts: Vec<String>,
    pub cwd: Option<String>,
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
    /// `working` or `idle`, for the session that began in `cwd` no earlier
    /// than `since` (milliseconds), when its transcript says which.
    fn state_in(&self, _cwd: &str, _since: f64) -> Option<&'static str> {
        None
    }
}
