# The sweep

A sweep reads your open work from GitHub and Linear, works out which issues, tickets and pull requests belong to the same job, and writes the result into the task store. The board runs sweeps for you.

## Sweep from the board

The board sweeps once as it opens and every five minutes after. To sweep now, press `g`, press the **scan** button in the header, or pick **Board > Scan GitHub and Linear** (`shift-cmd-r`).

The **scan** button shows a spinner while a sweep runs. When a sweep you asked for ends, the board shows one line with what changed.

```text
new 1 updated 37 merged 0 files written 3
```

The button's tooltip says when the last sweep ran and what it read. **⚠ no Linear** beside the button means the last sweep skipped Linear. A sweep that fails shows its error in a bar at the foot of the window until a later sweep works or you dismiss it.

The board asks the daemon for each sweep, and the daemon runs sweeps one at a time in the order they were asked for. [Agents](./agents.md#the-daemon) covers the daemon.

### How often it sweeps

Two settings in the **Sweeps** section of the settings window (`cmd-,`) decide when the board sweeps.

| Setting     | Default | What it does                                      |
| ----------- | ------- | ------------------------------------------------- |
| `ui.scan`   | `true`  | whether the board sweeps as it opens              |
| `ui.rescan` | `5m`    | how often it sweeps after that. `off` means never |

A duration is a number with `s`, `m` or `h`, and a bare number is seconds. The interval has a floor of 60 seconds. Changes to either setting take effect the next time the board opens.

Both settings are read by the `skbd` command that opens the board. An app opened another way, such as from Finder, sweeps only when you ask.

## What it fetches

The sweep reads GitHub through the `gh` program, so `gh` must be logged in. One GraphQL query asks for three things:

- open issues assigned to you
- open pull requests you authored
- open pull requests assigned to you

For each issue it also reads the pull requests GitHub says close it, whoever opened them. A PR that somebody else opened is marked as theirs.

From Linear it reads the unfinished tickets assigned to you, with their attachments.

A few smaller queries follow, each for the handful of PRs it matters to. They find workflow runs that are held for approval, date a change request that a later comment hid, count the review threads still waiting on the author, and check whether a failed check is a required one. A PR whose only failed checks are optional reads as passing.

## Limit the sweep to one org

With no scope set, the sweep covers everything of yours on GitHub. Set `github.org` under the GitHub plugin, in the **Plugins** section of the settings window, to cover one organization.

`SKBD_SCAN_ORG` overrides it for one run. `github.limit` and `linear.limit` are in the same section, each under its plugin. They set how many items each query asks for, and both default to 100.

## Linear and `LINEAR_TOKEN`

Linear is read only when `LINEAR_TOKEN` is in the environment the board was opened from. A personal API key and an OAuth access token both work.

```bash
LINEAR_TOKEN=lin_api_... skbd
```

Without the token the sweep covers GitHub only, and the header shows **⚠ no Linear**. Its tooltip reads `linear skipped: LINEAR_TOKEN not set, so tickets are missing`. A Linear outage or a rejected token gives the same badge with its own reason, and the GitHub half still runs.

A value that starts with `secret://` is a secret reference that nothing resolved. The sweep fails on it, because a broken secret setup that degrades quietly would leave tickets off the board for weeks.

The token is never written to the settings file. The board takes it from its own environment and hands it to the sweeps it asks for. No agent inherits it.

## How correlation works

Two refs are joined only when a provider holds a record that links them.

- GitHub records which issues a PR closes, and which PRs close an issue.
- Linear records a PR or an issue as an attachment on a ticket.

From those links the sweep builds tasks by fixed rules:

- A pull request is always its own task. Two PRs are never joined, however many issues or tickets they share.
- An issue or a ticket is its own task until a PR claims it. After that it is a reference on that PR's task, and on the task of every other PR that claims it.
- An issue and a ticket that link to each other, with no PR, are one task.
- A closed, unmerged PR claims nothing. It stays as history on the task that holds its issue.

## What it refuses to guess

- It does not read `Fixes #123` out of a PR body, a title or a branch name. A wrong link would merge two unrelated jobs into one card.
- It does not decide whether a bare `owner/repo#123` is an issue or a PR. The kind comes from the URL.
- A Linear attachment that came from the GitHub integration is the ticket's work. A GitHub link attached from anywhere else is recorded as background the ticket cites, and that PR does not become part of the ticket's task.
- A ref that a link names and the sweep did not fetch is looked up by name. It rides along as a reference and links nothing further. One that cannot be read is kept and marked `unresolved`.

## How results reach the store

The sweep matches each piece of work to the task that already holds its refs. A task keeps its id, so a branch or a worktree named after it stays valid. Work with no task gets a new record with status `triaged`, or `pr-open` when one of its PRs is open.

Refs the sweep did not see are kept. A ref that an agent attached by hand, or a PR outside the sweep's scope, stays on its task.

A sweep leaves a status alone once an agent or a person has set it. It moves a status in these cases only:

- `triaged` becomes `pr-open` when the task gains an open PR.
- `pr-open` goes back to `triaged` when the last PR closes without merging.
- `running` or `reproduced` is released when nothing on the task is open any more, or when a rebase job's PRs are no longer behind or conflicting.
- A `triaged` or `pr-open` task is set to `dismissed`, with the note `handed to <name>`, when its issue or ticket was assigned to somebody else and nothing of yours is still open on it. It comes back when the issue is assigned to you again.

### Records are written only when the bytes change

The store compares the rendered file with what is on disk and skips the write when they match. The sweep stamps `updated` only when a title, a status or a ref moved. A sweep that found nothing new therefore touches no file, the board's file watcher stays quiet, and the summary reads `files written 0`.

### Folding tasks together

A live task whose refs have all moved onto other tasks is folded into the task that took the most of them.

- The folded record gets status `dismissed` and the note `merged into <id>`.
- Its body is appended to the surviving record under a `## merged <id>` heading.
- Its worktree, branch and hold move to the surviving record when that record has none of its own.
- Its agents join the surviving record's list, after that record's own.

A task with no refs, such as one made with **+ new task**, is never folded. A folded or handed-off record that a later sweep matches to work again becomes live again.

Only the full sweep folds. A single-task refetch leaves a ref that another task holds where it is.

## What falls out of scope

The queries ask for open items that are yours. A PR that merges, an issue that closes and a ticket that is reassigned all stop matching, and the stored copy would say `open` for good. After each sweep, every open ref in the store that the sweep did not return is asked about by name.

## Refetch one task

Right-click a card and pick **refetch**, or press **refetch** at the foot of its details. A refetch brings one task up to date without sweeping the queue.

It asks GitHub about the refs the task holds and picks up any PR newly linked to its issues. With a Linear token it also rereads the task's tickets, takes on what they attach, and finds tickets of yours that attach one of the task's GitHub links. It saves each ticket's comments to `<store>/tickets/<KEY>.comments.md`, which the brief for review feedback quotes.

### Refetch on a push

The board can refetch a task as soon as its branch is pushed, from any repo and by you or an agent. The hook is installed from a terminal.

```sh
skbd hooks git            # name the hook in git's global config
skbd hooks git --remove   # take it out
```

The hook is a `pre-push` hook named `skeinboard` in git's global config, which takes git 2.54 or newer. `skbd hooks git` checks the `git` on your `PATH` first. When that git is older it changes nothing and says which git it found and how to get a newer one in front of it. An older git skips the hook without a word, so the command also names any older git further along your `PATH`, such as the one Apple ships at `/usr/bin/git`. It runs beside a repo's own hooks and replaces none of them. Git has no hook for after a push, so this one starts a process of its own that waits for the push to end and then asks the daemon for the refetch. It adds a fraction of a second to a push and cannot fail one.

A push concerns a task in three cases:

- the agent that pushed runs in one of the task's terminals
- the push ran in one of the task's worktrees
- the branch pushed is the head of one of the task's PRs, on a repo of the same name, so a push to a fork counts

Each refetch is an `action` entry in `board.log`. With no daemon running the push is logged and nothing is fetched. A push that failed is refetched too, since the hook cannot tell.

## Review feedback

The sweep saves what other people said on each ref that can carry feedback, in `<store>/feedback/`. It reads a ref again only when the ref's `updatedAt` has moved, so a quiet board costs no extra calls.

A comment waits on a task when all of these hold:

- the task has an open PR of yours
- somebody else wrote the comment
- it was written after that PR's last commit
- it is on the PR, on an issue the task holds, or on one of its Linear tickets

A review counts as a comment. Your own comments never count, and neither do a bot's conversation comments. A bot's review does count.

The task's details list the waiting comments under **SAID SINCE THE LAST PUSH**. Two actions sit with them, and both are in the card menu too.

| Action                  | What it does                                                      |
| ----------------------- | ----------------------------------------------------------------- |
| **address feedback**    | sends the comments to an agent                                    |
| **not review feedback** | sets the comments aside. A comment that arrives later waits again |

To ignore an author for good, add the login to `feedback.ignore` in the **Sweeps** section of the settings window. The value is a JSON list, such as `["ci-bot", "deploy-preview"]`.

## Held workflow runs

GitHub holds the Actions runs on a first-time contributor's PR until a maintainer approves them. The held runs are left out of the PR's status, so the PR can look green on the strength of the checks that did run. The sweep asks about every open PR that is somebody else's and records `ci: approval` on a held one. The PR's row on the card then reads `▶ approve ci`.

Press **approve ci** on the card, then **confirm?** within six seconds. A task with more than one held PR has one **approve CI on `#N`** item for each in the card menu.

> [!WARNING]
> Approving lets the author's workflow code run in your repo. Skeinboard approves only the runs on the commit GitHub reports as the PR's head at that moment.

## PRs that need a rebase

The sweep records each PR's merge state. A PR row reads `⚠ conflicts` or `↧ behind`, and the card has a **rebase** button that sends the rebase to an agent.

The header shows **rebase N** when N of your PRs conflict with their base or are behind it. A click copies a ready-made `/rebase-conflicting-prs` line for an agent session that has that skill. A fork branch whose author did not allow maintainer edits is never counted, because you cannot push to it.

## API quota

Every sweep and every refetch asks GitHub to price its GraphQL queries. The footer shows the share of the hourly allowance that is left, such as `github 87%`, and its tooltip has the detail.

Each run also adds a `quota` entry to `<store>/board.log`. The entry says what the run cost, how much of the allowance is left and until when, and how much other tools on the same account spent since the last reading. The line under it lists the cost of each step.

The latest reading is kept in `<store>/cache/rate.json`. The sweep runs three searches (issues assigned to you, PRs you opened and PRs assigned to you) and reads each 25 items at a time, because GitHub often answers a heavier query with a 502. A call that GitHub answers with a gateway error, or cuts off, is retried twice before the sweep fails.

## Plan usage

Next to the GitHub percentage the footer shows what is left of your coding plans, such as `claude 87%`, `codex 99%` and `copilot 98%`. A chip changes colour under 20% and says when the plan is back once it is spent. Its tooltip has the detail.

| Chip      | Where the number comes from                                                                                                                                                                                                                                                               |
| --------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `claude`  | the limits Claude Code prints for `claude -p /usage --no-session-persistence`. A full sweep runs it and keeps the answer in `<store>/cache/claude.json`. Claude Code answers this itself, so the read uses none of the plan. The chip shows the tightest of the session and weekly limits |
| `codex`   | the limits Codex writes into its own session files, read from the most recent session. It is as fresh as the last time Codex ran, and it shows the tighter of Codex's windows                                                                                                             |
| `copilot` | the premium requests left on your Copilot plan. A full sweep asks GitHub with `gh api copilot_internal/user` and keeps the answer in `<store>/cache/copilot.json`                                                                                                                         |

A plan with no reading has no chip. That covers a machine Codex has never run on, an account with no Copilot plan, and a Claude Code that is signed in with an API key.

## Cleanup after a sweep

Once the records are written, the sweep closes the agent terminals of finished tasks, closes lead agents that have idled past `agents.idleClose`, closes extra agents that have stopped, and removes the worktrees of finished tasks. [Worktrees and new tasks](./worktrees.md#clean-up-finished-tasks) describes what is kept.

When a sweep fails, the message names the step that failed and what `gh` returned. [Troubleshooting](./troubleshooting.md) lists the common causes.

## From the command line

`skbd scan` runs a sweep in a terminal, without the board or the daemon. The [CLI reference](./cli-reference.md) has every flag.

```bash
skbd scan
```

```text
github 42 item(s), linear 17 item(s), 23 link edge(s)
correlated into 38 task(s)
  new 1   updated 37   merged 0   files written 3
  + t-owner-repo-123  github:owner/repo#123
  ! rechecked 2 ref(s) that left the sweep's scope
```

Lines that start with `!` are notes. A sweep that skipped Linear says so in a note every time. A fold prints `= <from> folded into <into>`.

| Flag           | What it does                                               |
| -------------- | ---------------------------------------------------------- |
| `--dry-run`    | reports what would change and writes nothing               |
| `--json`       | prints the summary as JSON                                 |
| `--no-<name>`  | leaves one provider out of this run, as `--no-linear` does |
| `--task <id>`  | refetches one task and does not sweep                      |
| `--no-cleanup` | leaves finished tasks' agent tabs and worktrees in place   |

`skbd scan` reads `LINEAR_TOKEN` from its own environment. `skbd scan --help` prints the scope in effect. `--dry-run` writes no `quota` entry. `skbd scan --task <id>` prints `<id> refetched`, or `<id> is already current` when nothing moved.

The commands below do what the board's buttons do.

```bash
skbd feedback 123              # the comments that are waiting
skbd feedback 123 --dismiss    # set them aside as not review feedback
skbd approve-ci 123
skbd approve-ci 123 --pr owner/repo#130    # when the task has more than one held PR
skbd needs-rebase              # your PRs that conflict or are behind
skbd needs-rebase --all        # other people's too
```

`skbd feedback` and `skbd needs-rebase` take `--json`. The output of `needs-rebase` ends with the `/rebase-conflicting-prs` line.

The sweep settings can be set for one launch of the board.

```bash
skbd config set ui.rescan 10m
skbd ui --rescan 90s      # this launch only
skbd ui --no-rescan       # sweep only when asked
skbd ui --no-scan         # do not sweep as it opens
```
