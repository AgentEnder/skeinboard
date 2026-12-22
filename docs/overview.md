# How Skeinboard works

One job often spans an issue, a pull request or two, and sometimes a Linear ticket. Skeinboard folds them into one task and shows your tasks on a board, in columns by who each one is waiting on.

1. A **sweep** reads your open work from GitHub, and from [Linear](./linear.md) if you connect it.
2. It groups what is linked together into **tasks**, and saves each one as a markdown file in the **store**.
3. The **board** reads the store and puts each task in a column.
4. You act on a task from its card, and **agents** act on it with the `skbd` command. Both change the same file.

## One task per job

A task is one piece of work and the refs that belong to it. A ref is a GitHub issue or pull request, or a Linear ticket.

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

A record is a plain file that you can read and edit by hand.

Finished tasks move to `<store>/tasks/.done/`. A task is finished when its status is `done`, `dismissed` or `not-reproducible`. The store also holds a journal of every record change (`events.jsonl`), the board's log (`board.log`), saved ticket text and review comments, and your theme packs.

[Tasks](./tasks.md) covers the fields and the statuses.

## The sweep

A sweep fills the store. It asks GitHub for the issues assigned to you, the PRs you wrote and the PRs assigned to you. With a token for Linear it also asks for the tickets assigned to you. Then it groups what came back into tasks and updates the records.

The board runs a sweep as it opens and every five minutes after. Press `g`, or the **scan** button in the header, to sweep now.

A sweep leaves alone what somebody owns. It does not overwrite a status that an agent or you set. The one status it advances is `triaged`, which means nobody has picked the task up. A `triaged` task that gains an open PR moves to `pr-open`.

[Sweeps](./scan.md) covers scope, the single-task refetch and the API quota.

## What counts as a link

Two refs join only on a link that GitHub or Linear keeps. GitHub records which issues a pull request closes, and Linear records what is attached to a ticket. Skeinboard never reads a link out of text, because one wrong guess would merge two unrelated jobs into one card. [Sweeps](./scan.md#how-correlation-works) has the exact rules.

## Statuses and lanes

A status is stored on the task. It says where the work is, such as `running` or `pr-open`, and an agent or you set it. [Tasks](./tasks.md#statuses) lists them all.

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

Skeinboard writes to GitHub in eight ways. Four have a button on a card.

| Action                                     | On the card                                                        |
| ------------------------------------------ | ------------------------------------------------------------------ |
| mark your draft PR ready for review        | **mark ready**, then **confirm?**                                  |
| approve workflow runs held on another's PR | **approve CI**, then **confirm?**                                  |
| squash-merge an approved, green, clean PR  | **merge**                                                          |
| close the issue of a not-reproducible task | **close issue**, which shows the comment to edit before it is sent |

The card menu has the same four actions. The other four are in the [review pane](./review-pane.md).

| Action                        | In the review pane                                           |
| ----------------------------- | ------------------------------------------------------------ |
| post your review of a PR      | **post review**, which shows everything that will be posted  |
| resolve a review thread       | **resolve** on the thread                                    |
| push the task's local commits | **push**                                                     |
| open a PR from the branch     | **create PR**, which shows the title and description to edit |

Skeinboard writes nothing to Linear. Agents that the board starts push branches and open PRs under their own instructions, which [Agents](./agents.md) and [Reviews](./reviews.md) describe.

## From the command line

Every `skbd` command takes whatever you have for a task. A task id, a bare issue number, an `owner/repo#N` ref, a full URL and a Linear key all resolve to the same task.

```bash
skbd show 123
skbd show owner/repo#456
skbd show https://github.com/owner/repo/pull/456
```

The four writes on a card are also `skbd ready`, `skbd approve-ci`, `skbd merge` and `skbd close-issue`. The four in the review pane have no command. The [CLI reference](./cli-reference.md) lists every command.
