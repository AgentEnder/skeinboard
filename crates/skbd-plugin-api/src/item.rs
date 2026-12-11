//! An issue, a ticket or a change as a provider reports it. A task record
//! keeps these as they were last read, so the same shape is what a plugin
//! answers with and what the store writes.

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

/// Fields a struct does not name, kept in the order they were read.
pub type Extra = serde_json::Map<String, Value>;

pub fn is_false(b: &bool) -> bool {
    !*b
}

pub fn is_zero(n: &i64) -> bool {
    *n == 0
}

/// A flag that reads `null` as off, because older records wrote one.
pub fn flag<'de, D: Deserializer<'de>>(de: D) -> Result<bool, D::Error> {
    Ok(match Value::deserialize(de)? {
        Value::Bool(b) => b,
        Value::Null => false,
        Value::Number(n) => n.as_f64().is_some_and(|n| n != 0.0),
        Value::String(s) => !s.is_empty(),
        _ => true,
    })
}

/// A count that reads `null` as none.
pub fn count<'de, D: Deserializer<'de>>(de: D) -> Result<i64, D::Error> {
    Ok(match Value::deserialize(de)? {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)).unwrap_or(0),
        _ => 0,
    })
}

/// A list or map that reads `null` as empty.
pub fn or_empty<'de, D: Deserializer<'de>, T: Deserialize<'de> + Default>(de: D) -> Result<T, D::Error> {
    Ok(Option::<T>::deserialize(de)?.unwrap_or_default())
}

/// One issue, ticket or pull request a task holds, as a scan last saw it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Ref {
    pub r#ref: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    /// Linear's state type: `started`, `completed`, `canceled`, `duplicate` and so on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
    /// Linear's priority, 1 for urgent to 4 for low.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(default, deserialize_with = "or_empty", skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mergeable: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_state_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_decision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head_ref_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_ref_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head_ref_oid: Option<String>,
    /// A branch that takes no pushes from a maintainer.
    #[serde(default, deserialize_with = "flag", skip_serializing_if = "is_false")]
    pub read_only: bool,
    /// `passing`, `failing`, `pending`, `approval` or `none`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ci: Option<String>,
    #[serde(default, deserialize_with = "count", skip_serializing_if = "is_zero")]
    pub ci_failed: i64,
    #[serde(default, deserialize_with = "count", skip_serializing_if = "is_zero")]
    pub ci_optional: i64,
    #[serde(default, deserialize_with = "flag", skip_serializing_if = "is_false")]
    pub threads_resolved: bool,
    #[serde(default, deserialize_with = "count", skip_serializing_if = "is_zero")]
    pub open_threads: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changes_requested_at: Option<String>,
    #[serde(default, deserialize_with = "flag", skip_serializing_if = "is_false")]
    pub changes_requested_by_me: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_commit_at: Option<String>,
    #[serde(default, deserialize_with = "flag", skip_serializing_if = "is_false")]
    pub pushed_since_review: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub my_review_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merged_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    /// Somebody else wrote it.
    #[serde(default, deserialize_with = "flag", skip_serializing_if = "is_false")]
    pub theirs: bool,
    /// Who an issue or ticket is assigned to, when that is not you.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handed_to: Option<String>,
    /// Named by a link and never fetched.
    #[serde(default, deserialize_with = "flag", skip_serializing_if = "is_false")]
    pub unresolved: bool,
    /// Looked up to say what it is. It is not yours.
    #[serde(default, deserialize_with = "flag", skip_serializing_if = "is_false")]
    pub beyond: bool,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Ref {
    pub fn new(r: impl Into<String>, kind: &str, url: Option<&str>) -> Self {
        Ref { r#ref: r.into(), kind: kind.to_string(), url: url.map(str::to_string), ..Ref::default() }
    }

    pub fn is_pr(&self) -> bool {
        self.kind == "pr"
    }

    pub fn is_issue(&self) -> bool {
        self.kind == "issue"
    }

    pub fn state_is(&self, state: &str) -> bool {
        self.state.as_deref() == Some(state)
    }

    pub fn ci_is(&self, ci: &str) -> bool {
        self.ci.as_deref() == Some(ci)
    }

    /// A PR that is open, as a draft or not.
    pub fn is_open_pr(&self) -> bool {
        self.state_is("open") || self.state_is("draft")
    }

    pub fn is_linear(&self) -> bool {
        self.r#ref.starts_with("linear:")
    }

    pub fn is_github(&self) -> bool {
        self.r#ref.starts_with("github:")
    }

    /// The ref without its adapter, as a person writes it.
    pub fn bare(&self) -> &str {
        self.r#ref.split_once(':').map_or(self.r#ref.as_str(), |(_, id)| id)
    }
}

/// One comment or review somebody else left on an item.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FeedbackItem {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub r#ref: Option<String>,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub at: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}
