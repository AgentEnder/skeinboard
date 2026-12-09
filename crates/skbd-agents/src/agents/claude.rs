//! Claude Code. One transcript per session at
//! `~/.claude/projects/<project>/<session id>.jsonl`.

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::transcripts::{head, text_of, truthy, walk};
use super::{Adapter, ArgOpts, ID, Opening, Transcript};
use skbd_config::config;

/// The Claude Code adapter, reading transcripts under `root`.
#[derive(Clone, Debug)]
pub struct Claude {
    root: PathBuf,
}

impl Claude {
    /// Transcripts are under `SKBD_CLAUDE_PROJECTS`, else `~/.claude/projects`.
    pub fn new() -> Self {
        let root = std::env::var_os("SKBD_CLAUDE_PROJECTS")
            .map(PathBuf::from)
            .unwrap_or_else(|| config::home_dir().join(".claude").join("projects"));
        Claude { root }
    }

    pub fn at(root: impl Into<PathBuf>) -> Self {
        Claude { root: root.into() }
    }
}

impl Default for Claude {
    fn default() -> Self {
        Claude::new()
    }
}

fn with_settings(opts: &ArgOpts) -> Vec<String> {
    match opts.settings {
        Some(settings) if !settings.is_empty() => vec!["--settings".to_string(), settings.to_string()],
        _ => Vec::new(),
    }
}

impl Adapter for Claude {
    fn name(&self) -> &'static str {
        "claude"
    }

    fn bin(&self) -> &'static str {
        "claude"
    }

    /// Hooks passed as `--settings` report what the agent is doing.
    fn takes_settings(&self) -> bool {
        true
    }

    fn prompt_args(&self, prompt: &str, opts: &ArgOpts) -> Vec<String> {
        let mut args = with_settings(opts);
        args.push(prompt.to_string());
        args
    }

    /// `opts.prompt` is what the resumed session is told first.
    fn resume_args(&self, id: &str, opts: &ArgOpts) -> Vec<String> {
        let mut args = with_settings(opts);
        args.extend(["--resume".to_string(), id.to_string()]);
        args.extend(opts.prompt.filter(|p| !p.is_empty()).map(str::to_string));
        args
    }

    /// The session this process runs inside, when Claude started it.
    fn session_here(&self) -> Option<String> {
        std::env::var("CLAUDE_CODE_SESSION_ID").ok()
    }

    fn transcripts(&self) -> Vec<Transcript> {
        walk(&self.root, 1)
            .into_iter()
            .filter(|t| ID.is_match(&t.name))
            .map(|t| Transcript { id: t.name, file: t.file, born: t.born })
            .collect()
    }

    /// What was first said to a session, and where it ran.
    fn opening(&self, file: &Path) -> Opening {
        let lines = head(file);
        let first =
            lines.iter().find(|l| l.get("type").and_then(Value::as_str) == Some("user") && truthy(l.get("message")));
        Opening {
            prompts: first.map(|l| vec![text_of(l["message"].get("content"))]).unwrap_or_default(),
            cwd: lines.iter().find_map(|l| l.get("cwd").and_then(Value::as_str)).map(str::to_string),
        }
    }
}
