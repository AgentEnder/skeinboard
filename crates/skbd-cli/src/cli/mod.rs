//! The task store's command line.
//!
//! One task is one piece of work, however many issues, tickets and pull
//! requests it spans. Agents and skills write through here, and the board
//! reads the same files.

mod agents;
mod comments;
mod edit;
mod github;
mod plugins;
mod ui;
mod view;

use std::collections::HashMap;

use anyhow::Result;
use skbd_ops::{Note, Ops, Summary};
use skbd_store::model::Ref;
use skbd_store::store::{self, Store};

/// The board's reading order. A terminal list is a to-do list, so `mine` leads
/// here even though the columns put it third.
const LANE_ORDER: &[&str] = &["ready", "mine", "reading", "active", "review", "community", "todo", "done", "broken"];

/// A lane's heading in a terminal, which is its name on the board.
fn heading(lane: &str) -> &'static str {
    match lane {
        "mine" => "YOUR MOVE",
        "active" => "IN MOTION",
        "ready" => "READY TO MERGE",
        "review" => "IN REVIEW",
        "community" => "WITH OTHERS",
        "reading" => "ON THE REVIEW BOARD",
        "todo" => "TO START",
        "done" => "DONE",
        _ => "UNREADABLE RECORDS",
    }
}

fn usage(store: &Store) -> String {
    format!(
        r#"Skeinboard keeps one card for the issues, tickets and PRs that make up one job.

  skbd                                  open the board; `skbd <command> --help` shows one command

  list   [--json] [--all] [--lane {lanes}]
                                        every live task, or one column's; --all adds the finished ones
  board  [--review] [--json [--full]]   grouped into the main board's columns, or with --review into the
                                        review board's; --full is the app's view
  needs-rebase [--json] [--all]         your PRs whose base moved; --all adds others'
  show   <id> [--json]                  one task, with its links, its file and its notes
  new    <url> [--title T] [--status S] [--confidence C] [--fixLocation F] [--rationale R]
                                        make a task from an issue, ticket or PR link
  set    <id> <status> [--note "..."]   change its status to {statuses}
  field  <id> --<key> <value> ...       change any of title, confidence, branch, worktree,
                                        session, sessionUrl, agent, note, fixLocation
  attach <id> <url> [--state S] [--title T]
                                        add an issue, ticket or PR to a task
  link   <id> <url>                     add a link to a task, and merge it with the task that holds what the link names;
                                        a task with an agent at work is the one that stays open
  split <id> <ref>                      give one of a task's refs a task of its own, and keep a sweep from folding it back
  detach <id> <ref>                     take an issue, ticket, PR or other link off a task
  note   <id> "text"                    append to the record body

  start  <id> [--agent A] [--branch B] [--worktree W] [--sessionUrl U]
                                        claim it: status running, stamped now
  finish <id> [--pr <url>] [--status S] [--note "..."]
                                        attach the PR and leave the lane
  request <id> <work|rebase|review|address> [--by W]
                                        queue it for whoever is draining
  request <id> --clear                  take a queued request back
  requests [--json]                     what the board has asked for
  take   [<id>] [--json]                claim the next request, clearing it

  launch "what to do" [--repos owner/a,owner/b] [--title "..."] [--agent claude|codex] [--focus] [--no-spawn] [--dry-run]
                                        a new task with no issue or ticket behind it, a worktree in
                                        each repo named, and an agent told what to do
  spawn  <id> [--action work|rebase|review|ask|address|fix|start] [--agent claude|codex] [--say=<text>] [--repos owner/a,owner/b] [--with <id>,<id>] [--focus] [--force] [--dry-run]
                                        put an agent on it, in a tab or session of its own;
                                        a live agent of the task is sent the job, and --force
                                        starts a fresh agent beside it; --role <name> names
                                        that agent and its tab <id>-<name>;
                                        --with merges other tasks into it, to be worked in one PR
  spawn  <id> --resume [--focus] [--dry-run]
                                        reopen its agent in the session it had; with none
                                        on record a fresh agent picks the task up
  review <pr link>... [--queue] [--focus] [--dry-run]
                                        a task and an agent reviewing each link, with the repo's
                                        /review-pr skill when it has one;
                                        --queue leaves opening the tabs to the board, three at a time
  focus  <id> [--agent <n>]             bring the agent of that task that needs you to the front:
                                        a blocked one, then an idle one, then a working one;
                                        --agent names one by its place in the task's list, from 1
  adopt  <id|url> [--driver <name>] [--force] [--clear [--agent <n>]]
                                        tie the terminal this is run in to a task, so focus finds it;
                                        a link nothing holds yet gets a task first;
                                        any other task tied to that terminal lets go of it;
                                        --clear lets the task's lead agent go, or the one --agent
                                        names, and leaves its tab open
  mux    [builtin|herdr|tmux|orca|<name>|auto]
                                        show which multiplexer hosts new agents, or choose one;
                                        auto goes by where the board was started
  agents [--json]                       every agent of every task with its open PRs, blocked first
  tell   <id|url|owner/repo#N> "message" [--file <path>] [--from <id>] [--cite <answer id>]
                                        send the agent on another task a message, named as from the task
                                        whose agent runs it; a task with no agent gets its agent back, or a
                                        fresh one, to read it; an agent waiting on an answer is left alone,
                                        and the message is kept in the task's record
  preview <file> [--title "..."] [--on-accept "..."] [--wait 4h]
                                        show the person a draft on the board and wait for their verdict.
                                        The first line printed is status=approved, changes, rejected,
                                        cancelled or timeout, and their notes follow, each under the
                                        lines of the draft it points at. --on-accept says what approving
                                        lets you do, and they see it as they decide
  ask-user "question" [--option "label: what it means"]... [--multi] [--header "..."] [--wait 4h]
  ask-user --json <file>                ask the person in the board and wait for the answer. A task's
                                        agent runs it. The first line printed is status=answered,
                                        cancelled or timeout, and each question follows with its answer.
  hooks [<plugin> [--remove]]           put a plugin's hook into the program it is for, or take it out. Alone,
                                        it lists the plugins that take one. An agent's hook has it report
                                        whether it is working, asking or idle. git's has the board read a
                                        task again as soon as its branch is pushed
  move [<id>...] [--agent <n>] [--to <driver>] [--force] [--dry-run]
                                        move agents to the chosen multiplexer, or the one named: each is ended
                                        where it is and its session resumed there. With no id, every agent.
                                        --agent moves one of a task's agents, by its place in the list.
                                        One that is working or blocked stays unless --force
  checkout <id>                         the directory its agent starts in; nothing is made
  worktree <id> [--dry-run]             print the task's worktree, making it when there is none;
                                        --dry-run says what it would make
  worktree <id> --repo <owner>/<repo> [--dry-run]
                                        make the task a worktree in another repo its fix needs, on the task's
                                        branch, record it on the task and print it
  worktree <id> --set <path> [--repo <owner>/<repo>] [--dry-run]
                                        record a worktree that exists as the task's, in place of the one it
                                        had; the old one is left on disk
  worktree list [--json]                every task's worktree, with its branch and whether it is still there
  cleanup [--dry-run] [--json]          close the agent tabs and remove the worktrees of finished tasks
  hold   <id> [--note "..."]            park it as waiting on the community;
                                        lapses when its PR gets a new commit
  release <id>                          take a held task back
  feedback <id> [--json] [--dismiss]    the comments that arrived after the PR's last push;
                                        --dismiss sets them aside as not review feedback
  prompt [<owner/repo|*> <brief> ["text" | --file <path> | --clear] [--extend | --replace]] [--json]
                                        your own instructions added to a repo's briefs; alone, lists them;
                                        --replace sends them in place of the brief, and --extend undoes that
  loop <id> on|off                      put an open PR you can push to through the review loop, or stop it
  auto-review <id> on|off               review its PR again each time it is pushed after changes were requested
  verdict <id> <passed|changes-needed> [--pr owner/repo#N] [--note "..."] [--draft <path>]
                                        what a review of its PR found, shown on the card
  comment <id> <path>[:<line>[-<line>]] "text" [--blocking] [--old] [--local] [--suggest <file>] [--pr owner/repo#N]
                                        file one finding on the lines of the task's PR it is about, for the
                                        person to read in the review pane. A path that ends in / is a folder.
                                        --old counts the lines before the change, --local in the worktree,
                                        and --suggest reads what the lines should be instead from a file
  comments <id> [--all] [--json]        the open comments on a task's changes; --all adds the resolved ones
  reply  <id>/<comment> "text" [--addressed] [--commit <sha>] [--needs-you]
                                        answer a comment in its thread. --addressed says it is dealt with and
                                        records the commit made for it; --needs-you says you cannot go on
                                        without an answer
  propose <id> --title "..." --body <file>
                                        the title and body for the PR the person is about to open
  ready  <id> [--pr owner/repo#N]       mark your draft PR ready for review on GitHub
  approve-ci <id> [--pr owner/repo#N]   approve the workflow runs held on somebody else's PR
  close-issue <id> --comment=<text> [--issue owner/repo#N] [--reason completed|"not planned"] [--dry-run]
                                        close the open issue of a task found not reproducible
  config [set <key> <value> | unset <key>] [--json]
                                        the settings in config.json and where each comes from
  config checkout <owner>/<repo> <dir>  name the directory a repo is checked out in
  config checkouts [--json]             each repo's checkout, and the others found on this machine by remote
  config base <owner>/<repo> <ref>      pin the ref a repo's new work is cut from
  config base <owner>/<repo> --unset    take the pin away, so the ref is what its remote has
  merge  <id> [--pr owner/repo#N] [--dry-run]
                                        squash-merge a PR that is approved, green and clean,
                                        with its title and body as the commit message

  ui [--theme <id>] [--rescan 5m] [--scan] [--no-spawn]
                                        open the board, a native app
  themes [--json]                       theme packs found on disk
  theme install <dir>                   validate a pack and copy it in

  plugins [--json]                      every plugin, built in or installed, with what each provides and may reach
  plugin create <name> [--dir <path>] [--sdk <path|git url>]
                                        write the source of a new plugin, in Rust, into a directory named for it;
                                        it builds as it is and reports issues from a file. --sdk builds it on the
                                        skbd-plugin-sdk crate in a directory or a git repository; without it the
                                        plugin needs no crate of Skeinboard's
  plugin add <dir|git url> [--build] [--force] [--only <name>]
                                        install every plugin in a folder or a git repository, each a folder holding
                                        plugin.json and plugin.wasm, and print what each may reach; --build compiles
                                        one that holds Rust source and no plugin.wasm, which runs its build scripts
                                        on this machine; --force replaces one of the same name
  plugin on <name> | plugin off <name>  turn a plugin on or off; one that is off is not loaded
  plugin remove <name>                  take an installed plugin out

  scan [--dry-run] [--task <id>]        refresh the store from every provider; `skbd scan --help` for its flags
  daemon [--json]                       the daemon's pid, and each agent in a built-in terminal with its state:
                                        working, blocked, idle, resumable or ended
  daemon start|stop|restart             any skbd command starts it when it is not running, and hands it the
                                        tokens it was run with. Stopping ends the terminals it hosts
  daemon reload                         the daemon becomes the skbd on disk and keeps its terminals open
  term list|open|attach|close           the daemon's terminals, from this terminal

  rm <id>                               delete the record
  prune                                 move finished records out of the live folder
  recover [--list]                      put each record in the folder its status calls for, after a hand edit
  watch  [--interval=N] [--once]        print a task when its status or column changes
  monitor [--interval=N]                the same, ending once no agent is working

  --version                             which skbd this is

Records live in {tasks} (the `store` setting). Journal: {events}.
Terminal statuses are {terminal}; everything else is live."#,
        lanes = store::LANES.join("|"),
        statuses = store::statuses().join(", "),
        tasks = store.tasks().display(),
        events = store.events().display(),
        terminal = store::TERMINAL.join(", "),
    )
}

/// What the usage text says about one command: each line that starts with it, and the deeper lines under those.
fn usage_of(usage: &str, cmd: &str) -> Option<String> {
    let mut found = Vec::new();
    let mut inside = false;
    for line in usage.lines() {
        if let Some(entry) = line.strip_prefix("  ").filter(|entry| !entry.starts_with(' ')) {
            inside = entry.split([' ', '|']).next() == Some(cmd);
        } else if line.trim().is_empty() || !line.starts_with(' ') {
            inside = false;
        }
        if inside {
            found.push(line);
        }
    }
    (!found.is_empty()).then(|| found.join("\n"))
}

/// Whether help was asked for. A command that prints its own is left to it.
fn wants_help(cmd: &str, rest: &[String]) -> bool {
    !matches!(cmd, "ui" | "scan" | "hooks")
        && (rest.iter().any(|word| word == "--help") || rest.first().is_some_and(|word| word == "-h"))
}

/// One `--flag` as it was given.
#[derive(Clone, Debug, PartialEq)]
enum Flag {
    /// Bare, with no value after it.
    On,
    Text(String),
}

/// A command's arguments, split into words and `--flags`.
///
/// `--key=value` and `--key value` both give a flag its text. A flag followed
/// by another flag, or by nothing, is bare.
#[derive(Clone, Debug, Default)]
pub(crate) struct Flags {
    pub words: Vec<String>,
    named: HashMap<String, Flag>,
}

impl Flags {
    pub fn parse(argv: &[String]) -> Self {
        let mut out = Flags::default();
        let mut i = 0;
        while i < argv.len() {
            let a = &argv[i];
            i += 1;
            let Some(rest) = a.strip_prefix("--") else {
                out.words.push(a.clone());
                continue;
            };
            if let Some((key, value)) = rest.split_once('=') {
                out.named.insert(key.to_string(), Flag::Text(value.to_string()));
                continue;
            }
            match argv.get(i).filter(|next| !next.starts_with("--")) {
                Some(next) => {
                    out.named.insert(rest.to_string(), Flag::Text(next.clone()));
                    i += 1;
                }
                None => {
                    out.named.insert(rest.to_string(), Flag::On);
                }
            }
        }
        out
    }

    /// Whether a flag was given at all, bare or with text that is not empty.
    pub fn on(&self, key: &str) -> bool {
        match self.named.get(key) {
            Some(Flag::On) => true,
            Some(Flag::Text(text)) => !text.is_empty(),
            None => false,
        }
    }

    /// A flag's text, when it has some.
    pub fn text(&self, key: &str) -> Option<&str> {
        self.given(key).filter(|text| !text.is_empty())
    }

    /// A flag's text, which may be empty. A bare flag has none.
    pub fn given(&self, key: &str) -> Option<&str> {
        match self.named.get(key) {
            Some(Flag::Text(text)) => Some(text),
            _ => None,
        }
    }

    /// A flag as a message shows it. A bare one reads `true`.
    pub fn shown(&self, key: &str) -> String {
        self.given(key).unwrap_or("true").to_string()
    }

    /// A flag as a number. A bare one is 1, and text that is no number is 0.
    pub fn number(&self, key: &str, otherwise: f64) -> f64 {
        match self.named.get(key) {
            Some(Flag::On) => 1.0,
            Some(Flag::Text(text)) => text.trim().parse().unwrap_or(0.0),
            None => otherwise,
        }
    }

    /// The word at a position, when there is one and it is not empty.
    pub fn word(&self, at: usize) -> Option<&str> {
        self.words.get(at).map(String::as_str).filter(|w| !w.is_empty())
    }
}

/// One record as the text views show it.
pub(crate) fn line(r: &Summary) -> String {
    let status = r.status.as_deref().unwrap_or("null");
    let conf = r.confidence.as_deref().filter(|c| !c.is_empty()).map(|c| format!(" ({c})")).unwrap_or_default();
    let asked = r.request.as_ref().map(|q| format!("  <- requested: {}", q.action)).unwrap_or_default();
    let ref_list = r.refs.iter().map(ref_badge).collect::<Vec<_>>().join(" | ");
    let mut out = vec![
        format!("{}  [{status}]{conf}{asked}", r.id),
        format!("  {}", r.title),
        if ref_list.is_empty() { "  no refs".to_string() } else { format!("  {ref_list}") },
    ];
    for p in &r.stacked_on {
        out.push(format!("  ^ stacked on {} ({})", strip_github(&p.r#ref), p.task));
    }
    for why in &r.reasons {
        out.push(format!("  -> {why}"));
    }
    out.join("\n")
}

/// Print what an operation did on the way, in the order it happened.
pub(crate) fn tell(ops: &Ops) {
    for note in ops.take_notes() {
        match note {
            Note::Did(what) => println!("{what}"),
            Note::Warned(what) => eprintln!("{what}"),
        }
    }
}

/// An operation's outcome, once what it did on the way is printed. The notes
/// are printed whether it ended well or not.
pub(crate) fn told<T>(ops: &Ops, outcome: skbd_ops::Result<T>) -> Result<T> {
    tell(ops);
    Ok(outcome?)
}

/// A word a command needs, or nothing for the operation to refuse.
pub(crate) fn word(f: &Flags, at: usize) -> &str {
    f.word(at).unwrap_or_default()
}

/// A flag's text as an argument an operation keeps.
pub(crate) fn owned(text: Option<&str>) -> Option<String> {
    text.map(str::to_string)
}

pub(crate) fn strip_github(r: &str) -> &str {
    r.strip_prefix("github:").unwrap_or(r)
}

fn ref_badge(r: &Ref) -> String {
    let at = strip_github(&r.r#ref);
    let at = at.strip_prefix("linear:").unwrap_or(at);
    let mut bits = vec![if r.is_pr() { "pr" } else { "is" }.to_string(), at.to_string()];
    if let Some(state) = r.state.as_deref().filter(|s| !s.is_empty()) {
        bits.push(state.to_string());
    }
    if let Some(ci) = r.ci.as_deref().filter(|ci| !ci.is_empty() && *ci != "none") {
        bits.push(format!("ci:{ci}"));
    }
    bits.join(" ")
}

/// Text padded on the right to a width, as the listings line it up.
pub(crate) fn pad(text: &str, width: usize) -> String {
    format!("{text:<width$}")
}

/// The first `max` characters of a text.
pub(crate) fn clip(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

/// A sweep of GitHub and Linear, or a refetch of one task.
pub fn scan_hook(args: &[String]) -> i32 {
    crate::scan::run(args)
}

fn dispatch(ctx: &Ops, cmd: &str, rest: &[String]) -> Option<Result<i32>> {
    let done = |outcome: Result<()>| Some(outcome.map(|()| 0));
    match cmd {
        "list" => done(view::list(ctx, rest)),
        "board" => done(view::board(ctx, rest)),
        "needs-rebase" => done(view::needs_rebase(ctx, rest)),
        "show" => done(view::show(ctx, rest)),
        "requests" => done(view::requests(ctx, rest)),
        "feedback" => done(view::feedback(ctx, rest)),
        "themes" => done(view::themes(rest)),
        "theme" => done(view::theme(rest)),
        "plugins" => done(plugins::plugins(rest)),
        "plugin" => done(plugins::plugin(rest)),
        "config" => done(view::config(rest)),
        "watch" => done(view::watch(ctx, rest)),
        "monitor" => done(view::monitor(ctx, rest)),
        "new" => done(edit::new(ctx, rest)),
        "set" => done(edit::set(ctx, rest)),
        "field" => done(edit::field(ctx, rest)),
        "attach" => done(edit::attach(ctx, rest)),
        "detach" => done(edit::detach(ctx, rest)),
        "link" => done(edit::link(ctx, rest)),
        "split" => done(edit::split(ctx, rest)),
        "note" => done(edit::note(ctx, rest)),
        "start" => done(edit::start(ctx, rest)),
        "finish" => done(edit::finish(ctx, rest)),
        "request" => done(edit::request(ctx, rest)),
        "take" => done(edit::take(ctx, rest)),
        "verdict" => done(edit::verdict(ctx, rest)),
        "loop" => done(edit::review_loop(ctx, rest)),
        "auto-review" => done(edit::auto_review(ctx, rest)),
        "prompt" => done(edit::prompt(rest)),
        "hold" => done(edit::hold(ctx, rest)),
        "release" => done(edit::release(ctx, rest)),
        "rm" => done(edit::rm(ctx, rest)),
        "prune" => done(edit::prune(ctx)),
        "recover" => done(edit::recover(ctx, rest)),
        "comment" => done(comments::comment(ctx, rest)),
        "reply" => done(comments::reply(ctx, rest)),
        "comments" => done(comments::list(ctx, rest)),
        "propose" => done(comments::propose(ctx, rest)),
        "ready" => done(github::ready(ctx, rest)),
        "approve-ci" => done(github::approve_ci(ctx, rest)),
        "merge" => done(github::merge(ctx, rest)),
        "close-issue" => done(github::close_issue(ctx, rest)),
        "launch" => done(agents::launch(ctx, rest)),
        "spawn" => done(agents::spawn(ctx, rest)),
        "review" => done(agents::review(ctx, rest)),
        "focus" => done(agents::focus(ctx, rest)),
        "adopt" => done(agents::adopt(ctx, rest)),
        "mux" => done(agents::mux(ctx, rest)),
        "agents" => done(agents::agents(ctx, rest)),
        "tell" => done(agents::tell(ctx, rest)),
        "preview" => done(agents::preview(ctx, rest)),
        "ask-user" => done(agents::ask_user(ctx, rest)),
        "hooks" => done(agents::hooks(rest)),
        "move" => done(agents::r#move(ctx, rest)),
        "checkout" => done(agents::checkout(ctx, rest)),
        "worktree" => done(agents::worktree(ctx, rest)),
        "cleanup" => done(agents::cleanup(ctx, rest)),
        "ui" => Some(ui::ui(ctx, rest)),
        "scan" => Some(Ok(scan_hook(rest))),
        _ => None,
    }
}

/// Run one command line, without the program's name, and return the exit status.
pub fn run(args: &[String]) -> i32 {
    let ctx = Ops::open();
    let cmd = args.first().map(String::as_str).filter(|c| !c.is_empty());
    if matches!(cmd, Some("--help" | "-h" | "help")) {
        println!("{}", usage(&ctx.store));
        return 0;
    }
    // A command never runs when it was only asked about.
    if let Some(cmd) = cmd.filter(|cmd| wants_help(cmd, &args[1..]))
        && let Some(about) = usage_of(&usage(&ctx.store), cmd)
    {
        println!("{about}");
        return 0;
    }
    // With no command, or only flags, it opens the board.
    let outcome = match cmd {
        Some(cmd) if !cmd.starts_with("--") => dispatch(&ctx, cmd, &args[1..]),
        _ => Some(ui::ui(&ctx, args)),
    };
    tell(&ctx);
    match outcome {
        Some(Ok(code)) => code,
        Some(Err(err)) => {
            eprintln!("skbd: {err}");
            1
        }
        None => {
            eprintln!("skbd: unknown command {}", cmd.unwrap_or_default());
            println!("{}", usage(&ctx.store));
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flags(words: &[&str]) -> Flags {
        Flags::parse(&words.iter().map(|w| w.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn flags_take_their_text_from_an_equals_sign_or_the_next_word() {
        let f = flags(&["t-1", "--say=a b", "--agent", "codex", "--force", "--dry-run", "last"]);
        assert_eq!(f.words, ["t-1"]);
        assert_eq!(f.text("say"), Some("a b"));
        assert_eq!(f.text("agent"), Some("codex"));
        assert!(f.on("force"));
        assert_eq!(f.text("force"), None);
        assert_eq!(f.text("dry-run"), Some("last"));
    }

    #[test]
    fn an_empty_flag_is_given_and_is_not_on() {
        let f = flags(&["--title=", "--interval"]);
        assert_eq!(f.given("title"), Some(""));
        assert!(!f.on("title"));
        assert_eq!(f.number("interval", 20.0), 1.0);
        assert_eq!(f.number("other", 20.0), 20.0);
    }
}
