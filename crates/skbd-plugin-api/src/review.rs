//! What the board and a provider say to each other about reviewing a change.

use serde::{Deserialize, Serialize};

/// What a posted review says of a change as a whole.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Event {
    Approve,
    RequestChanges,
    #[default]
    Comment,
}

/// A new comment of a review, on some lines of the change or on a whole file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NewThread {
    pub path: String,
    /// The first and last line. The whole file when there are none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lines: Option<(usize, usize)>,
    /// The lines are counted in the file as it was before the change.
    pub old_side: bool,
    pub body: String,
}

/// An answer to a thread that is already on the change.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NewReply {
    pub thread: String,
    pub body: String,
}

/// One message in a thread on a change.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Said {
    pub id: String,
    pub author: String,
    pub at: String,
    pub body: String,
}

/// One thread on a change's code.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Thread {
    pub id: String,
    pub url: Option<String>,
    pub path: String,
    pub lines: Option<(usize, usize)>,
    pub old_side: bool,
    /// The commit its lines are counted in.
    pub commit: String,
    pub resolved: bool,
    pub outdated: bool,
    pub said: Vec<Said>,
}

/// A change's threads, and what the board has to know to push to it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Discussion {
    /// The person's own login.
    pub viewer: String,
    /// The commit the change is at.
    pub head: String,
    /// The repository its branch is in, as `owner/repo`, and the branch.
    pub head_repo: String,
    pub head_branch: String,
    pub threads: Vec<Thread>,
}
