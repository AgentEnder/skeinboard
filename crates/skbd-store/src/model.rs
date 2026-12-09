//! What a task record holds.
//!
//! The frontmatter is written by this code, by agents through the CLI and by
//! hand, so every struct keeps the fields it does not know in `extra` and
//! writes them back untouched.

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

/// Fields a struct does not name, kept in the order they were read.
pub type Extra = serde_json::Map<String, Value>;

fn is_false(b: &bool) -> bool {
    !*b
}

fn is_zero(n: &i64) -> bool {
    *n == 0
}

/// A flag that reads `null` as off, because older records wrote one.
fn flag<'de, D: Deserializer<'de>>(de: D) -> Result<bool, D::Error> {
    Ok(match Value::deserialize(de)? {
        Value::Bool(b) => b,
        Value::Null => false,
        Value::Number(n) => n.as_f64().is_some_and(|n| n != 0.0),
        Value::String(s) => !s.is_empty(),
        _ => true,
    })
}

/// A count that reads `null` as none.
fn count<'de, D: Deserializer<'de>>(de: D) -> Result<i64, D::Error> {
    Ok(match Value::deserialize(de)? {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)).unwrap_or(0),
        _ => 0,
    })
}

/// A list or map that reads `null` as empty.
fn or_empty<'de, D: Deserializer<'de>, T: Deserialize<'de> + Default>(de: D) -> Result<T, D::Error> {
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

/// A review loop on a task: review, fix, and review again until it passes.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Loop {
    #[serde(default)]
    pub round: i64,
    #[serde(default)]
    pub max: i64,
    /// `review` or `fix`, whichever was sent last.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent_at: Option<String>,
    /// The agent that reviews once more after the loop passes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub second: Option<String>,
    /// The agent whose rounds are being counted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// The terminal an agent runs in. The multiplexer's own fields are in `extra`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MuxBlock {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// Which agent it is: `claude` or `codex`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opened_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle_since: Option<String>,
    #[serde(default, deserialize_with = "flag", skip_serializing_if = "is_false")]
    pub adopted: bool,
    #[serde(flatten)]
    pub extra: Extra,
}

impl MuxBlock {
    /// One of the multiplexer's own fields, as text.
    pub fn field(&self, key: &str) -> Option<&str> {
        self.extra.get(key).and_then(Value::as_str)
    }

    pub fn set_field(&mut self, key: &str, value: impl Into<String>) {
        self.extra.insert(key.to_string(), Value::String(value.into()));
    }
}

/// The session an agent can be resumed in.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentSession {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// One agent on a task.
///
/// A task lists its agents in order. The first is the lead, which follow-up
/// jobs are sent to. Every later one is an extra agent, which the sweep
/// closes and forgets once it has stopped.
///
/// Only the lead outlives its terminal. Its entry stays, with the session to
/// resume it in, until a new terminal opened for the task takes its place. A
/// lead left with no terminal, no session and no name is dropped. An extra
/// agent is dropped as soon as its terminal is closed or found gone. So the
/// list holds at most one agent that is gone, and it cannot grow without bound.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Agent {
    /// What the agent is called on the card.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Its terminal. `None` once the terminal has been closed and forgotten.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mux: Option<MuxBlock>,
    /// The session to resume it in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<AgentSession>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Agent {
    /// An agent in a terminal, with nothing else known of it.
    pub fn in_terminal(block: MuxBlock) -> Self {
        Agent { mux: Some(block), ..Agent::default() }
    }

    /// Its terminal, when a driver is named to ask about it.
    pub fn terminal(&self) -> Option<&MuxBlock> {
        self.mux.as_ref().filter(|block| block.driver.as_deref().is_some_and(|d| !d.is_empty()))
    }

    /// Whether a session id is on record for it.
    pub fn has_session(&self) -> bool {
        self.session.as_ref().and_then(|s| s.id.as_deref()).is_some_and(|id| !id.is_empty())
    }

    /// Nothing is known of it: no terminal, no session and no name.
    pub fn is_spent(&self) -> bool {
        self.mux.is_none() && !self.has_session() && self.name.as_deref().is_none_or(str::is_empty)
    }
}

/// Something the board asked for that nobody has taken yet.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    #[serde(default)]
    pub action: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<i64>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// What a review of one PR found.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Review {
    /// `passed` or `changes-needed`.
    #[serde(default)]
    pub verdict: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    /// The PR's last commit when the review was made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// A manual hold: the task waits on somebody else until a PR on it moves.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Hold {
    #[serde(default)]
    pub on: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    /// Each open PR's last commit when the hold was placed.
    #[serde(default, deserialize_with = "or_empty")]
    pub commits: BTreeMap<String, Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// The commit a "fix CI" was started for.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CiFix {
    #[serde(default)]
    pub commit: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
}

/// The commits an agent was sent to address feedback on.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Addressing {
    #[serde(default, deserialize_with = "or_empty")]
    pub commits: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
}

/// A task's frontmatter.
///
/// A record may still hold one agent in `mux`, `agent` and `agentSession`,
/// and a second reviewer in `reviewer`. Reading folds those into `agents`,
/// and writing emits only the list.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(remote = "Self", rename_all = "camelCase")]
pub struct Front {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<String>,
    /// Further worktrees, one for each extra repo a launched task covers.
    #[serde(default, deserialize_with = "or_empty", skip_serializing_if = "Vec::is_empty")]
    pub worktrees: Vec<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fix_location: Option<String>,
    /// The task's agents, the lead first.
    #[serde(default, deserialize_with = "or_empty", skip_serializing_if = "Vec::is_empty")]
    pub agents: Vec<Agent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub r#loop: Option<Loop>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<Request>,
    /// Review verdicts by PR ref.
    #[serde(default, deserialize_with = "or_empty", skip_serializing_if = "BTreeMap::is_empty")]
    pub reviews: BTreeMap<String, Review>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold: Option<Hold>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ci_fix: Option<CiFix>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub addressing: Option<Addressing>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feedback_dismissed_at: Option<String>,
    /// A task with no issue or ticket behind it.
    #[serde(default, deserialize_with = "flag", skip_serializing_if = "is_false")]
    pub adhoc: bool,
    #[serde(default, deserialize_with = "or_empty", skip_serializing_if = "Vec::is_empty")]
    pub repos: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
    /// Last, so a record reads lifecycle first and its refs after.
    #[serde(default, deserialize_with = "or_empty")]
    pub refs: Vec<Ref>,
}

impl Serialize for Front {
    fn serialize<S: Serializer>(&self, ser: S) -> Result<S::Ok, S::Error> {
        Front::serialize(self, ser)
    }
}

impl<'de> Deserialize<'de> for Front {
    fn deserialize<D: Deserializer<'de>>(de: D) -> Result<Self, D::Error> {
        let mut front = Front::deserialize(de)?;
        front.fold_slots().map_err(serde::de::Error::custom)?;
        Ok(front)
    }
}

impl Front {
    /// Move the agent slots of an older record into the list: the task's own
    /// agent first, with its name and session, and the second reviewer after it.
    fn fold_slots(&mut self) -> Result<(), serde_json::Error> {
        fn taken<T: serde::de::DeserializeOwned>(extra: &mut Extra, key: &str) -> Result<Option<T>, serde_json::Error> {
            match extra.shift_remove(key) {
                None | Some(Value::Null) => Ok(None),
                Some(value) => serde_json::from_value(value).map(Some),
            }
        }
        let own = Agent {
            name: taken(&mut self.extra, "agent")?,
            mux: taken(&mut self.extra, "mux")?,
            session: taken(&mut self.extra, "agentSession")?,
            ..Agent::default()
        };
        let reviewer: Option<MuxBlock> = taken(&mut self.extra, "reviewer")?;
        let folded = [Some(own).filter(|agent| !agent.is_spent()), reviewer.map(Agent::in_terminal)];
        self.agents.splice(0..0, folded.into_iter().flatten());
        Ok(())
    }

    /// The lead agent, which is the first one listed.
    pub fn lead(&self) -> Option<&Agent> {
        self.agents.first()
    }

    /// The lead agent, listed first when the task has none yet.
    pub fn lead_mut(&mut self) -> &mut Agent {
        if self.agents.is_empty() {
            self.agents.push(Agent::default());
        }
        &mut self.agents[0]
    }

    /// The lead's terminal block, whether or not anything still answers for it.
    pub fn lead_block(&self) -> Option<&MuxBlock> {
        self.lead()?.mux.as_ref()
    }

    /// Every terminal block on the record, in list order.
    pub fn blocks(&self) -> impl Iterator<Item = &MuxBlock> {
        self.agents.iter().filter_map(|agent| agent.mux.as_ref())
    }

    /// Drop each agent nothing is known of. See [`Agent::is_spent`].
    pub fn forget_spent(&mut self) {
        self.agents.retain(|agent| !agent.is_spent());
    }

    pub fn status_is(&self, status: &str) -> bool {
        self.status == status
    }

    pub fn prs(&self) -> impl Iterator<Item = &Ref> {
        self.refs.iter().filter(|r| r.is_pr())
    }

    pub fn issues(&self) -> impl Iterator<Item = &Ref> {
        self.refs.iter().filter(|r| r.is_issue())
    }

    pub fn open_prs(&self) -> impl Iterator<Item = &Ref> {
        self.prs().filter(|r| r.is_open_pr())
    }

    /// The ref keys, in the order the record lists them.
    pub fn ref_keys(&self) -> Vec<String> {
        self.refs.iter().map(|r| r.r#ref.clone()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_keeps_what_it_does_not_know() {
        let yaml = "id: t-1\ntitle: x\nstatus: triaged\nmystery:\n  a: 1\nrefs:\n  - ref: github:o/r#1\n    kind: pr\n    theirs: false\n    pushedSinceReview: null\n    related: null\n    openThreads: 2\n    odd: yes\n";
        let front: Front = serde_yaml::from_str(yaml).unwrap();
        assert_eq!(front.extra["mystery"]["a"], 1);
        assert_eq!(front.refs[0].open_threads, 2);
        assert!(!front.refs[0].pushed_since_review);
        let again: Front = serde_yaml::from_str(&serde_yaml::to_string(&front).unwrap()).unwrap();
        assert_eq!(again, front);
    }

    #[test]
    fn a_record_in_the_old_shape_reads_as_a_list_of_agents() {
        let yaml = "id: t-1\ntitle: x\nstatus: running\nagent: tab-3\nagentSession:\n  kind: claude\n  id: 11111111-2222-4333-8444-555555555555\n  cwd: /w\nmux:\n  driver: tmux\n  session: t-1\n  action: work\nreviewer:\n  driver: herdr\n  kind: codex\n  paneId: w1:p2\n  action: review\nrefs: []\n";
        let front: Front = serde_yaml::from_str(yaml).unwrap();
        let [lead, second] = front.agents.as_slice() else { panic!("two agents, got {:?}", front.agents) };
        assert_eq!(lead.name.as_deref(), Some("tab-3"));
        assert_eq!(lead.terminal().and_then(|b| b.field("session")), Some("t-1"));
        assert_eq!(lead.session.as_ref().and_then(|s| s.cwd.as_deref()), Some("/w"));
        assert_eq!(second.terminal().and_then(|b| b.kind.as_deref()), Some("codex"));
        assert_eq!((second.name.as_deref(), second.has_session()), (None, false));
        assert!(front.extra.is_empty(), "the old keys are gone: {:?}", front.extra);

        let written = serde_yaml::to_string(&front).unwrap();
        for old in ["\nmux:", "\nreviewer:", "\nagent:", "\nagentSession:"] {
            assert!(!written.contains(old), "{old} is written no more:\n{written}");
        }
        assert!(written.contains("\nagents:\n- name: tab-3\n"), "{written}");
        let again: Front = serde_yaml::from_str(&written).unwrap();
        assert_eq!(again, front);
    }

    #[test]
    fn an_old_record_with_only_a_session_keeps_it_on_its_lead() {
        let yaml = "id: t-1\nagentSession:\n  kind: claude\n  id: 11111111-2222-4333-8444-555555555555\n  cwd: /w\nmux: null\n";
        let front: Front = serde_yaml::from_str(yaml).unwrap();
        assert_eq!(front.agents.len(), 1);
        assert!(front.lead().is_some_and(|lead| lead.mux.is_none() && lead.has_session()));
        let bare: Front = serde_yaml::from_str("id: t-2\n").unwrap();
        assert!(bare.agents.is_empty());
    }

    #[test]
    fn an_agent_nothing_is_known_of_is_forgotten() {
        let named = Agent { name: Some("tab-3".into()), ..Agent::default() };
        let mut front = Front { agents: vec![Agent::default(), named.clone()], ..Front::default() };
        front.forget_spent();
        assert_eq!(front.agents, [named]);
    }

    #[test]
    fn a_mux_block_keeps_its_drivers_fields() {
        let yaml = "driver: orca\nterminal: term_1\npaneKey: a:b\nagent: t-1\nidleSince: 2026-01-01T00:00:00.000Z\n";
        let block: MuxBlock = serde_yaml::from_str(yaml).unwrap();
        assert_eq!(block.field("terminal"), Some("term_1"));
        assert_eq!(block.idle_since.as_deref(), Some("2026-01-01T00:00:00.000Z"));
        assert!(serde_yaml::to_string(&block).unwrap().contains("paneKey: a:b"));
    }
}
