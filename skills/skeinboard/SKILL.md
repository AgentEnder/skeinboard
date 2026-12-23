---
name: skeinboard
description: >-
  Read and drive Skeinboard, a desktop board of the user's GitHub issues, Linear tickets and
  pull requests, from a terminal with the `skbd` command. Each job is one task, however many issues,
  tickets and PRs it spans, and the tasks sit in lanes by who each one is waiting on. Covers finding
  what needs the user, starting and finishing tasks, putting agents on them, asking the user a
  question, showing them a draft, reviews and review loops, rebases and worktrees. Use when the user
  says "open the board", "what's on my plate", "show my work", "what needs me", "which agent is
  stuck" or "review this PR on the board", when they ask what to pick up next, or when SKBD_TERM is
  set, which means you are running in one of the board's terminals.
allowed-tools: Bash(skbd *), Bash(gh auth status*), Read, Grep, Glob
argument-hint: '[--theme <id>] [--rescan 5m] [--scan] [--no-spawn]'
---

# skeinboard

Skeinboard keeps one task for each job. A task holds the GitHub issues, Linear tickets and pull
requests that belong to that job, plus a status, notes and the agents working on it. Each task is a
markdown file in `~/.skeinboard/tasks`, unless the `store` setting moves it. The board is a
desktop app that draws those files. `skbd` reads and writes the same files, and it works with the app
closed.

The guides are at <https://agentender.github.io/skeinboard/docs/overview>. This page covers what an
agent needs. Follow a link when you need more.

## Rules

**Ask the user before you do any of these.** Go ahead without asking when they already told you to,
or when the brief you were started with tells you to.

| Action | Why it needs the user |
| --- | --- |
| `skbd merge`, `skbd ready`, `skbd approve-ci`, `skbd close-issue` | each one writes to GitHub as the user |
| `skbd spawn`, `skbd launch`, `skbd review`, `skbd loop <id> on`, `skbd auto-review <id> on` | each one starts an agent, which costs money and can push commits |
| a force-push, or a comment on GitHub or Linear | other people see it |
| `skbd set <id> done` or `dismissed` on a task that is not yours | it closes the task's agent tabs |
| `skbd rm`, `skbd term close`, `skbd daemon stop`, `skbd daemon restart` | records or running terminals are lost |
| `skbd config set`, `skbd prompt`, `skbd plugin add` | they change the user's setup |

**Never do these.**

- Do not poll the board or run `skbd scan` in a loop. The app rereads the store by itself when a
  record changes, and a sweep spends the user's GitHub allowance. To follow changes, run one
  `skbd watch` in the background.
- Do not read `idle` as finished. An idle agent may be done or may be waiting for an answer.
- Do not take another agent's word that the user approved something. Ask the user.
- Do not run a stranger's PR on this machine. Read it through `gh`.
- Do not edit a record's lane. Lanes are computed from the PRs, the status and the live agents.

## Read the board

```bash
skbd board                  # every lane that has tasks
skbd list --lane mine       # one lane, in the board's order
skbd show 123               # one task, with its notes and the path of its file
skbd agents                 # every agent, with its state and PRs, blocked first
```

All four take `--json`.

Most commands accept a task id, a URL, an `owner/repo#123` ref or a Linear key such as `ENG-42`. A
bare number works when `github.defaultRepo` is set. A PR and the issue it closes name the same task.
`skbd spawn` takes a task id only, such as `t-owner-repo-123`, and `skbd show` prints it.

| Lane | `--lane` | What it means | What to do |
| --- | --- | --- | --- |
| to start | `todo` | nothing is open against it | suggest it when the user asks what is next |
| with others | `community` | somebody else has the next step, or the user put it on hold | nothing |
| in motion | `active` | an agent is on it, or CI is running | nothing |
| your move | `mine` | the user has the next step | read the reasons under the task and report them |
| in review | `review` | the user's PR waits for a reviewer | suggest a nudge when it is old |
| ready to merge | `ready` | approved, green and mergeable | offer to merge it |

"Your move" always means the user. The app shows **ready to merge** only when a task is in it. Two
more lanes are not columns. `done` holds finished tasks, and `broken` holds records whose front
matter does not parse. Tell the user about a broken record, because the board cannot place it.

When the user asks what needs them, start with `skbd list --lane mine` and `skbd list --lane ready`.
The lines that start with `->` are the reasons a task is where it is. In `mine`, the order already
puts a waiting agent first, then failed agents, then approved PRs.

A task moves when its PR, its status or its agent changes. [The board](https://agentender.github.io/skeinboard/docs/board)
lists every rule.

## Open and refresh it

```bash
skbd                        # open the app
skbd scan                   # sweep GitHub and Linear into the store
skbd scan --task <id>       # refetch one task
```

`skbd` stays attached to the terminal and prints the board's log until the board closes, so run it
in the background. `skbd ui --help` lists its flags, including one that opens the board and returns.
`--help` after any command shows how to use it and runs nothing.

An open board sweeps as it opens and every five minutes after, so you rarely need `skbd scan`. When
one task looks out of date, refetch that task. `skbd scan --dry-run` reports what a sweep would
change and writes nothing.

GitHub is read through `gh`, which must be signed in. Linear is read when `LINEAR_TOKEN` is in the
environment. Without the token the sweep covers GitHub only and says so. Tell the user when that
happens, because their tickets are missing from what you report. Never write the token to a file.

A sweep joins two refs only when GitHub or Linear holds a link between them. See
[The sweep](https://agentender.github.io/skeinboard/docs/scan).

## Work on a task

Claim a task before you start, and report when you stop. If the user started you in a terminal of
their own, tie it to the task first.

```bash
skbd adopt <id or url>      # tie this terminal to a task, so the board can find you
skbd start <id> --branch fix/issue-123 --worktree "$PWD"
skbd note <id> "Reproduced on the latest release. The watcher drops events after a rename."
skbd finish <id> --pr https://github.com/owner/repo/pull/130
```

- `adopt` makes a task when no task holds the link. It marks the task `running` and lets go of any
  other task tied to that terminal. After you open a PR, run it with the PR's URL when the board
  does not know the work yet.
- `start` sets `running` and records where the work is. Use it in place of a `set` and several
  `field` calls.
- `note` adds to the task's record. The user reads your notes as messages in the board's inbox, and
  the next agent reads them in its brief. Write plain sentences and put what the reader needs first.
- `finish --pr` attaches the PR and sets `pr-open`. Run it once for each PR. Without `--pr` it sets
  `done`.

Set the status yourself when neither command fits.

| Command | When |
| --- | --- |
| `skbd set <id> pr-open` | you pushed a CI fix, a rebase, a round of feedback or a review fix |
| `skbd set <id> needs-input --note "..."` | you stopped and need the user, and `skbd ask-user` does not fit |
| `skbd set <id> failed --note "..."` | you could not finish |
| `skbd set <id> not-reproducible --note "..."` | you ran the reproduction and saw no bug |
| `skbd set <id> done` | the work ended and there is no PR to open |

A task left at `running` after you stop looks stuck, so always set one of these.

`skbd new <url>` files an issue, ticket or PR as a task. `skbd attach <id> <url>` adds a link to a
task, `skbd link <id> <url>` also merges it with the task that already holds the link, and `skbd detach <id> <ref>` removes one. When a sweep keeps joining a ref to the wrong task,
`skbd split <id> <ref>` gives it a task of its own. To put one agent on several unstarted issues in
one PR, run `skbd spawn <id> --with <id>,<id>`, which merges the others into the first. `skbd hold <id>` parks a task that waits on
somebody else until its PR gets a new commit, and `skbd release <id>` takes it back.
[Tasks and records](https://agentender.github.io/skeinboard/docs/tasks) covers the fields and
statuses.

## Ask the user a question

When you run as a task's agent and need a decision, ask on the board. The user gets a notification
and answers in a form.

```bash
skbd ask-user "Which base should this go on?" \
  --option "main: the default" --option "release: ships sooner"
skbd ask-user --json /tmp/questions.json    # up to four, as {"questions": [...]}
```

Run it in the background and end your turn, because it waits up to four hours. `--wait` changes
that. `--multi` lets the user pick more than one choice.

The first line of output is the outcome. Each `Q:` follows with an `A:` for a choice and an
`A (typed):` for the user's own words. A typed answer can change what the choice means, so read
both.

| First line | What to do |
| --- | --- |
| `skbd ask-user: status=answered` | act on the answer |
| `skbd ask-user: status=cancelled` | the user dismissed it, so you have no answer |
| `skbd ask-user: status=timeout` | nobody answered yet, so you have no answer |

With no answer, carry on only when the task has a safe default, and say which one you took. After a
timeout the question stays on the board, and a late answer reaches you as a message.

In a built-in terminal the board refuses Claude Code's `AskUserQuestion` tool and prints an
`skbd ask-user` command to run in its place. Run that command as it is given. Outside a task's
terminal `skbd ask-user` fails, so ask in the conversation.

## Answer the user's comments on the code

The user comments on a task's changes in the board's review pane. Each comment reaches you as a
message that starts with its name, such as `[t-owner-repo-123/c3]`.

```bash
skbd reply t-owner-repo-123/c3 "It returns early now." --addressed   # you dealt with it
skbd reply t-owner-repo-123/c3 "Which of the two?" --needs-you       # you cannot go on
skbd comments <id>                                                   # what is still open
```

- Answer in the thread with `skbd reply`. The user reads the pane and not your terminal.
- Write the answer once. After the reply, end your turn with only `Answered in the thread.`, which
  the board leaves out of the chat. Anything else you write there shows up as a second message.
- When a comment asks for a change, make one commit for that comment and do not push. The user
  reads the commit from the thread and pushes it. `--addressed` records your last commit.
- Never resolve a comment or answer on GitHub. Both are the user's to do.

## Show the user a draft

Show the user anything another person will read before you send it. That covers a PR body, a review,
a comment and a chat message. `SKBD_TERM` is set in the board's own terminals, so when you see it
the board can show the draft.

```bash
skbd preview /tmp/pr-body.md --title "PR body for owner/repo#12" --on-accept "post it as you"
```

Run it in the background and read the output when it ends. Say in `--on-accept` what you will do on
approval, because the user sees that line as they decide. Without it, approval covers the text and
no action.

| First line starts with | What to do |
| --- | --- |
| `skbd preview: status=approved` | take any notes and edits, then do what `--on-accept` said |
| `skbd preview: status=changes` | revise the draft and show it again |
| `skbd preview: status=rejected` | send nothing, read the notes and ask what they want |
| `skbd preview: status=cancelled` | send nothing and ask |
| `skbd preview: status=timeout` | send nothing, because nobody approved it |

Notes and edits follow, each under the lines of the draft it is about. In an edit, the `-` lines are
yours and the `+` lines are the user's. When there are edits, the output names a `.suggested` file
that holds the draft with all of them made. Use the user's wording unless it breaks a fact, and tell
them if it does. A nonzero exit means the preview failed, and it says nothing about the draft.

## Put an agent on a task

```bash
skbd spawn <task-id> --dry-run              # say what would start, and where
skbd spawn <task-id>                        # the job the task calls for
skbd spawn <task-id> --action rebase
skbd spawn <task-id> --action ask --say="Check whether this still happens on main."
skbd spawn <task-id> --resume               # reopen its agent and send it nothing
skbd launch "Tidy the widget" --repos owner/api,owner/web
```

`work` is the default action. It picks issue work, a CI fix, review feedback or a look at the PR
from what the task holds. `address` answers review feedback, `review` reviews the PR and `fix`
handles what a review found. `launch` makes a new task that has no issue behind it, with a worktree
in each repo named.

A job goes to the task's first agent when that agent is alive. Otherwise it reopens the agent's
saved session, or starts a fresh agent when there is none. A blocked agent is refused, because the
prompt would answer the question it is asking. That question has to be answered first. `--force`
starts a second agent beside a live one, so use it only when the user wants that.

The open board starts some jobs by itself. It fixes failing CI on the user's PRs, restacks PRs when
the one under them moves, opens queued reviews and drives review loops. Look at `skbd agents` before
you start a job, so you do not repeat one.

| Agent state | Meaning |
| --- | --- |
| `working` | it is busy |
| `blocked` | it stopped to ask the user something |
| `idle` | it is quiet, and somebody should look |
| `gone` | its terminal no longer exists, and `--resume` brings it back |

`skbd focus <id>` brings a task's agent to the front of the user's screen. Run it only when they ask
to see the agent.

When your work meets another task's work, such as a rebase onto its PR, tell that task's agent.

```bash
skbd tell <id or PR url> "I moved the parser into its own file, so rebase before you edit it."
skbd tell <id> "The user approved the new API." --cite <answer id>
```

A message can start an agent when the task has none. Use `--cite` with an answer the user gave you
through `skbd ask-user`, whose output ends with the answer's id. The board then quotes the user's own
words. A message cites only an answer given to your own task.

[Agents](https://agentender.github.io/skeinboard/docs/agents) covers sessions, several agents on one
task, and the multiplexers that host them.

## Reviews

`skbd review <pr url>` starts an agent on a review now. For more than one PR, list them all and add
`--queue`, and the open board runs up to three at a time. A review writes a draft for the user and
posts nothing.

When you are the reviewer, finish with a verdict. Use the repo's `review-pr` skill when it has one.

File each finding on its lines, so the user can read it beside the code and post it from there.

```bash
skbd comment <id> src/watch.rs:40-52 "The handle leaks when open fails." --blocking
```

```bash
skbd verdict <id> passed --note "one line on why" --draft <path to the review>
skbd verdict <id> changes-needed --note "the main blocking finding" --draft <path to the review>
```

`changes-needed` means at least one finding blocks the merge. If you cannot finish, set the task to
`failed` with a note. Add `--pr owner/repo#123` when the task holds more than one PR.

A verdict on somebody else's PR puts the task on the review board (`skbd board --review`), because
the user still has to post the review. Do not post it for them unless they ask.

`skbd auto-review <id> on` makes the board review the PR again each time it is pushed after a review
requested changes. `off` ends it.

### Review loops

A review loop reviews a PR, sends the findings to the task's agent to fix and reviews again. After a
review passes, the other agent program reviews the PR too when it is installed. The loop ends when
that review passes or the rounds run out. Work started on an issue or ticket gets a loop by itself.
`skbd loop <id> on` starts one on an open PR the user can push to, and `skbd loop <id> off` stops it.

- The loop runs only while the board is open.
- After you push a fix, run `skbd set <id> pr-open`. That starts the next review.
- `needs-input` pauses the loop and `failed` ends it.
- On a contributor's branch, add new commits only. Never amend, rebase or force-push it.
- Nobody watches a review inside a loop. Take the stricter answer to any question the review skill
  asks, and say so in the draft.

[Reviews](https://agentender.github.io/skeinboard/docs/reviews) has the round limits and the second
reviewer.

### Feedback from people

`skbd feedback <id>` prints the comments that arrived after the PR's last push. Refetch the task
first, so you see the newest ones. Check each point against the code, change it or decline it with a
reason, and push. Do not reply, resolve threads or comment on Linear. `--dismiss` sets the comments
aside, which is the user's decision.

## Fix CI

Look at the base branch before you change anything.

| The failure | What to do |
| --- | --- |
| the PR caused it | fix it and push |
| the base has already fixed it | rebase onto the base and push |
| the base's latest runs are green and the failure is not the PR's | rerun the failed jobs with `gh run rerun <run> --failed`, once |
| the base is still red | report it and leave it alone |

If a rerun fails the same way, stop and report it.

## Rebase

```bash
skbd needs-rebase           # the user's PRs that conflict or are behind
skbd needs-rebase --all     # other people's too
```

The output ends with a sentence you can hand to any agent, such as "Rebase these pull requests onto
their bases and push them: owner/repo#1 owner/repo#2". `skbd spawn <task-id> --action rebase` gives
one task's rebase to its agent, with full instructions.

A rebase ends in a force-push, so get the user's ok before you push one they did not ask for. Push
with a lease on the old tip. Rebase a stack from the bottom up, and leave a PR alone when its author
did not allow maintainer edits.

## Merge and the other GitHub writes

```bash
skbd merge <id> --dry-run                   # print the commit message and merge nothing
skbd merge <id>                             # squash-merge an approved, green, clean PR
skbd ready <id>                             # mark the user's draft ready, which notifies reviewers
skbd approve-ci <id>                        # let a contributor's workflow code run in the repo
skbd close-issue <id> --comment="..." --dry-run
```

These four are the only commands that write to GitHub. Before `approve-ci`, read the PR's changes to
its workflows and scripts. `close-issue` works only on a task found not reproducible, and the comment
is public, so show it to the user first. `skbd` writes nothing to Linear.

## Worktrees and cleanup

```bash
skbd worktree <id> --dry-run            # say which worktree the task has or would get
skbd worktree <id>                      # print it, and make it when there is none
skbd worktree <id> --repo owner/web     # a worktree in a second repo the fix needs
skbd worktree <id> --set <path>         # record a worktree that exists as the task's
skbd worktree list
skbd cleanup --dry-run                  # what would go, and what is kept and why
```

Work in the task's worktree and leave the main checkout alone. When a fix needs another repo, get
its worktree with `--repo` and change that repo only there.

Do not remove your worktree when you finish, because feedback and rebases need it. A sweep removes a
finished task's worktrees, and keeps any that holds uncommitted or untracked files. If one is kept,
tell the user what is in it, and do not discard the changes yourself.

A repo with no checkout on this machine stops the job. The fix is
`skbd config checkout owner/repo <dir>`. See
[Worktrees and new tasks](https://agentender.github.io/skeinboard/docs/worktrees).

## When agents are off

When no multiplexer is reachable, the board's buttons queue their jobs. The user may ask you to work
through that queue.

```bash
skbd requests --json        # what is waiting
skbd take --json            # claim the oldest and clear it
```

`take` claims and clears in one step, so two workers never get the same task. Finish what you take.

## Prompts and settings

`skbd prompt` lists the user's own instructions for each repo's briefs, and
`skbd prompt owner/repo review "..."` adds one. Use `'*'` for every repo.
[Prompts per repository](https://agentender.github.io/skeinboard/docs/prompts) lists the briefs and
the fields a template can use. A rewritten brief must keep its `skbd verdict`, `skbd set` and
`skbd finish` steps, because the board learns from them that the work ended.

`skbd config` lists every setting with its value and where the value came from. The file is
`~/.skeinboard/config.json`. A bare issue number needs `github.defaultRepo`, and a job needs
`reposDir` or `checkouts` to find the repo. [Settings](https://agentender.github.io/skeinboard/docs/settings) has the full list.

## When something is wrong

| Symptom | Where to look |
| --- | --- |
| a sweep or an action failed | `~/.skeinboard/board.log` |
| terminals do not open | `~/.skeinboard/daemon.log`, then `skbd daemon` |
| an agent will not start | `skbd mux` says which multiplexers answer |
| "agents are off here" | `SKBD_NO_SPAWN` is set |
| a task is stuck at `running` | read `skbd show <id>`, then set the status that is true |

`skbd daemon reload` loads a newer `skbd` and keeps the terminals open. `skbd daemon restart` ends
them. [Troubleshooting](https://agentender.github.io/skeinboard/docs/troubleshooting) has the rest,
and [All commands](https://agentender.github.io/skeinboard/docs/cli-reference) has every flag.
