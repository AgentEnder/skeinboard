//! GitHub as a provider, in the shape a plugin has. The sweep asks it for
//! items through [`Provider`] and for nothing else of its own.

use std::sync::LazyLock;

use anyhow::Result;
use skbd_plugin_api::{API, Capability, Ids, Manifest, Permissions, Provider, Scanned, Scope, Written};

use super::gh::Gh;
use skbd_plugin_api::{Heard, Ref};

use super::feedback::hear_github;

use super::github::{fetch_refs, mark_asks, mark_held, mark_optional, mark_threads, scan_github};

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

/// GitHub, through the `gh` command line.
pub struct Github<'a> {
    gh: &'a mut Gh,
    /// What a lookup is for, which a failure quotes.
    what: &'a str,
}

/// What the built-in providers say of themselves.
pub fn manifests() -> [&'static Manifest; 1] {
    [&GITHUB]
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_built_in_providers_declare_themselves() {
        assert_eq!(GITHUB.refused(), None);
        assert_eq!(GITHUB.permissions.exec, ["gh"]);
        assert!(GITHUB.permissions.hosts.is_empty(), "github goes through gh, not HTTP");
    }
}
