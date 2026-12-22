# Sweeps

A sweep reads your open work from GitHub, works out which issues and pull requests belong to the same job, and writes the result into the task store. If you have [connected Linear](./linear.md), it reads your tickets too. The board runs sweeps for you.

## Sweep from the board

The board sweeps once as it opens and every five minutes after. To sweep now, press `g`, press the **scan** button in the header, or pick **Board > Scan Every Provider** (`shift-cmd-r`).

The **scan** button shows three pulsing dots while a sweep runs. When a sweep you asked for ends, the board shows one line with what changed.

```text
new 1 updated 37 merged 0 files written 3
```

The button's tooltip says when the last sweep ran. A sweep that fails shows its error in a bar at the foot of the window until a later sweep works or you dismiss it.

The board asks the daemon for each sweep, and the daemon runs sweeps one at a time in the order they were asked for. [Terminals](./terminals.md#the-daemon) covers the daemon.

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

With a Linear token it also reads the unfinished tickets assigned to you, with their attachments.

Optional checks do not count against a PR. One whose only failed checks are optional reads as passing.

## Limit the sweep to one org

With no scope set, the sweep covers everything of yours on GitHub. Set `github.org` under the GitHub plugin, in the **Plugins** section of the settings window, to cover one organization.

`SKBD_SCAN_ORG` overrides it for one run. `github.limit` and `linear.limit` are in the same section, each under its plugin. They set how many items each query asks for, and both default to 100.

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

## How results reach the store

The sweep matches each piece of work to the task that already holds its refs. A task keeps its id, so a branch or a worktree named after it stays valid. Work with no task gets a new record with status `triaged`, or `pr-open` when one of its PRs is open.

Refs the sweep did not see are kept. A ref that an agent attached by hand, or a PR outside the sweep's scope, stays on its task.

A sweep leaves a status alone once an agent or a person has set it. It moves a status in these cases only:

- `triaged` becomes `pr-open` when the task gains an open PR.
- `pr-open` goes back to `triaged` when the last PR closes without merging.
- `running` or `reproduced` is released when nothing on the task is open any more, or when a rebase job's PRs are no longer behind or conflicting.
- A `triaged` or `pr-open` task is set to `dismissed`, with the note `handed to <name>`, when its issue or ticket was assigned to somebody else and nothing of yours is still open on it. It comes back when the issue is assigned to you again.

### Folding tasks together

A live task whose refs have all moved onto other tasks is folded into the task that took the most of them.

- The folded record gets status `dismissed` and the note `merged into <id>`.
- Its body is appended to the surviving record under a `## merged <id>` heading.
- Its worktree, branch and hold move to the surviving record when that record has none of its own.
- Its agents join the surviving record's list, after that record's own.

A task with no refs, such as one made with **+ new task**, is never folded. A folded or handed-off record that a later sweep matches to work again becomes live again.

Only the full sweep folds. A single-task refetch leaves a ref that another task holds where it is.

## What falls out of scope

A sweep asks for open items that are yours, so a PR that merged or an issue that was reassigned is missing from the answer. The sweep then looks each of those up by name, and the card catches up.

## Refetch one task

Right-click a card and pick **refetch**, or press **refetch** at the foot of its details. A refetch brings one task up to date without sweeping the queue.

It asks GitHub about the refs the task holds and picks up any PR newly linked to its issues. With a Linear token it also rereads the task's tickets, takes on what they attach, and finds tickets of yours that attach one of the task's GitHub links. It saves each ticket's comments to `<store>/tickets/<KEY>.comments.md`, which the brief for review feedback quotes.

### Refetch on a push

The board can refetch a task as soon as its branch is pushed, from any repo and by you or an agent. The built-in `git` plugin installs the hook, from a terminal.

```sh
skbd hooks git            # name the hook in git's global config
skbd hooks git --remove   # take it out
```

The hook needs git 2.54 or newer, and the command tells you if yours is too old. An older git ignores the hook without a warning, so the command also lists any older git on your `PATH`, such as Apple's `/usr/bin/git`. The hook runs beside a repo's own hooks. It cannot make a push fail.

A push concerns a task in three cases:

- the agent that pushed runs in one of the task's terminals
- the push ran in one of the task's worktrees
- the branch pushed is the head of one of the task's PRs, on a repo of the same name, so a push to a fork counts

## Review feedback

The sweep saves what other people said on each ref that can carry feedback, in `<store>/feedback/`. It rereads a ref only when something on it changed.

A comment waits on a task when all of these hold:

- the task has an open PR of yours
- somebody else wrote the comment
- it was written after that PR's last commit
- it is on the PR, on an issue the task holds, or on one of its Linear tickets

A review counts as a comment. Your own comments never count, and neither do a bot's conversation comments. A bot's review does count.

The task's details list the waiting comments under **FEEDBACK**. Two actions sit with them, and both are in the card menu too.

| Action               | What it does                                                      |
| -------------------- | ----------------------------------------------------------------- |
| **address feedback** | sends the comments to an agent                                    |
| **dismiss feedback** | sets the comments aside. A comment that arrives later waits again |

To ignore an author for good, add the login to `feedback.ignore` in the **Sweeps** section of the settings window. The value is a JSON list, such as `["ci-bot", "deploy-preview"]`.

## Held workflow runs

GitHub holds the Actions runs on a first-time contributor's PR until a maintainer approves them. The held runs are left out of the PR's status, so the PR can look green on the strength of the checks that did run. The sweep asks about every open PR that is somebody else's and records `ci: approval` on a held one. The PR's row on the card then reads `▶ approve ci`.

Press **approve CI** on the card, then **confirm?** within six seconds. A task with more than one held PR has one **approve CI on `#N`** item for each in the card menu.

> [!WARNING]
> Approving lets the author's workflow code run in your repo. Skeinboard approves only the runs on the commit GitHub reports as the PR's head at that moment.

## PRs that need a rebase

The sweep records each PR's merge state. A PR row reads `⚠ conflicts` or `↧ behind`, and the card has a **rebase** button that sends the rebase to an agent.

The header shows **rebase N** when N of your PRs conflict with their base or are behind it. A click copies a request that names them, for you to paste to an agent. A fork branch whose author did not allow maintainer edits is never counted, because you cannot push to it.

## API quota

Every sweep and every refetch asks GitHub to price its GraphQL queries. The footer shows the share of the hourly allowance that is left, such as `github 87%`, and its tooltip has the detail.

Each run also adds a `quota` entry to `<store>/board.log`, which says what the run cost and what other tools on the same account spent.

## Plan usage

Next to the GitHub percentage the footer shows what is left of your coding plans, such as `claude 87%`, `codex 99%` and `copilot 98%`. A chip changes colour under 20% and says when the plan is back once it is spent. Its tooltip has the detail.

| Chip      | What it shows                                                                  |
| --------- | ------------------------------------------------------------------------------ |
| `claude`  | the tighter of the session and weekly limits. Reading it uses none of the plan |
| `codex`   | the tighter of Codex's limits, as of the last time Codex ran                   |
| `copilot` | the premium requests left                                                      |

A plan with no reading has no chip. That covers a machine Codex has never run on, an account with no Copilot plan, and a Claude Code that is signed in with an API key.

## Cleanup after a sweep

Once the records are written, the sweep closes the agent terminals of finished tasks, closes lead agents that have idled past `agents.idleClose`, closes extra agents that have stopped, and removes the worktrees of finished tasks. [Worktrees](./worktrees.md#clean-up-finished-tasks) describes what is kept.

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

Lines that start with `!` are notes. A sweep with no Linear token says so in a note, which you can ignore if you do not use Linear. A fold prints `= <from> folded into <into>`.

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

`skbd feedback` and `skbd needs-rebase` take `--json`. The output of `needs-rebase` ends with a request to rebase those PRs, for you to hand to an agent.

The sweep settings can be set for one launch of the board.

```bash
skbd config set ui.rescan 10m
skbd ui --rescan 90s      # this launch only
skbd ui --no-rescan       # sweep only when asked
skbd ui --no-scan         # do not sweep as it opens
```
