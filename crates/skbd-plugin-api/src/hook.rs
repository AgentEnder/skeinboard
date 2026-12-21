//! A hook of the board's in another program: putting it in, and what one of its events means.

use serde::{Deserialize, Serialize};

/// What became of the board's hook where a plugin keeps it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hooked {
    /// Where the hook is kept, as a person is told it.
    pub file: String,
    pub changed: bool,
    /// Why the hook was left as it was, when it was.
    pub problem: Option<String>,
    /// What the person should know next. `skbd hooks` prints each line.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

/// One run of the board's hook: what the program gave it as arguments and on its input.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Event {
    pub args: Vec<String>,
    pub input: String,
}

/// What a hook event means to the board.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Happened {
    /// Branches are being sent to a remote. The board reads their tasks again.
    Pushed(Pushed),
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pushed {
    /// The remote's URL.
    pub url: String,
    pub branches: Vec<String>,
    /// The program above the hook that is still sending, such as `git`. The board waits for it to end.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
}
