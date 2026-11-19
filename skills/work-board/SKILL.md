---
name: work-board
description: >-
  Open the work board — one local web page correlating the GitHub issues assigned to you, the
  Linear tickets assigned to you, and the pull requests you have open, in four columns by what each
  piece of work is actually waiting on. One task is one job however many refs it spans, so a PR
  and the three tickets it closes are one row. Reads an on-disk store that the scan, the issue
  workers and the rebase sweep all write, and a file watcher pushes changes into the open tab.
  Each task can be handed to a Claude in its own herdr tab, and the board jumps you back to any
  agent that has blocked. Use when the user says "open the board", "what's on my plate", "show my
  work", "what needs me", "monitor my issues and PRs", "which agent is stuck", or asks what to
  pick up next.
allowed-tools: Bash(work *), Bash(work-scan*), Bash(work-ui*), Bash(herdr agent *), Bash(herdr tab *), Bash(gh auth status*), Read, Grep, Glob
argument-hint: '[--no-scan] [--port N] [--no-open] [--no-spawn]'
---

# work-board

Three systems hold your work and none of them agrees on what a unit of work is. GitHub has
issues and pull requests in one number space, Linear has tickets, and a single job routinely
spans several of each. The board's whole job is to collapse that into one row per job and then
answer the only question that matters at a glance, which is **who is this waiting on**.

## The shape of it

```
work-scan  ->  ~/.nx-work/tasks/*.md  ->  work-ui  ->  one page
 providers      the store, one file       watcher      grouped by
 + their        per task                  + SSE        who is blocked
 own links
```

Nothing is clever. The store is markdown with frontmatter, every reader re-reads the files, and
the watcher pushes one `invalidate` event when they change. That is why a worker recording a
status shows up in the browser a second later with nothing wired between them.

## 1. Refresh the store

```bash
work-scan
```

One GraphQL round trip per provider. GitHub returns the issues assigned to you and the PRs you
authored; Linear returns the tickets assigned to you.

**Correlation comes only from records the providers keep.** GitHub's `closingIssuesReferences`
says which issues a PR closes, and a Linear attachment says which PR is on a ticket. Both are
things someone or something explicitly filed. Scraping `Fixes #123` out of a body would be a
guess dressed as a fact, and a wrong edge silently fuses two unrelated jobs into one row.

**A pull request is always its own task.** Two PRs are never joined, however many issues or
tickets they share. An issue or a Linear ticket is its own task until a PR claims to fix it; from
then on it shows only as a reference on that PR's card, and on every other PR's card that claims
it too. An issue and a ticket linked to each other with no PR are one task. A closed, unmerged PR
claims nothing and stays as history on the issue it was for.

When an issue's task gains a PR it keeps its id, so a branch or worktree named after it stays
valid. A second PR on the same issue gets a task named after the PR.

Linear needs `LINEAR_TOKEN`, which comes from `secreq`. Without it the sweep covers GitHub only
and **says so in its output** rather than quietly handing you a board with no tickets on it. An
unresolved `secret://` ref is a different case and fails loudly, because a broken wrap that
degrades silently stays broken for weeks.

## 2. Open the board

```bash
work-ui --scan --rescan 5m --open
```

Start it in the background so the batch outlives the call, then report the URL. It binds
`127.0.0.1` on a free port and prints a tokened URL. The token is per-run and required on every
request, because binding loopback is not by itself authorization — every other process on this
machine can reach `127.0.0.1`, and this server can change a record's status.

It prints whether herdr is reachable, probed once at boot rather than per request.

`--rescan 5m` re-sweeps on that interval (`90s`, `1h`; a bare number is seconds; 60s minimum) so a board left open overnight is not reading yesterday.
N has a floor of 60, so a typo cannot turn the board into a GitHub API loop. The header says
when the last sweep ran, including for a sweep that changed nothing — **those write no files, so
no watcher event follows them**, and without a separate signal the header would keep claiming
the last real change was the last check.

Do **not** poll it. The page subscribes to `/events` and refetches itself.

## 3. Read the columns

| Column | What it means | What you do |
| --- | --- | --- |
| **todo** | triaged, nothing opened against it yet | pick one up, or press `w` to queue it |
| **active** | CI running, or an agent still working | nothing |
| **waiting on me** | conflicts, behind, red CI, changes requested, approved and landable, or an agent parked on a question | the only column that is a to-do list |
| **in review** | your PR, green and open, waiting on a reviewer | nudge, or nothing |
| **with others** | only somebody else's PR is open against it, and it is not waiting on you | nothing, or step in |
| **ready to merge** | approved, checks passed, and GitHub reports it mergeable and up to date | merge it. **Only shown when something is in it** |

Done and unparseable records are not columns. Done sits in a drawer at the bottom; an
unparseable record gets a red banner across the top, because it is rare and it means the board
is hiding something.

**A lane is computed, never stored**, so nothing drags between columns. Moving a card means
changing the PR or the agent state the lane is computed from, which is what the card's own
buttons do.

**Each column sorts by a different key**, because each answers a different question.
`waiting on me` leads with the cheapest move that unblocks the most — an idling agent first,
then an approved PR, then changes requested, red CI, conflicts, behind. `in review` sorts
**oldest first**: a record no sweep has changed in nine days is a PR where nothing has happened,
and that is the one that needs a nudge. Newest-first would bury it.

**An issue with a PR open against it is never `to start`**, whoever opened the PR. The scan
follows each assigned issue to the PRs that close it, so a community PR moves the issue to
`in review` and shows `@author` on the PR row. Problems on somebody else's PR (conflicts, red
CI, changes requested) are shown on the card but do not make it your move, since they are the
author's to fix first. The card's `rebase` button is still there when you choose to step in, and
`work needs-rebase --all` includes their PRs. An approved community PR that is clean *is* your
move, because landing it is yours to do.

**Changes requested says whose turn it is.** GitHub shows `CHANGES_REQUESTED` both before and
after the author pushes, so the scan compares the last commit's date with the newest request.
On your PR, nothing pushed since means it is your move, and a push since means it is back with
the reviewer. On somebody else's PR, a push after *your* review brings it back to you. A rebase
counts as a push, which is right: there is something new to look at.

**Stacked PRs are read as a stack.** A PR whose base branch is another open PR's head cannot
land until the one under it does, whatever its own reviews say. So an approved PR in the middle
of a stack is *not* your move; it stays in review with a badge naming what it waits on. In a
column, each stacked card is indented beneath its parent with a dashed edge, and the `↓ on #N`
and `↑ #N` chips jump along the stack. The bottom card is the one to act on.

**An agent on a task outranks the task's problems.** A `running` or `queued` task is in motion
even while its PR is still stale or red, because that is what the agent is there to fix. If
herdr says the agent's tab is gone, the claim is treated as stale and the card goes back to
where its PR state puts it, badged `its agent's tab is gone`.

`laneOf`, `urgencyOf` and `sortLane` are pure functions of a record in `work-lib/store.js`, so
the terminal board and the web board cannot disagree, and the ordering is unit-tested without a
browser.

Measured on the live queue 2026-11-18: 90 todo, 11 waiting on me, 15 in review.

### Keys

`j` `k` move down and up a column, `h` `l` and `1`-`4` move between columns, `enter` opens the
PR (or the issue if there is none), `w` works it, `b` rebases it, `f` focuses its herdr tab, `c`
copies the task id, `t` changes theme, `m` mutes, `/` filters, `g` scans, `r` reloads, `d` opens the done drawer, `?` lists all
of them. Selection survives a refetch, so a scan landing mid-read does not move your place.

### Holding a task, and ordering a column

**A hold** says "I looked, this is waiting on somebody else", which the refs cannot always tell.
`work hold <id>` (or *waiting on the community* in the card menu) moves the task to `with
others`. It records each open PR's last commit and **lapses on its own when one moves**, so the
card comes back when the other person acts. `work release <id>` takes it back sooner. An agent
that stopped to ask still outranks a hold.

**Order.** `o`, or the header button, cycles a column's order: *smart* (the per-column order
above, which keeps stacks together), *last update* (newest GitHub activity on any ref) and
*last commit*. The choice persists.

### What "work it" does, and the action log

The button's label says what it will start, because it depends on the card. An issue with
nothing open gets a worker in a tab of its own: `work spawn` makes the worktree from the remote
base, writes the brief, and the tab that opens *is* the worker. It does not go through
`/work-assigned-issues`, which is the batch driver and would open a second tab. A PR with a failed check gets an agent told to find
out why CI is red (starting with whether the base branch has the same failure). A PR with
unanswered changes requested gets one told to address the review. Any other open PR gets one
told to work out what it needs next. PR agents are sent to a worktree for the PR's branch and
told to record it, so the board can remove it when the task is done.

While a tab is opening the button shows a spinner and reads `starting`, and cannot be pressed
again. Opening one takes several seconds.

**Linear needs a token.** `work-ui` is wrapped with secreq (`secreq wrap work-ui --secret
LINEAR_TOKEN`), so starting it asks for approval once and the scan then reads Linear. The server
keeps the token out of every child except `work-scan`. Without it the scan still runs, GitHub
only: the log says `linear skipped` on every sweep and the header shows `⚠ no Linear`. A bare
`work-scan` in a terminal is not wrapped and is always GitHub only.

Each sweep also prints a line there (how many tasks are new, changed or folded together, and
anything it flagged), whether it was started by the timer or the button.

Every action taken from the board (status changes, holds, queued requests, spawned and focused
agents, refetches, scans) prints one line to the `work-ui` terminal with the time, the task and
whether it worked, and is appended to `~/.nx-work/events.jsonl`. Reads are not logged.

### The card menu

Right-click a card for its own menu, themed like the rest and with the pack's sounds: open each
PR and issue, **refetch from GitHub**, work it, rebase it, focus its agent, copy the id or the
link, and mark it done, dismissed or triaged. Arrow keys and `enter` work inside it.

Refetch brings that one task up to date without sweeping the queue: `work-scan --task <id>`
asks GitHub about exactly the refs the task holds and picks up any PR newly linked to its
issues.

**The sweep also rechecks what fell out of its own scope.** It asks for *open* issues and PRs,
so a PR that merges simply stops matching and the stored copy would say `open` forever. Every
open ref the store holds that the sweep did not return is now asked about by name.

### The look

The board picks **one theme pack per load**. A pack is a directory of plain files — a
`theme.json`, images and sounds — so themes ship separately from the board and install without
a rebuild. Four are built in: Ocarina of Time, Banjo-Kazooie, Super Mario 64, Metroid Prime.

```bash
work themes                     # packs found, and anything broken
work theme install ./my-theme   # validate, then copy into ~/.nx-work/themes
```

A pack may also carry a quiet music loop and any number of backdrops, images or videos, shown
behind translucent columns. One backdrop is picked at random with the theme. A video loops
unless its entry says otherwise, and one that plays once settles on a still when it ends. Each
column can have its own sound, played as the cursor enters it and meant to match its icon. A pack controls the palette, the icons, which icons move, the hint lines, the six sounds,
and two layout choices: selection style and density. Column order is fixed in every theme,
because where a column sits is muscle memory. Metroid runs compact; Mario 64 selects with an outline instead of Z-target brackets. The
format is in `themes/README.md`.

The current theme's name sits in the bottom bar; clicking it opens the picker. Packs are down
the left; the chosen pack's backdrops and music tracks are on the right. Nothing chosen means a
random pick on each load. Choosing one highlights it and keeps it, per theme, and `clear` (or
clicking it again) goes back to chance. A pack that fails validation is listed in the picker
with the reason, not silently dropped.

**Sound without a click.** A browser only lets a page start audio by itself once you have allowed
it for that site, and it remembers that per address, port included. The board therefore asks for
port 29750 by default so the address is the same every run. Allow sound once (Chrome: the icon
left of the URL, Site settings, Sound: Allow; Safari: Settings for This Website, Auto-Play: Allow
All; Firefox: the permissions icon, Autoplay: Allow Audio and Video) and it stays allowed. `t` picks another pack (and unpins), `m` mutes sound and music, `v` toggles the backdrop, `?theme=<id>` pins one, which is what makes a visual bug
reproducible. Sounds fire on moving, changing column, acting on a card, a sweep finishing, and
an agent blocking — the last two are the ones worth hearing with the board in another window.

**The built-in art is original and the sounds are synthesized** (`tools/make-sfx`). Nothing is
taken from a game. A pack built from assets you own installs into your own directory and never
enters the repo.

## 4. Keeping it current while you work

Three different things keep the board honest, and they are not interchangeable.

**A worker records its own progress.** One call claims a task and says where the work is
happening, and one call ends it. Half-written claims are what make the board lie about who is on
what, so prefer these over a `set` plus three `field`s.

```bash
work start 37815 --agent tab-4 --branch fix/37815 --sessionUrl <url>
work note 37815 "reproduced on 23.1.2, the daemon drops the watcher"
work finish 37815 --pr https://github.com/nrwl/nx/pull/37884
```

`start` sets `running` and stamps `startedAt`, so the card shows how long the agent has been at
it. `finish` attaches the PR and moves to `pr-open`. Both clear any pending request.

**The scan advances only what nobody owns.** A sweep never overwrites a lifecycle a worker is
holding. The one exception is a record still sitting at `triaged`, which by definition nobody
has picked up: if its refs now include an open PR, the sweep moves it to `pr-open`. Without that
rule the status column reads `triaged` next to an open PR forever.

**Background agents get their own herdr tab.** Pressing `w` or `b` on a card opens a tab, starts
Claude in it, and submits a prompt built from the task's own refs. The task records which tab it
got, so the board can take you back to it.

```bash
work spawn 37815 --action work     # or --action rebase
work agents                        # every task with a tab, blocked first
work focus 37815                   # jump to its tab
```

`f` on a card does the same jump, and the header grows a pulsing **N blocked** button whenever an
agent has stopped — one click lands you in the tab that is waiting on you. That button is the
whole point of the integration: a blocked agent is invisible until you go looking, and this makes
it the loudest thing on the page.

**An agent's status is read live, never stored.** A stored status is a lie within seconds. The
board joins `herdr agent list` on the pane id each time it builds, so a pane that is gone reads
as `gone` rather than as whatever it was doing when it died. Join on the pane, not the agent
name: a name can be reused by a later spawn and a pane cannot.

**`idle` does not mean finished.** herdr cannot tell "done" from "waiting on a question", so the
board never treats a quiet agent as success. It says `idle` and leaves the judgement to you.

Without herdr, `w` and `b` fall back to the queue, and a drainer picks the work up:

```bash
work requests --json        # what the board has asked for
work take --json            # claim the oldest, clearing it
```

`take` clears the request in the same write, which keeps two drainers off one task — the second
sees an empty queue rather than a request somebody is already working.

## 5. The two follow-through workflows

The board identifies work. These two do it.

**Stale PRs.** `mergeStateStatus` is the only field that reports a merely-behind branch;
`mergeable` calls one of those `MERGEABLE`, so a board reading `mergeable` alone would show 0
when 4 PRs needed a rebase.

```bash
work needs-rebase          # prints the set, and the command for it
```

It emits a ready-made `/rebase-conflicting-prs <refs>` line, and the header's `rebase N` button
copies the same line to the clipboard. Run it, then re-scan to pick up the new state. The rebase
itself is local and reversible; the force-push at the end is the one public act, and it needs
your approval regardless.

**Untouched issues.** `/work-assigned-issues` scores the `todo` column and fans background
workers at the ones an agent can land, each in its own worktree and Polygraph session, each
ending at a draft PR. Those workers write this same store, so their progress appears on the
board as they go.

## Addressing a task

Every command takes whatever you already have — a task id, a bare issue number, an
`owner/repo#N` ref, a full URL, or a Linear key.

```bash
work show 37815                 # bare issue number
work show nrwl/nx#37883         # the PR on that same task
work board
work list --lane mine
work set 37815 done
work attach 37815 <pr-url>      # hang a new PR on an existing task
work note 37815 "what I found"
```

A PR ref and the issue it closes resolve to the **same task**, which is the correlation paying
off at the command line.

## What it will not do

- **It writes to GitHub in exactly one way.** A draft PR of yours can be marked ready for review
  from its card (`work ready <id>`). The board asks first, because that notifies the PR's
  reviewers. Nothing else here writes to GitHub or Linear. Every outward-facing act stays in the workflow that owns it, behind the approval that
  workflow already has.
- **It launches agents only through `work spawn`.** The handler never builds a command. It
  passes a task id that must match `t-<id>` *and* resolve to a record on disk, and the prompt
  comes from a fixed template chosen by the action. Nothing a caller sends reaches a shell.
  Start it with `--no-spawn` to turn the capability off entirely.
- **It holds no state of its own.** Kill it and restart it and nothing is lost, because the
  files are the truth.

## Changing the UI

The page is React, bundled by esbuild into a committed artifact so `work-ui` needs no build step
and no network at run time.

```bash
cd ~/repos/work-board
npm run build      # tools/work-lib/ui/*.tsx -> tools/work-lib/generated/board.js
npm run watch      # rebuild as you edit
npm test           # every spec
```

Source is `tools/work-lib/ui/`. **Re-run the build after editing anything there** or the served
board keeps the old bundle. `generated/board.js` is committed on purpose, so a fresh clone runs
without a build and without a network.

## Configuration

`NX_WORK_DIR` (`~/.nx-work`), `WORK_SCAN_ORG` (`nrwl`), `WORK_DEFAULT_REPO` (`nrwl/nx`),
`WORK_SCAN_GH_LIMIT` (100), `WORK_SCAN_LINEAR_LIMIT` (100), `LINEAR_TOKEN` (via `secreq`).

Everything lives in `~/repos/work-board`, symlinked into `~/.local/bin` (the three commands) and
`~/.claude/skills/work-board` (this file). It depends on nothing in the nx checkout.
