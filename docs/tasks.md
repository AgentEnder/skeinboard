# Tasks and records

A task is one job, however many issues, tickets and pull requests it spans. Each task is one markdown file in the store. The sweep, the agents, the CLI and the app all read and write those files, so you can open one with `cat` and edit it by hand.

A record has a fixed format, and a small set of commands changes it. [The sweep](./scan.md) explains how records are made from GitHub and Linear, and [The board](./board.md) explains how a record becomes a card in a column.

## Where records live

The store is `~/.skeinboard` unless the `store` setting names another directory. The settings file is `~/.skeinboard/config.json`. Set `SKBD_DIR` to move both.

| Path                          | What it holds                                          |
| ----------------------------- | ------------------------------------------------------ |
| `<store>/tasks/<id>.md`       | one live task                                          |
| `<store>/tasks/.done/<id>.md` | one finished task                                      |
| `<store>/events.jsonl`        | the journal of record changes                          |
| `<store>/briefs/<id>.md`      | the brief the task's agent was last given              |
| `<store>/tickets/<KEY>.md`    | the text of a Linear ticket, as the last sweep read it |
| `<store>/feedback/`           | what other people said on each ref                     |

The status decides which directory a record is in. A write that gives a record a terminal status moves it to `.done`, and a write that makes it live again moves it back.

## What a record holds

The front matter is YAML. The body is free text.

```text
---
id: t-owner-repo-123
title: The watcher drops events after a rebase
status: pr-open
created: 2026-11-18T14:02:11.000Z
updated: 2026-11-19T09:40:03.000Z
refs:
- ref: github:owner/repo#123
  kind: issue
  url: https://github.com/owner/repo/issues/123
  state: open
- ref: github:owner/repo#130
  kind: pr
  url: https://github.com/owner/repo/pull/130
  state: draft
  ci: passing
branch: fix/issue-123
worktree: /Users/you/.skeinboard/worktrees/repo/fix-issue-123
---
## 2026-11-18T15:10:44.000Z

Reproduced on the latest release. The daemon drops the watcher.
```

| Field                             | What it is                                                                         |
| --------------------------------- | ---------------------------------------------------------------------------------- |
| `id`                              | the task id, which is also the file name                                           |
| `title`                           | the card's title, taken from the task's issue when it has one                      |
| `status`                          | where the work stands, from the list below                                         |
| `created`, `updated`              | timestamps. `updated` moves only when something changed                            |
| `refs`                            | the issues, tickets and PRs the task holds, each with the state the last sweep saw |
| `branch`, `worktree`, `worktrees` | where the work happens on disk. See [Worktrees and new tasks](./worktrees.md)      |
| `agents`                          | the task's agents in order, lead first. See [Agents](./agents.md#a-tasks-agents)   |
| `note`                            | one line shown on the card, set with `--note`                                      |
| `confidence`                      | `high`, `medium` or `low`. The `todo` lane sorts by it                             |
| `request`                         | a job queued for a drainer                                                         |
| `hold`                            | a manual hold                                                                      |
| `reviews`, `loop`                 | review verdicts and the review loop. See [Reviews](./reviews.md)                   |

`agents` is an ordered list. Each entry has a `name`, a `mux` block for the agent's terminal and a `session` to resume. The first entry is the task's lead agent. A record that still has `mux`, `agent`, `agentSession` or `reviewer` is read as the same list, and is written back with `agents:` only.

A record whose YAML does not parse is not dropped. It lands in the `broken` lane, and commands that need it tell you to fix the file by hand.

## Task ids

A task id is `t-` followed by a slug of the ref the task is named after. `github:owner/repo#123` gives `t-owner-repo-123`, and `linear:ENG-42` gives `t-eng-42`. An issue outranks a pull request when both are on the task, because the issue outlives the attempts at it. A second PR on the same issue gets a task named after the PR.

An id is assigned once and never recomputed. A branch, a worktree and an agent's tab are named after it, so an issue's task keeps its id when a PR joins it.

A task started with [`skbd launch`](./worktrees.md#start-a-task-with-no-issue-behind-it) has no ref, so its id is `t-` and a slug of its title.

## Refs

A ref is `<provider>:<id>`, such as `github:owner/repo#123` or `linear:ENG-42`. Each ref on a record has a `kind`, which is `issue` or `pr`. A Linear ticket is an `issue`.

The kind comes from the URL. `owner/repo#123` addresses an issue and a pull request the same way, and only `/pull/` or `/issues/` in the link says which one it is. Commands that add a ref take a URL for that reason. A GitHub discussion link is refused.

## Naming a task on the command line

Most commands take whatever you have:

```bash
skbd show t-owner-repo-123                          # the task id
skbd show https://github.com/owner/repo/pull/130    # a URL
skbd show owner/repo#130                            # a ref
skbd show 123                                       # a bare number
skbd show ENG-42                                    # a Linear key
```

A bare number needs `github.defaultRepo`, and is refused without it. A PR and the issue it closes resolve to the same task. A ref that two tasks hold is refused, and the message names both.

`skbd spawn` is stricter and takes a task id only.

## Statuses

| Status             | Meaning                                           | Terminal |
| ------------------ | ------------------------------------------------- | -------- |
| `triaged`          | nobody has picked it up. A new record starts here | no       |
| `queued`           | work is queued for it                             | no       |
| `running`          | an agent or a person has claimed it               | no       |
| `needs-input`      | its agent stopped to ask you something            | no       |
| `reproduced`       | a worker has seen the bug and is on the fix       | no       |
| `pr-open`          | a pull request is open for it                     | no       |
| `failed`           | its agent could not finish                        | no       |
| `not-reproducible` | the work ended with nothing to fix                | yes      |
| `done`             | finished                                          | yes      |
| `dismissed`        | set aside, by you or by a sweep                   | yes      |

A status is one input to the lane a card sits in, and the task's PRs are the other. `list --lane` takes `todo`, `community`, `active`, `mine`, `review`, `ready`, `done` and `broken`. [The board](./board.md) describes each lane.

A `not-reproducible` task stays in the `mine` lane while it holds an open GitHub issue of yours, because somebody still has to close the issue.

## Read tasks

```bash
skbd list                    # every live task
skbd list --all              # finished ones too
skbd list --lane mine        # one lane, in the board's order
skbd board                   # every lane, grouped
skbd show 123                # one task, its file path and its body
```

`list`, `board` and `show` take `--json`.

## Create a task and change its refs

```bash
skbd new https://github.com/owner/repo/issues/123 --title "Watcher drops events"
skbd attach 123 https://github.com/owner/repo/pull/130
skbd detach 123 github:owner/repo#130
```

`new` also takes `--status` and `--confidence`. It makes nothing when a task already holds the ref, and prints that task's id.

`attach` takes `--state` and `--title` for the new ref. It refuses a ref that another task holds. `detach` refuses to remove a task's last ref, so use `rm` for that.

A sweep puts a ref back when GitHub or Linear still links it to the task. That happens when a follow-up ticket cites the PR that exposed it, because Linear records the citation as a link to the PR. `split` moves the ref to a task of its own and remembers the link in `<store>/apart.json`, so no sweep follows it again:

```sh
skbd split t-nxc-5002 linear:NXC-5503
```

`skbd links <id>` lists what each of a task's Linear tickets links to and whether a sweep reads each link as the ticket's work or as a citation. It needs `LINEAR_TOKEN`.

## Change status, fields and notes

```bash
skbd set 123 done --note "fixed by the upgrade"
skbd field 123 --branch fix/issue-123 --worktree ~/work/issue-123
skbd note 123 "reproduced on the latest release"
```

`set` takes any status from the table. Setting a terminal status also closes the task's agent tabs, as a sweep would.

`field` writes one or more of `title`, `confidence`, `branch`, `worktree`, `session`, `sessionUrl`, `agent`, `note` and `fixLocation`. `--agent` sets the lead agent's `name`.

`note` appends the text to the record body under a timestamp heading. The body is what an agent reads when it picks the task up later.

## Claim a task and hand it back

`start` and `finish` each do in one write what would otherwise take a `set` and several `field` calls.

```bash
skbd start 123 --agent tab-4 --branch fix/issue-123 --worktree ~/work/issue-123
skbd finish 123 --pr https://github.com/owner/repo/pull/130
```

`start` sets `running`, stamps `startedAt` and clears any queued request. It takes `--agent`, `--branch`, `--worktree`, `--session` and `--sessionUrl`. `--agent` sets the lead agent's `name`.

`finish --pr` attaches the pull request and sets `pr-open`. Without `--pr` it sets `done`. `--status` names a different status and `--note` sets the note.

## Queue work for a drainer

When agents are turned off, the board cannot start work itself. It records a request on the task, and a process you run takes requests off the queue.

```bash
skbd request 123 work        # work, rebase, review or address
skbd request 123 --clear     # take it back
skbd requests --json         # every pending request, oldest first
skbd take --json             # claim the oldest and clear it
skbd take 123                # claim one task's request
```

`take` clears the request in the same write. A second drainer then sees an empty queue and cannot pick up the same task. `--by` records who asked.

## Hold a task

A hold says that you looked and the task is waiting on somebody else.

```bash
skbd hold 123 --note "waiting on the author's rebase"
skbd release 123
```

A held task sits in the `community` lane. The hold records the last commit of each open PR and lapses when one of them gets a new commit, so the card comes back when the other person acts. A task whose agent stopped to ask, or failed, stays in `mine` even while held.

## Remove, archive and repair records

| Command               | What it does                                                               |
| --------------------- | -------------------------------------------------------------------------- |
| `skbd rm <id>`        | deletes the record file                                                    |
| `skbd prune`          | moves every record with a terminal status into `.done`                     |
| `skbd recover`        | moves each record to the directory its status calls for, after a hand edit |
| `skbd recover --list` | lists the live and archived files and changes nothing                      |

## Follow changes from a terminal

```bash
skbd watch                   # print a task when its status or lane changes
skbd watch --interval=5      # check every 5 seconds, not every 20
skbd watch --once            # check once and exit
skbd monitor                 # like watch, and exit once nothing is in the active lane
```

`monitor` checks every 30 seconds unless `--interval` says otherwise.

## The events journal

Every write that changes a record appends one line of JSON to `<store>/events.jsonl`.

```json
{
  "at": "2026-11-19T09:40:03.000Z",
  "task": "t-owner-repo-123",
  "status": "pr-open",
  "refs": ["github:owner/repo#123", "github:owner/repo#130"]
}
```

`skbd rm` appends `{"task": "<id>", "removed": true}`. A write that leaves the file's bytes unchanged appends nothing. A record write never fails because the journal cannot be written.
