//! The contract between Skeinboard and its plugins.
//!
//! A plugin declares what it can do in a [`Manifest`] and what it needs from
//! the machine in [`Permissions`]. The board calls it once per capability
//! with a request from this crate and reads back a response from this crate.
//! Every request and response is JSON, so a plugin in any language can speak
//! it.
//!
//! Linking work across providers is the board's job. A plugin reports its
//! own items, the links its own system records between them, and what an id
//! of its own looks like. The board finds one provider's ids in another's
//! text.

pub mod agent;
pub mod hook;
pub mod item;
pub mod review;
pub mod sessions;

use std::collections::BTreeMap;

use anyhow::Result;
use serde::{Deserialize, Serialize};

pub use item::{FeedbackItem, Ref};

/// One thing a plugin can do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Capability {
    /// Fetch the person's open pull requests or merge requests.
    Changes,
    /// Fetch the issues or tickets assigned to the person.
    Issues,
    /// Merge a change, mark it ready, or approve its held CI.
    ChangeActions,
    /// Close an issue.
    IssueActions,
    /// Start, resume and read the sessions of a coding agent.
    Agent,
    /// Put a hook of the board's into another program, which `skbd hooks` asks for by the plugin's name.
    Hooks,
}

/// What a plugin may reach on the machine. The host gives it nothing else.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Permissions {
    /// Hosts it may send HTTP requests to, such as `api.linear.app`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hosts: Vec<String>,
    /// Programs it may run, by name, such as `gh`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub exec: Vec<String>,
    /// Directories it may read under. A leading `~` is the person's home.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub read: Vec<String>,
    /// Files it may write, each named whole. It may read them too.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub write: Vec<String>,
    /// Environment variables it may read, such as `LINEAR_TOKEN`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub env: Vec<String>,
}

/// One way an id of a provider's is written in text.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Written {
    /// A regular expression that matches the id, bare or as a link.
    pub find: String,
    /// The id a match stands for, with `$1` for a group, such as `$1#$2`.
    /// The whole match when empty.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub id: String,
    /// `pr` when what the pattern finds is a change. An issue otherwise.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub kind: String,
}

/// One way to slice a provider's items in the filter menu, read from an id.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Facet {
    /// Its name in settings, such as `repo`. Two providers that use one key share a section.
    pub key: String,
    /// The heading of its section.
    pub title: String,
    /// A regular expression over the id, without the prefix. An id it does
    /// not match has no value here.
    pub find: String,
    /// The value a match stands for, with `$1` for a group. `$1` when empty.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub value: String,
    /// The key of the facet its values sit under, as a repository sits under
    /// its organization.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub under: Option<String>,
}

/// What an id of a provider's looks like, so the board can find one in text
/// another provider holds.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ids {
    /// What comes before the colon in a ref, such as `linear` in `linear:NXC-12`.
    pub prefix: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub written: Vec<Written>,
    /// The ways the board's filter menu can slice this provider's items.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub facets: Vec<Facet>,
}

/// What a plugin says of itself.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Manifest {
    pub name: String,
    pub version: String,
    /// The version of this contract it was built against.
    pub api: u32,
    pub capabilities: Vec<Capability>,
    pub permissions: Permissions,
    /// Left out by a plugin that reports no items, such as an agent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ids: Option<Ids>,
    /// What the person can change about it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub settings: Vec<Setting>,
}

/// One setting a plugin lets the person change. The board saves it under the
/// plugin's name, shows it in the settings window, and hands the plugin its
/// value as config.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Setting {
    /// Its name under the plugin's own, so `limit` of `linear` is saved as `linear.limit`.
    pub key: String,
    /// `text`, `number` or `boolean`. Text when empty.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub kind: String,
    /// What it is when the person set nothing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<serde_json::Value>,
    /// One line on what it is for.
    pub about: String,
    /// An environment variable that overrides it. Its name starts with `SKBD_`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
    /// The program under `exec` this setting names the file of.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub program: Option<String>,
}

impl Setting {
    /// Why the board will not take this setting, or `None` when it will.
    fn refused(&self, exec: &[String]) -> Option<String> {
        let key = &self.key;
        let plain = key.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
            && key.chars().all(|c| c.is_ascii_alphanumeric());
        if !plain {
            return Some(format!("its setting {key:?} is not one word of letters and digits"));
        }
        let fits = match (self.kind.as_str(), &self.default) {
            ("" | "text" | "number" | "boolean", None) => true,
            ("" | "text", Some(default)) => default.is_string(),
            ("number", Some(default)) => default.is_number(),
            ("boolean", Some(default)) => default.is_boolean(),
            _ => return Some(format!("its setting {key} is of kind {:?}, not text, number or boolean", self.kind)),
        };
        if !fits {
            return Some(format!("its setting {key} has a default that is not of its kind"));
        }
        if self.env.as_ref().is_some_and(|env| !env.starts_with("SKBD_")) {
            return Some(format!("its setting {key} reads a variable that does not start with SKBD_"));
        }
        match &self.program {
            Some(program) if !exec.contains(program) => {
                Some(format!("its setting {key} names the program {program}, which it does not ask to run"))
            }
            _ => None,
        }
    }
}

/// The version of the contract in this crate.
pub const API: u32 = 1;

/// An error that stops the sweep, with what the failed step saw.
///
/// Any other error from a provider costs only that provider's items, and the
/// sweep goes on. A provider answers with this when going on would hide a
/// broken setup behind a board that looks complete. `detail` is printed
/// under the message, one line each, so the board's log can diagnose it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Failure {
    /// The step that failed, or nothing when the message says it all.
    pub step: String,
    pub message: String,
    #[serde(default)]
    pub detail: Vec<String>,
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Failure {}

/// An error that names the step that failed.
pub fn failure(step: &str, message: impl Into<String>, detail: Vec<String>) -> Failure {
    Failure { step: step.to_string(), message: message.into(), detail }
}

/// What starts the text of a [`Failure`] that crosses out of a plugin.
const CARRIED: &str = "skbd-failure:";

impl Failure {
    /// The failure as the text of a plugin's error, which is all a plugin can raise.
    pub fn carried(&self) -> String {
        format!("{CARRIED}{}", serde_json::to_string(self).unwrap_or_default())
    }

    /// The failure a plugin's error text carries, when it carries one.
    pub fn read(text: &str) -> Option<Failure> {
        serde_json::from_str(text.trim().strip_prefix(CARRIED)?).ok()
    }
}

/// An error as a plugin raises it, so a [`Failure`] in it reaches the board whole.
pub fn raised(err: anyhow::Error) -> anyhow::Error {
    match err.downcast_ref::<Failure>() {
        Some(failure) => anyhow::anyhow!(failure.carried()),
        None => err,
    }
}

/// What is left of a provider's allowance, as one of its answers gave it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Allowance {
    pub limit: i64,
    pub remaining: i64,
    /// When the allowance is full again, in seconds since the epoch.
    pub reset: f64,
}

/// What a provider's calls cost against an allowance its system meters.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Spent {
    /// Each step's cost, in the system's own points.
    #[serde(default)]
    pub steps: Vec<(String, i64)>,
    /// The allowance as each answer gave it.
    #[serde(default)]
    pub left: Vec<Allowance>,
}

impl Manifest {
    pub fn can(&self, capability: Capability) -> bool {
        self.capabilities.contains(&capability)
    }

    /// Why the board cannot load this plugin, or `None` when it can.
    pub fn refused(&self) -> Option<String> {
        if self.name.is_empty() {
            return Some("it has no name".to_string());
        }
        // The name is the directory the plugin is installed in.
        if !self.name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') {
            return Some(format!("its name {:?} holds more than lowercase letters, digits and dashes", self.name));
        }
        if self.api != API {
            return Some(format!("it speaks version {} of the plugin contract, and this board speaks {API}", self.api));
        }
        if self.capabilities.is_empty() {
            return Some("it declares no capability".to_string());
        }
        if let Some(why) = self.settings.iter().find_map(|setting| setting.refused(&self.permissions.exec)) {
            return Some(why);
        }
        let reports = self.can(Capability::Changes) || self.can(Capability::Issues);
        match &self.ids {
            Some(ids) if ids.prefix.is_empty() => Some("its ids have no prefix".to_string()),
            None if reports => Some("it reports items and does not say what its ids look like".to_string()),
            _ => None,
        }
    }
}

/// How much of the person's work a sweep covers.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Scope {
    /// The one organisation or group to stay inside, when the person set one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub org: Option<String>,
    /// The most items to answer with per kind.
    pub limit: i64,
}

/// Items, and the links their own system records between them.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Scanned {
    pub items: Vec<Ref>,
    /// Pairs of refs that belong to one piece of work, such as a PR and the issue it closes.
    pub edges: Vec<(String, String)>,
    /// An item's own text by its ref, for the board to search for other providers' ids
    /// and to quote in a brief. It is kept out of the item, which becomes frontmatter.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub texts: BTreeMap<String, String>,
    /// What was said on an item, as one text by its ref, when the answer read it.
    /// An item that was read has an entry even when nobody has commented.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub comments: BTreeMap<String, String>,
    /// Things the person should know about this answer, such as a part that was skipped.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

impl Scanned {
    /// Take in another answer. An item both hold keeps its place and takes the later reading.
    pub fn absorb(&mut self, later: Scanned) {
        for item in later.items {
            match self.items.iter_mut().find(|had| had.r#ref.eq_ignore_ascii_case(&item.r#ref)) {
                Some(had) => *had = item,
                None => self.items.push(item),
            }
        }
        self.edges.extend(later.edges);
        self.texts.extend(later.texts);
        self.comments.extend(later.comments);
        self.notes.extend(later.notes);
    }
}

/// What other people said on some items.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Heard {
    /// The comments and reviews on an item, by its ref. An item the provider
    /// could not read is left out, and the board keeps what it had.
    pub said: BTreeMap<String, Vec<FeedbackItem>>,
    /// The same as one text per item, for a brief to quote, when the provider keeps one.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub texts: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

/// Something to do to one item.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "kebab-case")]
pub enum Action {
    /// Merge a change. A dry run reads what would be merged and merges nothing.
    Merge {
        r#ref: String,
        #[serde(default)]
        dry_run: bool,
    },
    /// Take a change out of draft.
    Ready { r#ref: String },
    /// Let the CI of somebody else's change run.
    ApproveCi { r#ref: String },
    /// Close an issue, with why and a comment for its reporter.
    Close { r#ref: String, reason: String, comment: String },
    /// Read the threads on a change's code. The answer is a [`review::Discussion`] in the fact `discussion`.
    Discuss { r#ref: String },
    /// Post one review with all its comments and replies. It is refused when the
    /// change is no longer at `commit`. The fact `threads` lists the ids of the
    /// new threads in the order they were given.
    Review {
        r#ref: String,
        commit: String,
        event: review::Event,
        body: String,
        threads: Vec<review::NewThread>,
        replies: Vec<review::NewReply>,
    },
    /// Resolve a thread on a change.
    Resolve { r#ref: String, thread: String },
    /// Open a change from a branch that is pushed. The fact `url` is its page.
    Open {
        /// The repository to open it in, such as `github:owner/repo`.
        r#in: String,
        head: String,
        base: String,
        title: String,
        body: String,
        draft: bool,
    },
}

impl Action {
    pub fn target(&self) -> &str {
        match self {
            Action::Merge { r#ref, .. }
            | Action::Ready { r#ref }
            | Action::ApproveCi { r#ref }
            | Action::Close { r#ref, .. }
            | Action::Discuss { r#ref }
            | Action::Review { r#ref, .. }
            | Action::Resolve { r#ref, .. } => r#ref,
            Action::Open { r#in, .. } => r#in,
        }
    }

    /// The capability a plugin needs to take it.
    pub fn needs(&self) -> Capability {
        match self {
            Action::Close { .. } => Capability::IssueActions,
            _ => Capability::ChangeActions,
        }
    }
}

/// What an action came to.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Done {
    /// Why the provider did not take the action, when it looked and found it should not.
    /// A provider that could not be reached is an error, not this.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refused: Option<String>,
    /// Fields of the item to change in the record straight away, such as
    /// `{"state": "merged"}`. They hold whether the action was taken or
    /// refused. The next sweep confirms them.
    #[serde(skip_serializing_if = "serde_json::Map::is_empty")]
    pub set: serde_json::Map<String, serde_json::Value>,
    /// What the person is told of it, such as the commit a change merged at.
    #[serde(skip_serializing_if = "serde_json::Map::is_empty")]
    pub facts: serde_json::Map<String, serde_json::Value>,
}

impl Done {
    /// A fact as text, or nothing when it is absent.
    pub fn fact(&self, key: &str) -> String {
        self.facts.get(key).and_then(serde_json::Value::as_str).unwrap_or_default().to_string()
    }

    /// Change an item as `set` says. Fields the item does not have are kept in its extras.
    pub fn reflect(&self, item: &mut Ref) {
        if self.set.is_empty() {
            return;
        }
        let Ok(serde_json::Value::Object(mut fields)) = serde_json::to_value(&*item) else { return };
        fields.extend(self.set.clone());
        if let Ok(changed) = serde_json::from_value(serde_json::Value::Object(fields)) {
            *item = changed;
        }
    }
}

/// A source of issues, changes, or both. Asked only with [`Capability::Changes`]
/// or [`Capability::Issues`].
pub trait Provider {
    fn manifest(&self) -> &Manifest;

    /// Everything of the person's that is open.
    fn sweep(&mut self, scope: &Scope) -> Result<Scanned>;

    /// Exactly these refs, whoever they belong to and whatever state they are
    /// in. The board asks for an item that left a sweep's scope and for one a
    /// link names.
    fn fetch(&mut self, refs: &[String]) -> Result<Scanned>;

    /// Everything the provider holds for one task, given all of the task's
    /// items. A provider that records links to other providers' items looks
    /// those up here too, which is how a task finds a ticket its PR is
    /// attached to. Without more to say, it is a fetch of the provider's own.
    fn for_task(&mut self, items: &[Ref]) -> Result<Scanned> {
        let prefix =
            self.manifest().ids.as_ref().map(|ids| format!("{}:", ids.prefix.to_lowercase())).unwrap_or_default();
        let own: Vec<String> =
            items.iter().map(|item| item.r#ref.clone()).filter(|r| r.to_lowercase().starts_with(&prefix)).collect();
        self.fetch(&own)
    }

    /// Fill in what a sweep and a fetch leave out because it costs more to
    /// read, such as whether a change's CI is held. The board calls this once
    /// with every item it gathered, and a provider changes only its own.
    fn detail(&mut self, _items: &mut [Ref]) -> Result<()> {
        Ok(())
    }

    /// What other people said on these items, which are all the provider's
    /// own. The board asks only for an item that moved since it last read it.
    fn heard(&mut self, _items: &[Ref]) -> Result<Heard> {
        Ok(Heard::default())
    }

    /// What the provider's calls cost since this was last asked, for a system
    /// that meters them. The board logs it and shows what is left.
    fn spent(&mut self) -> Spent {
        Spent::default()
    }

    /// The system's own count of what is left, by counter, for one that
    /// meters its API: `{ "resources": { "graphql": { "limit", "remaining",
    /// "reset" } } }`. The board asks last, so a spent limit is still recorded.
    fn allowance(&mut self) -> Option<serde_json::Value> {
        None
    }

    /// What is left of the plans this system sells, where it can say.
    fn usage(&mut self) -> Vec<Plan> {
        Vec::new()
    }
}

/// What is left of a plan a person pays for, for a chip in the board's footer.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Plan {
    /// What the chip is called, such as `codex`.
    pub id: String,
    /// What a person calls the plan, such as `Codex`.
    pub title: String,
    /// The tier, such as `pro`.
    pub plan: Option<String>,
    pub unlimited: bool,
    pub limits: Vec<Limit>,
    /// When the numbers were true, where that is not when they were read.
    pub at: Option<String>,
}

/// One limit of a plan.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Limit {
    /// What the limit is on, such as `weekly` or `premium requests`.
    pub name: String,
    /// How much is used, as a percentage.
    pub used: f64,
    /// When it resets, as a timestamp.
    pub resets_at: Option<String>,
    /// When it resets, in the system's own words, where it gives no timestamp.
    pub resets: Option<String>,
    /// How many are left of how many, where the limit is a count.
    pub remaining: Option<f64>,
    pub entitlement: Option<f64>,
}

/// Something that acts on items. Asked only with the capability [`Action::needs`] names.
///
/// The board chooses the item and decides whether the action is allowed. The
/// provider checks the item against its own system once more and takes it.
pub trait Actor {
    fn act(&mut self, action: &Action) -> Result<Done>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_manifest_whose_settings_the_board_cannot_keep_is_refused() {
        let with = |setting: serde_json::Value| -> Option<String> {
            let mut manifest = serde_json::to_value(linear()).unwrap();
            manifest["permissions"]["exec"] = json!(["lin"]);
            manifest["settings"] = json!([setting]);
            serde_json::from_value::<Manifest>(manifest).unwrap().refused()
        };
        assert_eq!(with(json!({ "key": "limit", "kind": "number", "default": 100, "env": "SKBD_LIMIT" })), None);
        assert_eq!(with(json!({ "key": "bin", "default": "lin", "program": "lin" })), None);
        assert_eq!(with(json!({ "key": "on", "kind": "boolean", "default": true })), None);
        for (bad, why) in [
            (json!({ "key": "a.b" }), "not one word"),
            (json!({ "key": "" }), "not one word"),
            (json!({ "key": "k", "kind": "json" }), "not text, number or boolean"),
            (json!({ "key": "k", "kind": "number", "default": "many" }), "a default that is not of its kind"),
            (json!({ "key": "k", "default": 3 }), "a default that is not of its kind"),
            (json!({ "key": "k", "env": "LINEAR_TOKEN" }), "does not start with SKBD_"),
            (json!({ "key": "k", "program": "gh" }), "which it does not ask to run"),
        ] {
            let said = with(bad.clone()).unwrap_or_default();
            assert!(said.contains(why), "{bad}: {said}");
        }
    }

    fn linear() -> Manifest {
        serde_json::from_value(json!({
            "name": "linear",
            "version": "0.1.0",
            "api": 1,
            "capabilities": ["issues"],
            "permissions": { "hosts": ["api.linear.app"], "env": ["LINEAR_TOKEN"] },
            "ids": { "prefix": "linear", "written": [{ "find": "[A-Z][A-Z0-9]+-\\d+" }] }
        }))
        .unwrap()
    }

    #[test]
    fn a_manifest_says_what_a_plugin_can_do_and_reach() {
        let manifest = linear();
        assert!(manifest.can(Capability::Issues) && !manifest.can(Capability::Changes));
        assert_eq!(manifest.permissions.hosts, ["api.linear.app"]);
        assert!(manifest.permissions.exec.is_empty());
        assert_eq!(manifest.refused(), None);

        assert!(Manifest { api: 9, ..linear() }.refused().unwrap().contains("version 9"));
        assert!(Manifest { ids: None, ..linear() }.refused().unwrap().contains("ids"));
        let agent = Manifest { capabilities: vec![Capability::Agent], ids: None, ..linear() };
        assert_eq!(agent.refused(), None, "an agent reports no items");
    }

    #[test]
    fn an_action_names_its_target_and_the_capability_it_needs() {
        let close = json!({ "do": "close", "ref": "github:o/r#7", "reason": "completed", "comment": "Fixed in 23.1." });
        let close: Action = serde_json::from_value(close).unwrap();
        assert_eq!((close.target(), close.needs()), ("github:o/r#7", Capability::IssueActions));
        let merge = Action::Merge { r#ref: "github:o/r#8".into(), dry_run: false };
        assert_eq!(merge.needs(), Capability::ChangeActions);
        assert_eq!(
            serde_json::to_value(&merge).unwrap(),
            json!({ "do": "merge", "ref": "github:o/r#8", "dry_run": false })
        );
    }

    #[test]
    fn what_an_action_changed_is_written_onto_the_item() {
        let mut item =
            Ref { state: Some("open".into()), ci: Some("approval".into()), ..Ref::new("github:o/r#8", "pr", None) };
        let done: Done =
            serde_json::from_value(json!({ "set": { "state": "merged" }, "facts": { "commit": "abc1234" } })).unwrap();
        done.reflect(&mut item);
        assert_eq!((item.state.as_deref(), item.ci.as_deref()), (Some("merged"), Some("approval")));
        assert_eq!((done.fact("commit"), done.fact("absent")), ("abc1234".to_string(), String::new()));
    }

    #[test]
    fn a_later_answer_replaces_an_item_in_place() {
        let item = |r: &str, state: &str| Ref { state: Some(state.into()), ..Ref::new(r, "pr", None) };
        let mut all =
            Scanned { items: vec![item("github:o/r#1", "draft"), item("github:o/r#2", "open")], ..Scanned::default() };
        all.absorb(Scanned {
            items: vec![item("GitHub:o/r#1", "open"), item("github:o/r#3", "open")],
            ..Scanned::default()
        });
        let read: Vec<_> = all.items.iter().map(|i| (i.r#ref.as_str(), i.state.as_deref().unwrap())).collect();
        assert_eq!(read, [("GitHub:o/r#1", "open"), ("github:o/r#2", "open"), ("github:o/r#3", "open")]);
    }
}
