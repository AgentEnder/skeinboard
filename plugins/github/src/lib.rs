//! Skeinboard's GitHub plugin: what GitHub says is yours, read through `gh`.
//!
//! The plugin is written against [`Host`], which is all it needs from the
//! machine: running `gh` and waiting before a retry. The board runs it as
//! WebAssembly, where the host is the board. The same code runs natively
//! under a test with a host that runs a program of the test's choosing.

mod actions;
mod comments;
mod gh;
mod github;
mod review;
#[cfg(target_arch = "wasm32")]
mod wasm;

use std::sync::LazyLock;

use anyhow::Result;
use chrono::{DateTime, NaiveDate};
use regex::Regex;
use skbd_plugin_api::{Action, Actor, Done, Heard, Manifest, Provider, Ref, Scanned, Scope, Spent};

pub use comments::{feedback_query, github_feedback, hear_github};
pub use gh::{Failed, Gh, Output, evidence, first_line, parse_answer, priced};
pub use github::*;

/// What the plugin needs from the machine.
pub trait Host {
    /// Run `gh` to its end and keep what it printed.
    fn gh(&self, args: &[String]) -> Result<Output, Failed>;
    /// Wait this many milliseconds before a retry.
    fn wait(&self, milliseconds: u64);
}

/// What this plugin says of itself.
pub fn manifest() -> Manifest {
    serde_json::from_str(include_str!("../plugin.json")).expect("plugin.json is a manifest")
}

/// A timestamp in milliseconds since the epoch.
pub fn parse_ms(text: &str) -> Option<i64> {
    let text = text.trim();
    DateTime::parse_from_rfc3339(text).ok().map(|d| d.timestamp_millis()).or_else(|| {
        let day = NaiveDate::parse_from_str(text, "%Y-%m-%d").ok()?;
        Some(day.and_hms_opt(0, 0, 0)?.and_utc().timestamp_millis())
    })
}

static GH_URL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)github\.com/([\w.-]+)/([\w.-]+)/(issues|pull)/(\d+)").expect("a valid pattern"));

/// The ref a GitHub URL addresses, with its kind. `/pull/` is the only thing
/// that tells a PR from an issue.
pub fn ref_of_url(url: &str) -> Option<Ref> {
    let gh = GH_URL.captures(url)?;
    let kind = if gh[3].eq_ignore_ascii_case("pull") { "pr" } else { "issue" };
    Some(Ref::new(format!("github:{}/{}#{}", &gh[1], &gh[2], &gh[4]), kind, Some(url)))
}

pub struct Github {
    pub gh: Gh,
    manifest: Manifest,
}

impl Github {
    pub fn new(host: impl Host + Send + 'static) -> Self {
        Github { gh: Gh::new(host), manifest: manifest() }
    }
}

impl Provider for Github {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn sweep(&mut self, scope: &Scope) -> Result<Scanned> {
        scan_github(&mut self.gh, scope.org.as_deref(), scope.limit)
    }

    fn fetch(&mut self, refs: &[String]) -> Result<Scanned> {
        fetch_refs(&mut self.gh, "lookup of refs", refs)
    }

    /// Four things only a second look tells: held CI, what a reviewer asked
    /// for, open threads, and failures in checks nobody requires.
    fn detail(&mut self, items: &mut [Ref]) -> Result<()> {
        mark_held(&mut self.gh, items)?;
        mark_asks(&mut self.gh, items)?;
        mark_threads(&mut self.gh, items)?;
        mark_optional(&mut self.gh, items)
    }

    fn heard(&mut self, items: &[Ref]) -> Result<Heard> {
        hear_github(&mut self.gh, items)
    }

    fn spent(&mut self) -> Spent {
        self.gh.take_spent()
    }

    fn allowance(&mut self) -> Option<serde_json::Value> {
        self.gh.allowance()
    }

    fn usage(&mut self) -> Vec<skbd_plugin_api::Plan> {
        self.gh.copilot().into_iter().collect()
    }
}

impl Actor for Github {
    fn act(&mut self, action: &Action) -> Result<Done> {
        actions::act(&self.gh, action)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A host for a test that reaches nothing.
    pub(crate) struct Never;

    impl Host for Never {
        fn gh(&self, _args: &[String]) -> Result<Output, Failed> {
            panic!("this test runs nothing")
        }

        fn wait(&self, _milliseconds: u64) {}
    }

    #[test]
    fn the_plugin_declares_itself() {
        let manifest = manifest();
        assert_eq!(manifest.refused(), None);
        assert_eq!(manifest.permissions.exec, ["gh"]);
        assert!(manifest.permissions.hosts.is_empty(), "github goes through gh, not HTTP");
    }

    #[test]
    fn a_url_names_an_issue_or_a_pr_and_nothing_else() {
        assert_eq!(ref_of_url("https://github.com/o/r/pull/7").unwrap().kind, "pr");
        assert_eq!(ref_of_url("https://github.com/o/r/issues/7").unwrap().r#ref, "github:o/r#7");
        assert_eq!(ref_of_url("https://github.com/o/r/discussions/7"), None);
    }
}
