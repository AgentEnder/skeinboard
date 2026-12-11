//! Claude Code. One transcript per session at
//! `~/.claude/projects/<project>/<session id>.jsonl`.

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::transcripts::{head, text_of, truthy, walk};
use super::{Adapter, ArgOpts, ID, Opening, Said, Transcript};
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

    /// Claude marks skill text, summaries and the notifications of its own
    /// background work apart from the turns somebody typed. A turn ends on the
    /// message whose stop reason is `end_turn`.
    fn said(&self, file: &Path) -> Vec<Said> {
        use std::io::BufRead;
        let Ok(file) = std::fs::File::open(file) else { return Vec::new() };
        let mut out = Vec::new();
        for line in std::io::BufReader::new(file).lines().map_while(Result::ok) {
            // Most lines are tool output, and some run to megabytes, so only a likely line is parsed.
            let (typed, ended) = (line.contains("\"type\":\"user\""), line.contains("\"stop_reason\":\"end_turn\""));
            if !typed && !ended {
                continue;
            }
            let Ok(l) = serde_json::from_str::<Value>(&line) else { continue };
            let agent = match l["type"].as_str() {
                // A session another program started has no origin on its prompts.
                Some("user") if matches!(l["origin"]["kind"].as_str(), Some("human") | None) => false,
                Some("assistant") if l["message"]["stop_reason"].as_str() == Some("end_turn") => true,
                _ => continue,
            };
            if truthy(l.get("isMeta")) || truthy(l.get("isSidechain")) || truthy(l.get("isCompactSummary")) {
                continue;
            }
            let text = match &l["message"]["content"] {
                Value::String(text) => text.clone(),
                Value::Array(blocks) => {
                    let texts = blocks.iter().filter(|b| b["type"].as_str() == Some("text"));
                    texts.filter_map(|b| b["text"].as_str()).collect::<Vec<_>>().join("\n")
                }
                _ => continue,
            };
            // A turn of tool results has no text, and Claude's own commands and interruptions are in tags or brackets.
            let own =
                !agent && (text.trim().is_empty() || text.starts_with('<') || text.starts_with("[Request interrupted"));
            if let (Some(at), false) = (l["timestamp"].as_str(), own) {
                out.push(Said { at: at.to_string(), agent, text });
            }
        }
        out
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
