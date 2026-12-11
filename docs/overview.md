# How Skeinboard works

GitHub holds issues and pull requests, and Linear holds tickets. One job often spans several of each. Skeinboard folds them into one task per job and shows the tasks on a board, a native macOS app, in columns by who each one is waiting on.

```text
GitHub and Linear  ->  the sweep  ->  ~/.skeinboard/tasks/*.md  ->  the board
 issues, PRs,          groups them     the store, one file          one window,
 tickets and           into tasks      per task                     columns by
 their own links                                                    who is blocked
```

You work from the board. You click a card, press its buttons, open its menu and read its details. Agents and scripts reach the same tasks through the `skbd` command.

## One task per job

A task is one piece of work and the refs that belong to it. A ref is a GitHub issue, a GitHub pull request or a Linear ticket.

- A pull request is always its own task. Two PRs are never joined, however many issues or tickets they share.
- An issue or a ticket is its own task until a PR claims to fix it. From then on it is a reference on that PR's card, and on the card of every other PR that claims it.
- An issue and a ticket linked to each other, with no PR, are one task.
- A closed, unmerged PR claims nothing. It stays on the issue's task as history.
- A task you start from the board with no issue, ticket or PR behind it has no refs. See [Worktrees](./worktrees.md).

## The store

The store is a directory of markdown files. Each task is one file at `<store>/tasks/<id>.md`, and `<store>` is `~/.skeinboard` unless the `store` setting moves it.

The front matter holds the refs and the task's status. The body holds notes, written by you or by an agent.

```text
---
id: t-owner-repo-123
title: Watcher drops events after a rename
status: pr-open
created: 2026-11-02T09:14:00.000Z
updated: 2026-11-03T16:40:00.000Z
refs:
- ref: github:owner/repo#123
  kind: issue
  state: open
- ref: github:owner/repo#456
  kind: pr
  state: open
  ci: passing
---

Reproduced on the latest release. The watcher loses its handle on rename.
```

A record is a plain file that you can read and edit by hand. A record whose front matter no longer parses is reported on the board in a red banner, so a bad edit never hides a task.

Finished tasks move to `<store>/tasks/.done/`. A task is finished when its status is `done`, `dismissed` or `not-reproducible`. The store also holds a journal of every record change (`events.jsonl`), the board's log (`board.log`), saved ticket text and review comments, and your theme packs.

A record is written only when its bytes change. The board watches the tasks directory, so an unchanged sweep causes no reload.

[Tasks](./tasks.md) covers the fields and the statuses.

## The sweep

A sweep fills the store. It asks GitHub for the issues assigned to you, the PRs you wrote and the PRs assigned to you. It asks Linear for the tickets assigned to you. Then it groups what came back into tasks and updates the records.

The board runs a sweep as it opens and every five minutes after. Press `g`, or the **scan** button in the header, to sweep now.

A sweep leaves alone what somebody owns. It does not overwrite a status that an agent or you set. The one status it advances is `triaged`, which means nobody has picked the task up. A `triaged` task that gains an open PR moves to `pr-open`.

A sweep asks for open items only, so it also looks up by name every open ref the store holds that it did not get back. That is how a merged PR or a reassigned issue is noticed.

[The sweep](./scan.md) covers scope, the single-task refetch and the API quota.

## Correlation

Two refs are joined only by a link that a provider keeps.

- GitHub records which issues a PR closes (`closingIssuesReferences`).
- Linear records which PRs and issues are attached to a ticket.

Skeinboard never reads a link out of text. A `Fixes #123` in a PR body is not a link until GitHub records it as one. A wrong link would merge two unrelated jobs into one card with nothing to show it happened, so only filed links count.

A ref's kind comes from its URL. `owner/repo#123` names an issue and a PR the same way, and only `/pull/` or `/issues/` in the URL tells them apart.

## Task ids

A task id is assigned once and never recomputed. Branches, worktrees and agent tabs are named after it, so it has to stay put.

The id is `t-` followed by a slug of the ref the task is named after. An issue or ticket is preferred over a PR, because it outlives the attempts at it.

| Task holds                      | Id                  |
| ------------------------------- | ------------------- |
| issue `owner/repo#123`          | `t-owner-repo-123`  |
| Linear ticket `ENG-45`          | `t-eng-45`          |
| only PR `owner/repo#456`        | `t-owner-repo-456`  |
| no refs, started from the board | `t-<slug of title>` |

When an issue's task gains a PR, the task keeps its id. A second PR on the same issue gets a task named after that PR.

Press `c` on a card to copy its id.

## Statuses and lanes

A status is stored on the record. It says where the work is, and an agent or you set it.

| Status             | Meaning                                      |
| ------------------ | -------------------------------------------- |
| `triaged`          | on the board, not picked up                  |
| `queued`           | a job is queued for it                       |
| `running`          | an agent has claimed it                      |
| `needs-input`      | its agent stopped to ask you something       |
| `reproduced`       | its agent has seen the bug and is on the fix |
| `pr-open`          | the work is in a pull request                |
| `failed`           | its agent failed                             |
| `not-reproducible` | the bug could not be reproduced              |
| `done`             | finished                                     |
| `dismissed`        | set aside                                    |

A lane is the column a card sits in. A lane is computed every time the board is built and is never stored. It comes from the status, the state of each PR (CI, review decision, merge state), any hold on the task and the live state of its agent.

So you cannot drag a card between columns. To move a card, change what its lane is computed from. Push a fix, answer the agent, mark the draft ready, merge the PR. The card's buttons do these. [The board](./board.md#columns) lists what puts a card in each column.

## The app and the command

The board holds no rules of its own about tasks. The app and the `skbd` command call the same operations, so a button on a card and the matching command do the same thing to the same record.

This has three effects.

- Anything you do on the board, an agent or a script can do with `skbd`. See the [CLI reference](./cli-reference.md).
- An agent that records its progress with `skbd start`, `skbd note` or `skbd finish` shows up on the open board about a second later, because the board reloads when a record changes.
- The app keeps no state that matters. Quit it and open it again, and the board is the same.

The same functions compute lanes for the app and for `skbd board`, so the two always agree.

## What it writes to GitHub

Skeinboard reads GitHub and Linear. It writes to GitHub in four ways, each from a button on a card.

| Action                                     | On the card                                                        |
| ------------------------------------------ | ------------------------------------------------------------------ |
| mark your draft PR ready for review        | **mark ready**, then **confirm?**                                  |
| approve workflow runs held on another's PR | **approve ci**, then **confirm?**                                  |
| squash-merge an approved, green, clean PR  | **merge**                                                          |
| close the issue of a not-reproducible task | **close issue**, which shows the comment to edit before it is sent |

The card menu has the same four actions. Skeinboard writes nothing to Linear. Agents that the board starts push branches and open PRs under their own instructions, which [Agents](./agents.md) and [Reviews](./reviews.md) describe.

## From the command line

Every `skbd` command takes whatever you have for a task. A task id, a bare issue number, an `owner/repo#N` ref, a full URL and a Linear key all resolve to the same task.

```bash
skbd show 123
skbd show owner/repo#456
skbd show https://github.com/owner/repo/pull/456
```

The four GitHub writes are `skbd ready`, `skbd approve-ci`, `skbd merge` and `skbd close-issue`. The [CLI reference](./cli-reference.md) lists every command.
