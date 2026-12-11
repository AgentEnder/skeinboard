//! GitHub and Linear as providers, in the shape a plugin has. The sweep asks
//! them for items through [`Provider`] and for nothing else of theirs.

use std::sync::LazyLock;

use anyhow::Result;
use skbd_plugin_api::{API, Capability, Ids, Manifest, Permissions, Provider, Scanned, Scope, Written};

use super::gh::Gh;
use skbd_plugin_api::{Heard, Ref};

use super::feedback::{hear_github, hear_linear};

use super::github::{fetch_refs, mark_asks, mark_held, mark_optional, mark_threads, scan_github};
use super::linear::{Rechecked, recheck_linear, scan_linear};
use super::{Env, LinearScan};

fn strings(of: &[&str]) -> Vec<String> {
    of.iter().map(|s| (*s).to_string()).collect()
}

fn written(find: &str, id: &str) -> Written {
    Written { find: find.to_string(), id: id.to_string() }
}

static GITHUB: LazyLock<Manifest> = LazyLock::new(|| Manifest {
    name: "github".to_string(),
    version: env!("CARGO_PKG_VERSION").to_string(),
    api: API,
    capabilities: vec![Capability::Changes, Capability::Issues, Capability::ChangeActions, Capability::IssueActions],
    permissions: Permissions { exec: strings(&["gh"]), ..Permissions::default() },
    ids: Some(Ids {
        prefix: "github".to_string(),
        written: vec![
            written(r"\b[\w.-]+/[\w.-]+#\d+\b", ""),
            written(r"https://github\.com/([\w.-]+/[\w.-]+)/(?:issues|pull)/(\d+)", "$1#$2"),
        ],
    }),
});

static LINEAR: LazyLock<Manifest> = LazyLock::new(|| Manifest {
    name: "linear".to_string(),
    version: env!("CARGO_PKG_VERSION").to_string(),
    api: API,
    capabilities: vec![Capability::Issues],
    permissions: Permissions {
        hosts: strings(&["api.linear.app"]),
        env: strings(&["LINEAR_TOKEN"]),
        ..Permissions::default()
    },
    ids: Some(Ids { prefix: "linear".to_string(), written: vec![written(r"\b[A-Z][A-Z0-9]+-\d+\b", "")] }),
});

/// GitHub, through the `gh` command line.
pub struct Github<'a> {
    gh: &'a mut Gh,
    /// What a lookup is for, which a failure quotes.
    what: &'a str,
}

/// What the built-in providers say of themselves.
pub fn manifests() -> [&'static Manifest; 2] {
    [&GITHUB, &LINEAR]
}

impl<'a> Github<'a> {
    pub fn on(gh: &'a mut Gh) -> Self {
        Github { gh, what: "lookup of refs" }
    }

    pub fn asked(self, what: &'a str) -> Self {
        Github { what, ..self }
    }
}

impl Provider for Github<'_> {
    fn manifest(&self) -> &Manifest {
        &GITHUB
    }

    fn sweep(&mut self, scope: &Scope) -> Result<Scanned> {
        scan_github(self.gh, scope.org.as_deref(), scope.limit)
    }

    fn fetch(&mut self, refs: &[String]) -> Result<Scanned> {
        fetch_refs(self.gh, self.what, refs)
    }

    /// Four things only a second look tells: held CI, what a reviewer asked
    /// for, open threads, and failures in checks nobody requires.
    fn detail(&mut self, items: &mut [Ref]) -> Result<()> {
        mark_held(self.gh, items)?;
        mark_asks(self.gh, items)?;
        mark_threads(self.gh, items)?;
        mark_optional(self.gh, items)
    }

    fn heard(&mut self, items: &[Ref]) -> Result<Heard> {
        hear_github(self.gh, items)
    }
}

/// Linear, through its GraphQL API.
pub struct Linear<'a> {
    pub env: &'a Env,
    pub token: &'a str,
}

fn of_linear(scan: LinearScan) -> Scanned {
    // The scan keeps a ticket's text by its key, and the board asks for it by ref.
    let texts = scan.texts.into_iter().map(|(key, text)| (format!("linear:{key}"), text)).collect();
    Scanned { items: scan.items, edges: scan.edges, texts, notes: Vec::new() }
}

impl Provider for Linear<'_> {
    fn manifest(&self) -> &Manifest {
        &LINEAR
    }

    /// The limit is the scan's own setting for Linear, which the environment holds.
    fn sweep(&mut self, _scope: &Scope) -> Result<Scanned> {
        scan_linear(self.env, self.token).map(of_linear)
    }

    /// A ticket Linear could not answer for is a note, because the rest are still good.
    fn fetch(&mut self, refs: &[String]) -> Result<Scanned> {
        let Rechecked { found, failed } = recheck_linear(self.env, self.token, refs)?;
        let mut scanned = of_linear(found);
        if failed > 0 {
            scanned.notes.push(format!("{failed} could not be read"));
        }
        Ok(scanned)
    }

    fn heard(&mut self, items: &[Ref]) -> Result<Heard> {
        hear_linear(self.env, self.token, items)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_built_in_providers_declare_themselves() {
        for manifest in [&*GITHUB, &*LINEAR] {
            assert_eq!(manifest.refused(), None, "{}", manifest.name);
        }
        assert_eq!(GITHUB.permissions.exec, ["gh"]);
        assert!(GITHUB.permissions.hosts.is_empty(), "github goes through gh, not HTTP");
        assert_eq!(LINEAR.permissions.hosts, ["api.linear.app"]);
    }
}
