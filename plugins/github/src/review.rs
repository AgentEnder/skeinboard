//! Reading and writing the review of a pull request's code.
//!
//! A review is built as a pending one, which nobody else sees, and submitted
//! once it holds everything. The author is notified once.

use std::sync::LazyLock;

use anyhow::{Result, bail};
use regex::Regex;
use serde_json::{Value, json};
use skbd_plugin_api::Done;
use skbd_plugin_api::review::{Discussion, Event, NewReply, NewThread, Said, Thread};

use crate::actions::{gh_step, refused};
use crate::gh::Gh;

/// GitHub's own ids are letters, digits and a few marks, so one can go in a query as it is.
static NODE_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_=+/-]+$").expect("a valid pattern"));
static REPO: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^github:([A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+)$").expect("a valid pattern"));

/// The most comments sent in one call.
const AT_ONCE: usize = 20;
/// The most pages of threads read, at a hundred to the page.
const MOST_PAGES: usize = 10;

fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

fn node_id(id: &str) -> Result<&str> {
    if !NODE_ID.is_match(id) {
        bail!("{id:?} is not an id GitHub gave");
    }
    Ok(id)
}

/// One GraphQL call. Free text goes in `vars`, so none of it is read as part of the query.
fn ask(gh: &Gh, what: &str, query: &str, vars: &[(String, &str)]) -> Result<Value> {
    let query = format!("query={query}");
    let fields: Vec<String> = vars.iter().map(|(name, value)| format!("{name}={value}")).collect();
    let mut args = vec!["api", "graphql", "-f", &query];
    for field in &fields {
        args.extend(["-f", field]);
    }
    let said = gh_step(gh, what, &args)?;
    let Ok(answer) = serde_json::from_str::<Value>(&said) else { bail!("{what}: gh answered with something else") };
    if let Some(error) = answer["errors"][0]["message"].as_str() {
        bail!("{what}: {error}");
    }
    Ok(answer["data"].clone())
}

/// The pull request `repo#number`, asked for `fields`.
fn pull_query(repo: &str, number: &str, before: &str, fields: &str) -> String {
    let (owner, name) = repo.split_once('/').unwrap_or_default();
    format!(
        "query {{ {before} repository(owner: \"{owner}\", name: \"{name}\") {{ pullRequest(number: {number}) {{ {fields} }} }} }}"
    )
}

fn thread_of(node: &Value, head: &str) -> Thread {
    let line = |key: &str| node[key].as_u64().map(|line| line as usize);
    let said: Vec<Said> = list(&node["comments"]["nodes"])
        .iter()
        .map(|c| Said {
            id: text(&c["id"]),
            author: c["author"]["login"].as_str().unwrap_or("ghost").to_string(),
            at: text(&c["createdAt"]),
            body: text(&c["body"]),
        })
        .collect();
    let first = &node["comments"]["nodes"][0];
    // A thread whose lines changed since is only placed in the commit it was written on.
    let (lines, commit) = match line("line") {
        Some(last) => (Some((line("startLine").unwrap_or(last), last)), head.to_string()),
        None => {
            let last = line("originalLine");
            let lines = last.map(|last| (line("originalStartLine").unwrap_or(last), last));
            (lines, text(&first["originalCommit"]["oid"]))
        }
    };
    Thread {
        id: text(&node["id"]),
        url: first["url"].as_str().map(str::to_string),
        path: text(&node["path"]),
        lines: lines.filter(|_| node["subjectType"] != "FILE"),
        old_side: node["diffSide"] == "LEFT",
        commit,
        resolved: node["isResolved"] == true,
        outdated: node["isOutdated"] == true,
        said,
    }
}

/// Every thread on a pull request's code.
pub fn discuss(gh: &Gh, repo: &str, number: &str) -> Result<Done> {
    let mut found = Discussion::default();
    let mut after = String::new();
    for _ in 0..MOST_PAGES {
        let fields = format!(
            "headRefOid headRefName headRepository {{ nameWithOwner }}
            reviewThreads(first: 100{after}) {{
              pageInfo {{ hasNextPage endCursor }}
              nodes {{ id path line startLine originalLine originalStartLine diffSide subjectType isResolved isOutdated
                comments(first: 50) {{ nodes {{ id url createdAt body author {{ login }} originalCommit {{ oid }} }} }} }}
            }}"
        );
        let answer = ask(gh, "reading the threads", &pull_query(repo, number, "viewer { login }", &fields), &[])?;
        let pull = &answer["repository"]["pullRequest"];
        if pull.is_null() {
            bail!("{repo}#{number} is not a pull request GitHub shows you");
        }
        found.viewer = text(&answer["viewer"]["login"]);
        found.head = text(&pull["headRefOid"]);
        found.head_branch = text(&pull["headRefName"]);
        found.head_repo = text(&pull["headRepository"]["nameWithOwner"]);
        let threads = &pull["reviewThreads"];
        found.threads.extend(list(&threads["nodes"]).iter().map(|node| thread_of(node, &found.head)));
        let page = &threads["pageInfo"];
        let Some(cursor) = page["endCursor"].as_str().filter(|_| page["hasNextPage"] == true) else { break };
        after = format!(", after: \"{}\"", node_id(cursor)?);
    }
    let facts = [("discussion".to_string(), serde_json::to_value(found)?)].into_iter().collect();
    Ok(Done { facts, ..Done::default() })
}

/// One review to post.
pub struct Posting<'a> {
    pub commit: &'a str,
    pub event: Event,
    pub body: &'a str,
    pub threads: &'a [NewThread],
    pub replies: &'a [NewReply],
}

/// Post one review. When any part of it does not go in, the pending review is
/// deleted and nothing is posted.
pub fn post(gh: &Gh, repo: &str, number: &str, posting: &Posting) -> Result<Done> {
    let read = ask(gh, "reading the pull request", &pull_query(repo, number, "", "id headRefOid state"), &[])?;
    let pull = &read["repository"]["pullRequest"];
    if pull["state"] != "OPEN" {
        return Ok(refused(format!("{repo}#{number} is not open")));
    }
    if pull["headRefOid"].as_str() != Some(posting.commit) {
        return Ok(refused(format!("{repo}#{number} was pushed since you read it. Look at the new commits first")));
    }
    let id = text(&pull["id"]);
    let id = node_id(&id)?;
    let commit = node_id(posting.commit)?;
    let begun = ask(
        gh,
        "starting the review",
        &format!(
            "mutation {{ addPullRequestReview(input: {{ pullRequestId: \"{id}\", commitOID: \"{commit}\" }}) {{ pullRequestReview {{ id url }} }} }}"
        ),
        &[],
    )?;
    let review = &begun["addPullRequestReview"]["pullRequestReview"];
    let (review_id, url) = (text(&review["id"]), review["url"].clone());
    let review_id = node_id(&review_id)?;
    match fill(gh, review_id, posting) {
        Ok(threads) => {
            let facts = [("threads".to_string(), json!(threads)), ("url".to_string(), url)].into_iter().collect();
            Ok(Done { facts, ..Done::default() })
        }
        Err(err) => {
            let gone = ask(
                gh,
                "taking the review back",
                &format!(
                    "mutation {{ deletePullRequestReview(input: {{ pullRequestReviewId: \"{review_id}\" }}) {{ clientMutationId }} }}"
                ),
                &[],
            );
            match gone {
                Ok(_) => Err(err),
                Err(also) => bail!("{err}. A pending review is left on GitHub, because {also}"),
            }
        }
    }
}

/// Put every comment and reply in a pending review and submit it. The ids of the new threads come back in order.
fn fill(gh: &Gh, review: &str, posting: &Posting) -> Result<Vec<String>> {
    let mut ids = Vec::new();
    for some in posting.threads.chunks(AT_ONCE) {
        let mut vars: Vec<(String, &str)> = Vec::new();
        let mut calls = String::new();
        for (n, thread) in some.iter().enumerate() {
            vars.push((format!("p{n}"), &thread.path));
            vars.push((format!("b{n}"), &thread.body));
            let side = if thread.old_side { "LEFT" } else { "RIGHT" };
            let at = match thread.lines {
                None => "subjectType: FILE".to_string(),
                Some((first, last)) if first == last => format!("line: {last}, side: {side}"),
                Some((first, last)) => format!("startLine: {first}, startSide: {side}, line: {last}, side: {side}"),
            };
            calls.push_str(&format!(
                " t{n}: addPullRequestReviewThread(input: {{ pullRequestReviewId: \"{review}\", path: $p{n}, body: $b{n}, {at} }}) {{ thread {{ id }} }}"
            ));
        }
        let answer = ask(gh, "adding the comments", &mutation(&vars, &calls), &vars)?;
        for (n, thread) in some.iter().enumerate() {
            let id = text(&answer[format!("t{n}")]["thread"]["id"]);
            if id.is_empty() {
                bail!("GitHub took no comment on {}", thread.path);
            }
            ids.push(id);
        }
    }
    for some in posting.replies.chunks(AT_ONCE) {
        let mut vars: Vec<(String, &str)> = Vec::new();
        let mut calls = String::new();
        for (n, reply) in some.iter().enumerate() {
            vars.push((format!("b{n}"), &reply.body));
            calls.push_str(&format!(
                " r{n}: addPullRequestReviewThreadReply(input: {{ pullRequestReviewId: \"{review}\", pullRequestReviewThreadId: \"{}\", body: $b{n} }}) {{ comment {{ id }} }}",
                node_id(&reply.thread)?
            ));
        }
        ask(gh, "adding the replies", &mutation(&vars, &calls), &vars)?;
    }
    let event = match posting.event {
        Event::Approve => "APPROVE",
        Event::RequestChanges => "REQUEST_CHANGES",
        Event::Comment => "COMMENT",
    };
    let vars = [("body".to_string(), posting.body)];
    let submit = format!(
        " submitPullRequestReview(input: {{ pullRequestReviewId: \"{review}\", event: {event}, body: $body }}) {{ pullRequestReview {{ id }} }}"
    );
    ask(gh, "posting the review", &mutation(&vars, &submit), &vars)?;
    Ok(ids)
}

fn mutation(vars: &[(String, &str)], calls: &str) -> String {
    let named: Vec<String> = vars.iter().map(|(name, _)| format!("${name}: String!")).collect();
    format!("mutation({}) {{{calls} }}", named.join(", "))
}

/// Resolve one thread.
pub fn resolve(gh: &Gh, thread: &str) -> Result<Done> {
    let thread = node_id(thread)?;
    let call = format!(
        "mutation {{ resolveReviewThread(input: {{ threadId: \"{thread}\" }}) {{ thread {{ isResolved }} }} }}"
    );
    ask(gh, "resolving the thread", &call, &[])?;
    Ok(Done::default())
}

/// A pull request to open.
pub struct Opening<'a> {
    pub head: &'a str,
    pub base: &'a str,
    pub title: &'a str,
    pub body: &'a str,
    pub draft: bool,
}

/// Open a pull request from a branch that is on GitHub already.
pub fn open(gh: &Gh, target: &str, opening: &Opening) -> Result<Done> {
    let Some(named) = REPO.captures(target) else { bail!("{target} is not a GitHub repository") };
    let mut args = vec![
        "pr",
        "create",
        "--repo",
        &named[1],
        "--head",
        opening.head,
        "--base",
        opening.base,
        "--title",
        opening.title,
        "--body",
        opening.body,
    ];
    if opening.draft {
        args.push("--draft");
    }
    let said = gh_step(gh, "opening the pull request", &args)?;
    let Some(url) = said.lines().rev().map(str::trim).find(|line| line.starts_with("https://")) else {
        bail!("gh opened a pull request and did not say where");
    };
    Ok(Done { facts: [("url".to_string(), Value::from(url))].into_iter().collect(), ..Done::default() })
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::{Failed, Host, Output};

    /// A GitHub that answers each step by the words in its query, and keeps what it was asked.
    struct Fake {
        asked: Arc<Mutex<Vec<String>>>,
        broken: &'static str,
    }

    impl Host for Fake {
        fn gh(&self, args: &[String]) -> Result<Output, Failed> {
            let asked = args.join("\n");
            self.asked.lock().unwrap().push(asked.clone());
            let has = |what: &str| asked.contains(what);
            if !self.broken.is_empty() && has(self.broken) {
                return Ok(Output::ok(r#"{"errors":[{"message":"line must be part of the diff"}]}"#));
            }
            Ok(Output::ok(match () {
                () if has("addPullRequestReview(") => {
                    r#"{"data":{"addPullRequestReview":{"pullRequestReview":{"id":"PRR_1","url":"https://x/1"}}}}"#
                }
                () if has("addPullRequestReviewThread(") => {
                    r#"{"data":{"t0":{"thread":{"id":"T0"}},"t1":{"thread":{"id":"T1"}}}}"#
                }
                () if has("reviewThreads") => THREADS,
                () if has("headRefOid state") => {
                    r#"{"data":{"repository":{"pullRequest":{"id":"PR_1","headRefOid":"abc","state":"OPEN"}}}}"#
                }
                () if has("pr\ncreate") => "Warning: 1 uncommitted change\nhttps://github.com/o/r/pull/9\n",
                () => r#"{"data":{}}"#,
            }))
        }

        fn wait(&self, _milliseconds: u64) {}
    }

    const THREADS: &str = r#"{"data":{"viewer":{"login":"me"},"repository":{"pullRequest":{
        "headRefOid":"abc","headRefName":"work","headRepository":{"nameWithOwner":"them/r"},
        "reviewThreads":{"pageInfo":{"hasNextPage":false,"endCursor":"x"},"nodes":[
          {"id":"T7","path":"a.rs","line":9,"startLine":7,"diffSide":"RIGHT","subjectType":"LINE","isResolved":false,"isOutdated":false,
           "comments":{"nodes":[{"id":"C1","url":"https://x/c1","createdAt":"2026-01-01T00:00:00Z","body":"why","author":{"login":"rev"},"originalCommit":{"oid":"old"}}]}},
          {"id":"T8","path":"b.rs","line":null,"originalLine":3,"originalStartLine":null,"diffSide":"LEFT","subjectType":"LINE","isResolved":true,"isOutdated":true,
           "comments":{"nodes":[{"id":"C2","url":null,"createdAt":"2026-01-01T00:00:00Z","body":"hm","author":null,"originalCommit":{"oid":"old"}}]}}
        ]}}}}}"#;

    fn fake(broken: &'static str) -> (Gh, Arc<Mutex<Vec<String>>>) {
        let asked = Arc::default();
        (Gh::new(Fake { asked: Arc::clone(&asked), broken }), asked)
    }

    fn two() -> Vec<NewThread> {
        vec![
            NewThread { path: "a.rs".into(), lines: Some((3, 5)), old_side: false, body: "say \"why\"".into() },
            NewThread { path: "b.rs".into(), lines: None, old_side: false, body: "whole file".into() },
        ]
    }

    #[test]
    fn a_review_goes_out_as_one_with_its_comments_and_its_replies() {
        let (gh, asked) = fake("");
        let replies = [NewReply { thread: "T7".into(), body: "agreed".into() }];
        let threads = two();
        let posting = Posting {
            commit: "abc",
            event: Event::RequestChanges,
            body: "Close.",
            threads: &threads,
            replies: &replies,
        };
        let done = post(&gh, "o/r", "7", &posting).unwrap();
        assert_eq!(done.facts["threads"], json!(["T0", "T1"]));
        let asked = asked.lock().unwrap();
        assert_eq!(asked.len(), 5);
        assert!(!asked[1].contains("event"), "the review is pending until it holds everything");
        assert!(asked[2].contains("startLine: 3, startSide: RIGHT, line: 5, side: RIGHT"));
        assert!(asked[2].contains("subjectType: FILE"));
        assert!(asked[2].contains("\nb0=say \"why\""), "what was written is passed beside the query");
        assert!(asked[3].contains("pullRequestReviewId: \"PRR_1\", pullRequestReviewThreadId: \"T7\""));
        assert!(asked[4].contains("event: REQUEST_CHANGES") && asked[4].ends_with("body=Close."));
    }

    #[test]
    fn a_review_github_refuses_a_part_of_is_taken_back_whole() {
        let (gh, asked) = fake("addPullRequestReviewThread(");
        let threads = two();
        let posting = Posting { commit: "abc", event: Event::Comment, body: "", threads: &threads, replies: &[] };
        let err = post(&gh, "o/r", "7", &posting).unwrap_err().to_string();
        assert_eq!(err, "adding the comments: line must be part of the diff");
        let asked = asked.lock().unwrap();
        assert!(asked.last().unwrap().contains("deletePullRequestReview"));
        assert!(!asked.iter().any(|call| call.contains("submitPullRequestReview")));
    }

    #[test]
    fn a_pull_request_pushed_since_it_was_read_takes_no_review() {
        let (gh, asked) = fake("");
        let posting = Posting { commit: "old", event: Event::Approve, body: "", threads: &[], replies: &[] };
        assert!(post(&gh, "o/r", "7", &posting).unwrap().refused.unwrap().contains("pushed since"));
        assert_eq!(asked.lock().unwrap().len(), 1);
    }

    #[test]
    fn threads_are_placed_in_the_commit_their_lines_are_counted_in() {
        let done = discuss(&fake("").0, "o/r", "7").unwrap();
        let found: Discussion = serde_json::from_value(done.facts["discussion"].clone()).unwrap();
        assert_eq!((found.viewer.as_str(), found.head_repo.as_str()), ("me", "them/r"));
        let [open, gone] = &found.threads[..] else { panic!("two threads") };
        assert_eq!((open.lines, open.commit.as_str(), open.old_side), (Some((7, 9)), "abc", false));
        assert_eq!((gone.lines, gone.commit.as_str(), gone.old_side), (Some((3, 3)), "old", true));
        assert!(gone.resolved && gone.outdated);
        assert_eq!(gone.said[0].author, "ghost");
    }

    #[test]
    fn a_pull_request_is_opened_as_a_draft_when_it_is_one() {
        let (gh, asked) = fake("");
        let opening = Opening { head: "work", base: "main", title: "T", body: "B", draft: true };
        assert_eq!(open(&gh, "github:o/r", &opening).unwrap().fact("url"), "https://github.com/o/r/pull/9");
        assert!(asked.lock().unwrap()[0].ends_with("--draft"));
        assert!(open(&gh, "github:o/r#7", &opening).is_err());
    }

    #[test]
    fn an_id_that_is_not_one_never_reaches_a_query() {
        assert!(resolve(&fake("").0, "T\") { x } }").is_err());
    }
}
