//! A question an agent put to the person with `skbd ask-user`: what it asks,
//! the choices it offers, and what the person answered.
//!
//! Each ask is one file in `<store>/asks`. The agent's command waits on it,
//! and the board writes the answers into it.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use skbd_agents::agents::Adapter;
use skbd_store::model::Asker;
use skbd_store::store::{self, Store};

/// What the board puts before a waiting question, as the reason a task is yours.
pub const REASON: &str = "agent asks: ";

/// The most questions one ask holds, which is what Claude Code's own tool allows.
pub const MOST: usize = 4;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Choice {
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// One question, in the shape Claude Code's own question tool takes.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Question {
    pub question: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub header: Option<String>,
    /// The choices offered. With none, the answer is typed.
    pub options: Vec<Choice>,
    pub multi_select: bool,
}

/// The answer to one question: the choices picked, and anything typed.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Reply {
    pub picked: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

impl Reply {
    pub fn is_empty(&self) -> bool {
        self.picked.is_empty() && self.text.as_deref().is_none_or(|text| text.trim().is_empty())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Ask {
    pub id: String,
    /// The task of the agent asking.
    pub task: String,
    /// The built-in terminal the agent runs in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub term: Option<String>,
    /// The agent that asked, which the answer is for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<Asker>,
    pub asked_at: String,
    pub questions: Vec<Question>,
    /// One reply for each question, once the person has answered.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replies: Option<Vec<Reply>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub answered_at: Option<String>,
}

/// What a wait for an answer ended with.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    Answered(Box<Ask>),
    /// The board dismissed the question without an answer.
    Cancelled,
    /// Nobody answered in time. The question stays up, and a later answer goes to the agent as a message.
    TimedOut,
}

pub fn dir(store_dir: &Path) -> PathBuf {
    store_dir.join("asks")
}

fn file_of(store_dir: &Path, id: &str) -> PathBuf {
    dir(store_dir).join(format!("{id}.json"))
}

fn write(store_dir: &Path, ask: &Ask) -> Result<()> {
    std::fs::create_dir_all(dir(store_dir))?;
    let file = file_of(store_dir, &ask.id);
    // Written beside and moved into place, so a reader never sees half a file.
    let part = file.with_extension("part");
    std::fs::write(&part, serde_json::to_string_pretty(ask)?)?;
    std::fs::rename(&part, &file)?;
    Ok(())
}

pub fn read(store_dir: &Path, id: &str) -> Option<Ask> {
    serde_json::from_str(&std::fs::read_to_string(file_of(store_dir, id)).ok()?).ok()
}

/// The questions nobody has answered yet, oldest first.
pub fn waiting(store_dir: &Path) -> Vec<Ask> {
    let Ok(listed) = std::fs::read_dir(dir(store_dir)) else { return Vec::new() };
    let mut found: Vec<Ask> = listed
        .flatten()
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "json"))
        .filter_map(|entry| serde_json::from_str(&std::fs::read_to_string(entry.path()).ok()?).ok())
        .filter(|ask: &Ask| ask.replies.is_none() && !ask.id.is_empty())
        .collect();
    found.sort_by(|a, b| a.asked_at.cmp(&b.asked_at).then(a.id.cmp(&b.id)));
    found
}

/// Questions as JSON: `{"questions": [...]}` as Claude Code's tool takes them, or the list alone.
pub fn parse(text: &str) -> Result<Vec<Question>> {
    let value: Value =
        serde_json::from_str(text).map_err(|err| anyhow::anyhow!("the questions are not JSON: {err}"))?;
    let list = value.get("questions").cloned().unwrap_or(value);
    let questions: Vec<Question> =
        serde_json::from_value(list).map_err(|err| anyhow::anyhow!("the questions do not read: {err}"))?;
    Ok(questions)
}

/// Put questions to the person on behalf of a task's agent.
/// Note the agent that asked on a question that is up. Finding it takes a moment, so the
/// question is put up first. One already taken down is left alone.
pub fn note_asker(store_dir: &Path, id: &str, by: Asker) -> Result<()> {
    let Some(ask) = read(store_dir, id) else { return Ok(()) };
    write(store_dir, &Ask { by: Some(by), ..ask })
}

pub fn put(store_dir: &Path, task: &str, term: Option<&str>, questions: Vec<Question>) -> Result<Ask> {
    let questions: Vec<Question> = questions
        .into_iter()
        .map(|q| Question { question: q.question.trim().to_string(), ..q })
        .filter(|q| !q.question.is_empty())
        .collect();
    if questions.is_empty() {
        bail!("ask-user needs a question");
    }
    if questions.len() > MOST {
        bail!("ask-user takes at most {MOST} questions at once, and {} came", questions.len());
    }
    let stamp = store::time(Some(&store::now()));
    let ask = Ask {
        id: format!("q-{stamp}-{}", std::process::id()),
        task: task.to_string(),
        term: term.filter(|t| !t.is_empty()).map(str::to_string),
        by: None,
        asked_at: store::now(),
        questions,
        replies: None,
        answered_at: None,
    };
    write(store_dir, &ask)?;
    Ok(ask)
}

/// Record the person's answers, one reply for each question.
pub fn answer(store_dir: &Path, id: &str, replies: Vec<Reply>) -> Result<Ask> {
    let Some(mut ask) = read(store_dir, id) else { bail!("the question {id} is gone, so its agent stopped waiting") };
    if replies.len() != ask.questions.len() {
        bail!("{} question(s) want {} answer(s), and {} came", ask.id, ask.questions.len(), replies.len());
    }
    ask.replies = Some(replies);
    ask.answered_at = Some(store::now());
    write(store_dir, &ask)?;
    // The agent that asked takes the question down when it reads the answer.
    // This copy stays, so the board can show the answer to another agent.
    std::fs::create_dir_all(kept_dir(store_dir))?;
    std::fs::write(kept_dir(store_dir).join(format!("{}.json", ask.id)), serde_json::to_string_pretty(&ask)?)?;
    Ok(ask)
}

fn kept_dir(store_dir: &Path) -> PathBuf {
    store_dir.join("answers")
}

/// A question the person answered, as the board recorded it.
pub fn answered(store_dir: &Path, id: &str) -> Option<Ask> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return None;
    }
    let ask: Ask =
        serde_json::from_str(&std::fs::read_to_string(kept_dir(store_dir).join(format!("{id}.json"))).ok()?).ok()?;
    (ask.id == id && ask.replies.is_some()).then_some(ask)
}

/// How an agent passes an answer on as the person's own words.
pub fn cite(id: &str) -> String {
    format!(
        "To pass this answer to another task's agent as the person's own words: skbd tell <task> \"...\" --cite {id}"
    )
}

/// Take a question down. An agent still waiting on it is told it was cancelled.
pub fn discard(store_dir: &Path, id: &str) {
    let _ = std::fs::remove_file(file_of(store_dir, id));
}

/// Wait until the person answers, the question is taken down, or `limit` runs out.
pub fn wait(store_dir: &Path, id: &str, limit: Duration) -> Outcome {
    let began = Instant::now();
    loop {
        match read(store_dir, id) {
            None if !file_of(store_dir, id).exists() => return Outcome::Cancelled,
            Some(ask) if ask.replies.is_some() => {
                discard(store_dir, id);
                return Outcome::Answered(Box::new(ask));
            }
            _ => {}
        }
        if began.elapsed() >= limit {
            return Outcome::TimedOut;
        }
        std::thread::sleep(Duration::from_millis(400));
    }
}

/// What an agent whose wait ran out is told about the question it left behind.
const LATER: &str = "The question stays on the board. An answer given later is sent to you as a message.";

/// What the agent is told. The first line is the outcome, and each question follows with its answer.
pub fn report(outcome: &Outcome) -> String {
    let ask = match outcome {
        Outcome::Cancelled => return "skbd ask-user: status=cancelled".to_string(),
        Outcome::TimedOut => return format!("skbd ask-user: status=timeout\n{LATER}"),
        Outcome::Answered(ask) => ask,
    };
    format!("skbd ask-user: status=answered\n{}", exchange(ask))
}

/// Each question with its answer, a blank line before each.
pub fn exchange(ask: &Ask) -> String {
    let mut out = Vec::new();
    let replies = ask.replies.clone().unwrap_or_default();
    for (question, reply) in ask.questions.iter().zip(replies) {
        out.push(String::new());
        out.push(format!("Q: {}", question.question));
        if !reply.picked.is_empty() {
            out.push(format!("A: {}", reply.picked.join("; ")));
        }
        match reply.text.as_deref().map(str::trim).filter(|text| !text.is_empty()) {
            Some(text) => {
                let mut lines = text.lines();
                out.push(format!("A (typed): {}", lines.next().unwrap_or_default()));
                out.extend(lines.map(|line| format!("    {line}")));
            }
            None if reply.picked.is_empty() => out.push("A: (no answer)".to_string()),
            None => {}
        }
    }
    out.join("\n")
}

/// The task whose agent runs in a built-in terminal.
pub fn task_of_term(store: &Store, term: &str) -> Option<String> {
    let runs = |rec: &store::Record| {
        rec.front.as_ref().is_some_and(|front| front.blocks().any(|block| block.field("term") == Some(term)))
    };
    store.list(false).into_iter().find(runs).map(|rec| rec.id)
}

/// What an agent's hook answers when the agent reaches for its own question
/// tool in a task's terminal: a refusal that names the command to run instead.
/// The agent's plugin reads the event and words the refusal its way. The
/// questions are saved to a file in `scratch`, so the agent does not retype them.
/// `None` lets the tool go ahead.
pub fn refusal(agent: &dyn Adapter, event: &str, skbd: &str, scratch: &Path) -> Option<String> {
    let asking = agent.asking(event)?;
    let saved = Some(&asking.questions)
        .filter(|input| parse(&input.to_string()).is_ok_and(|q| !q.is_empty()))
        .and_then(|input| {
            let file = scratch.join(format!("skbd-ask-{}.json", store::time(Some(&store::now()))));
            std::fs::write(&file, serde_json::to_string_pretty(input).ok()?).ok()?;
            Some(file)
        });
    let run = match saved {
        Some(file) => format!(
            "Your questions were saved to {file}. Run `{skbd} ask-user --json {file}`",
            file = file.to_string_lossy().replace(std::path::MAIN_SEPARATOR, "/")
        ),
        None => format!(
            "Run `{skbd} ask-user \"<question>\" --option \"<label>: <what it means>\"`, with one --option for each choice,"
        ),
    };
    agent.turn_away(&format!(
        "{} is turned off in a Skeinboard terminal, because the person answers questions in the board. \
         {run} as a background command (run_in_background: true), then end your turn. \
         The command exits when the person answers, and its output holds the answers. \
         Do not ask the same thing in plain text instead.",
        asking.tool
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn questions() -> Vec<Question> {
        parse(
            r#"{"questions":[
                {"question":"Which base?","header":"Base","multiSelect":false,
                 "options":[{"label":"master","description":"the default"},{"label":"release"}]},
                {"question":"Anything to skip?","options":[]}
            ]}"#,
        )
        .unwrap()
    }

    #[test]
    fn an_answer_reaches_whoever_waits() {
        let tmp = tempfile::tempdir().unwrap();
        let ask = put(tmp.path(), "t-1", Some("term-1"), questions()).unwrap();
        assert_eq!(waiting(tmp.path()).len(), 1);
        assert_eq!(ask.questions[0].options[0].description.as_deref(), Some("the default"));

        assert!(answer(tmp.path(), &ask.id, Vec::new()).is_err(), "each question wants a reply");
        let replies = vec![
            Reply { picked: vec!["master".into()], text: None },
            Reply { picked: Vec::new(), text: Some("the e2e suite\nit is slow".into()) },
        ];
        answer(tmp.path(), &ask.id, replies).unwrap();
        assert!(waiting(tmp.path()).is_empty());

        let outcome = wait(tmp.path(), &ask.id, Duration::from_secs(5));
        assert_eq!(
            report(&outcome),
            [
                "skbd ask-user: status=answered",
                "",
                "Q: Which base?",
                "A: master",
                "",
                "Q: Anything to skip?",
                "A (typed): the e2e suite",
                "    it is slow",
            ]
            .join("\n")
        );

        // The answer outlives the question, for the board to show another agent.
        assert!(read(tmp.path(), &ask.id).is_none());
        let kept = answered(tmp.path(), &ask.id).unwrap();
        assert!(kept.answered_at.is_some() && exchange(&kept).contains("Q: Which base?\nA: master"));
        assert!(answered(tmp.path(), "../asks/x").is_none() && answered(tmp.path(), "q-none").is_none());
        assert!(!file_of(tmp.path(), &ask.id).exists(), "an answer that was read is cleared away");
    }

    #[test]
    fn a_question_nobody_answers_times_out_or_is_cancelled() {
        let tmp = tempfile::tempdir().unwrap();
        let ask = put(tmp.path(), "t-1", None, questions()).unwrap();
        let late = report(&wait(tmp.path(), &ask.id, Duration::ZERO));
        assert_eq!(late.lines().next(), Some("skbd ask-user: status=timeout"));
        assert_eq!(waiting(tmp.path()).len(), 1, "the question outlives the wait, so it can still be answered");
        discard(tmp.path(), &ask.id);
        assert_eq!(report(&wait(tmp.path(), &ask.id, Duration::from_secs(5))), "skbd ask-user: status=cancelled");
        assert!(put(tmp.path(), "t-1", None, vec![Question::default()]).is_err());
    }

    #[test]
    fn claudes_own_question_tool_is_turned_away_with_the_command_to_run() {
        let tmp = tempfile::tempdir().unwrap();
        let event = |tool: &str| {
            json!({ "hook_event_name": "PreToolUse", "tool_name": tool,
                    "tool_input": { "questions": [{ "question": "Which base?", "options": [{ "label": "master" }] }] } })
            .to_string()
        };
        let claude = skbd_agents::agents::Claude::at(tmp.path());
        assert_eq!(refusal(&claude, &event("Bash"), "skbd", tmp.path()), None);
        assert_eq!(refusal(&claude, "not json", "skbd", tmp.path()), None);

        let told: Value =
            serde_json::from_str(&refusal(&claude, &event("AskUserQuestion"), "/bin/skbd", tmp.path()).unwrap())
                .unwrap();
        let decision = &told["hookSpecificOutput"];
        assert_eq!(decision["permissionDecision"], "deny");
        let reason = decision["permissionDecisionReason"].as_str().unwrap();
        // The questions are kept, so the command the agent runs asks the same thing.
        let saved = std::fs::read_dir(tmp.path()).unwrap().flatten().next().unwrap().path();
        assert!(
            reason.contains(
                &format!("/bin/skbd ask-user --json {}", saved.display()).replace(std::path::MAIN_SEPARATOR, "/")
            ),
            "{reason}"
        );
        assert_eq!(parse(&std::fs::read_to_string(saved).unwrap()).unwrap()[0].question, "Which base?");
    }
}
