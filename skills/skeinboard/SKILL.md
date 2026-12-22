---
name: skeinboard
description: >-
  Open Skeinboard — one local web page correlating the GitHub issues assigned to you, the
  Linear tickets assigned to you, and the pull requests you have open, in four columns by what each
  piece of work is actually waiting on. One task is one job however many refs it spans, so a PR
  and the three tickets it closes are one row. Reads an on-disk store that the scan, the issue
  workers and the rebase sweep all write, and a file watcher pushes changes into the open tab.
  Each task can be handed to a Claude in a terminal of its own, and the board jumps you back to any
  agent that has blocked. Use when the user says "open the board", "what's on my plate", "show my
  work", "what needs me", "monitor my issues and PRs", "which agent is stuck", or asks what to
  pick up next.
allowed-tools: Bash(skbd *), Bash(herdr agent *), Bash(herdr tab *), Bash(gh auth status*), Read, Grep, Glob
argument-hint: '[--no-scan] [--rescan 5m] [--theme <id>] [--no-spawn]'
---

# skeinboard

Three systems hold your work and none of them agrees on what a unit of work is. GitHub has
issues and pull requests in one number space, Linear has tickets, and a single job routinely
spans several of each. The board's whole job is to collapse that into one row per job and then
answer the only question that matters at a glance, which is **who is this waiting on**.

## The shape of it

```
skbd scan  ->  ~/.nx-work/tasks/*.md  ->  work ui  ->  one window
 providers      the store, one file       a native     grouped by
 + their        per task                  macOS app    who is blocked
 own links
```

Nothing is clever. The store is markdown with frontmatter, every reader re-reads the files, and
the app watches the directory and reloads when they change. That is why a worker recording a
status shows up on the board a second later with nothing wired between them.

## 1. Refresh the store

```bash
skbd scan
```

One GraphQL round trip per provider. GitHub returns the issues assigned to you, the PRs you
authored and the PRs assigned to you; Linear returns the tickets assigned to you.
A PR assigned to you that somebody else opened is marked as theirs, so its task sits in the
with-others column until the rules for an approved community PR move it.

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
skbd
```

The board is a native macOS app, written in Rust, in `app/`. A bare `skbd` opens it, the same as
`skbd ui`, and stays attached to print the board's log. The app holds no logic of its own about tasks. It reads the board through the
library that `skbd board --json --full` prints from, and every button calls the operation a `skbd` command
calls, in `crates/skbd-ops`. The app, the CLI and the agents share one set of rules.

It sweeps once as it opens and every five minutes after, so a board left open overnight is not
reading yesterday. `ui.scan` and `ui.rescan` in the settings change that for good, and
`--no-scan`, `--no-rescan` and `--rescan 10m` (`90s`, `1h`; a bare number is seconds) change it
for one launch. The interval has a
floor of 60 seconds, so a typo cannot turn the board into a GitHub API loop. The header says when
the last sweep ran, including for a sweep that changed nothing.

`--theme <id>` starts on one pack, and `--no-spawn` keeps cards from opening agents.

The app watches `~/.nx-work/tasks` and reloads itself when a record changes. Do **not** poll it.

## 3. Read the columns

| Column | What it means | What you do |
| --- | --- | --- |
| **todo** | triaged, nothing opened against it yet | pick one up, or press `w` to queue it |
| **active** | CI running, or an agent still working | nothing |
| **waiting on me** | conflicts, behind, red CI, changes requested, approved and landable, an approved community PR that is not green, your draft with green CI, or an agent parked on a question | the only column that is a to-do list |
| **in review** | your PR, green, out of draft and open, waiting on a reviewer | nudge, or nothing |
| **with others** | only somebody else's PR is open against it, and it is not waiting on you | nothing, or step in |
| **ready to merge** | approved, checks passed, and GitHub reports it mergeable and up to date | merge it. **Only shown when something is in it.** A PR you sent an agent to address feedback on is not ready until the agent reports back or a new commit lands |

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

**A merged task does not go back to `to start` while its ticket has an open PR in another
task.** A ticket can take several PRs, each a task of its own. Once this task's PR has merged
it counts as done, and the task with the open PR carries the ticket. If no open PR is left on
the ticket anywhere and the ticket is still in progress, the task goes to `your move` saying every
PR merged and the ticket is open, because what is left is closing it or saying what it still
needs. A ticket nobody started (backlog, todo) stays `to start`.

**Your draft with green CI is your move.** Nobody reviews a draft, so it is not in review until
you mark it ready, and the card's `ready` button does that. A draft whose checks are still
running is `in progress`, and one with no checks at all stays `in review`. Somebody else's draft
is theirs to mark ready.

**A task can be started with no issue, ticket or PR behind it.** The header's `+ new task`
button (`n`, `cmd-n`, or **New Task…** in the menu) asks what the agent should do and which
repos it needs a worktree in. `skbd launch "what to do" --repos owner/a,owner/b` is the same
thing from a terminal, and `--dry-run` says what it would make.

- The task is `t-<first line as a slug>`, marked `adhoc`, with no refs. Its title is the first
  line, and everything asked is kept in its body.
- Each repo named gets a worktree at `<worktreeRoot>/<repo>/skbd-<slug>` on the one new branch
  `skbd/<slug>`, cut from that repo's default branch. The agent's tab opens in the first. With
  no repo it opens in your home folder.
- The repos offered are the ones with a checkout here: the default repo, `checkouts`, and any
  repo with work on the board.
- The agent's brief (`start`, which a repo's `prompts` can add to) tells it to open a draft PR
  and run `skbd finish <id> --pr <url>`. `skbd adopt <pr-url>` from its pane ties the PR to the
  same task. If a sweep made a task for the PR first, that task is folded into this one.
- It starts a review loop like "work it" does.
- A sweep leaves a task with no refs alone. When the task finishes, `skbd cleanup` removes every
  worktree listed under `worktrees:` in its record, each from its own repo, with the same care
  as any other: one holding uncommitted work is left and reported.

**A brief is written from a template, which the `prompts` setting can change.** The setting is
keyed by `owner/repo` (or `"*"` for every repo) and then by brief. Every entry is a file.
`skbd prompt` edits it:

```
skbd prompt                                      # list what is set
skbd prompt nrwl/nx review-mine "text"           # add to that brief in one repo
skbd prompt nrwl/nx rebase --file ~/rebase.md    # keep it in a file of your own
skbd prompt nrwl/nx rebase --replace             # use it in place of the brief
skbd prompt '*' rebase --file ~/template.md      # the template every repo's rebase uses
skbd prompt '*' all "text"                       # added to every brief in every repo
skbd prompt nrwl/nx review-mine --clear
```

| Brief | Sent when |
| --- | --- |
| `all` | added to every brief |
| `work` | added to `issue`, `ticket` and `pr` |
| `issue` | "work it" on an issue |
| `ticket` | "work it" on a ticket |
| `pr` | "look at it" on a PR |
| `ci` | "fix CI" |
| `rebase` | a rebase |
| `restack` | the PR under a stacked one has new commits |
| `address` | review feedback is to be answered |
| `review` | added to `review-mine` and `review-theirs` |
| `review-mine` | a review of your PR, which in a review loop is the agent's own work |
| `review-theirs` | a review of anybody else's PR |
| `fix` | a review loop sends the agent to fix what a review found |
| `start` | a new task is started from the board |
| `ask` | you typed what to tell the agent |

Under `"*"`, the entry named for a brief is its template, and the board's own is used when there
is none. `all`, `work` and `review` have no template and are added to the briefs they cover. A
repo's entries are added widest first (`all`, then `work` or `review`, then the brief) as a
section after the brief. One marked `"replace": true` is used in place of the brief and drops
everything wider. Templates and entries name values as `{{task}}`, `{{pr}}` and so on, and the
settings window lists each brief's fields. A rewritten brief must keep the steps that report back
(`skbd verdict`, `skbd set … pr-open`, `skbd finish`), because they are how the board hears the
work is done. A file path starting `~/` is under home, and a bare one sits beside the settings file.
`skbd spawn <id> --action review --dry-run` says which instructions a brief would take.

**"Work it" reviews its own PR until a review passes.** When work on an issue or ticket hands
back a PR of yours (`pr-open`), the board starts a review of it. A verdict of `changes-needed`
sends the task's lead agent a brief to fix the blocking findings, and its next `pr-open` starts the
next review. A `passed` verdict ends the loop. So does the last round allowed, which is
`work.reviewRounds` (5 per reviewer; 0 turns the loop off; the count starts again whenever a different agent takes the review over): the card then becomes your move and says the
review found changes needed. The card shows `review loop 2/5` while it runs, and the menu's
`stop its review loop` or `skbd loop <id> off` ends it by hand.

- **A pass is followed by a second opinion from the other agent.** When the work and its reviews
  were Claude's and `codex` is installed, the first `passed` hands the PR to Codex for one more
  review, and the other way round. Its `changes-needed` goes back to the task's lead agent to
  fix, and Codex reviews again. Its `passed` ends the loop. The round count starts again for
  the second reviewer, so it gets the same `work.reviewRounds` rounds the first one had. `work.secondReviewer` is `auto`, an
  agent's name, or `off`. The card's chip reads `codex review 1/5` while it runs, and the task counts as in motion while that reviewer works. A verdict chip is hidden while a loop runs, because the loop is about to replace it.
- The second reviewer is added to the end of the task's `agents:` list, as an extra agent in a
  tab labelled `<task>-review`. The task's lead agent keeps its place and gets the fixes, and
  the card shows one more state chip for the reviewer. Its tab stays open while its review is in
  progress. Once it has stopped, the next step or the next sweep closes the tab and drops its
  entry. A second reviewer of the same kind left from an earlier round is closed before the next
  one opens. A reviewer that stops without recording a verdict leaves the task `running`;
  `skbd loop <id> off` and a status change clear it.
- **An existing PR of yours can be put through it.** The card menu's `review and fix until it
  passes`, or `skbd loop <id> on`, starts the loop on a task that is `pr-open`. It also runs on a contributor's PR that allows maintainer edits (`readOnly: false`), from `pr-open` or `triaged`; the fix is checked out with `gh pr checkout` and only adds commits to their branch. The fixes go to
  the task's lead agent, resumed in its own session when its tab is gone, and to a fresh agent
  when the task never had one.
- The board app drives it, so it runs only while the board is open with a multiplexer.
- A loop's review counts against the three reviews allowed at once, and waits until the task's
  agent has stopped working. A fix goes to the task's lead agent, live or resumed. A fix changes
  code, so it makes the task's worktree when the task has none, and later reviews run in it.
- **A second repo.** When the work also needs a change in another repo, run
  `skbd worktree <id> --repo <owner>/<repo>`. It makes a worktree of that repo on the task's
  branch, records it on the task and prints its path. Change that repo only there.
- A review inside a loop is told nobody is watching: it takes the stricter answer to any
  question the review skill would ask, and says so in the draft.
- The reviewer records where it saved the draft (`skbd verdict … --draft <path>`), which is what
  the fix brief points at.
- An agent that stops to ask (`needs-input`) pauses the loop. It picks up at the next `pr-open`.
  An agent that fails (`failed`) ends it.
- The loop is `loop:` in the task's record, and `jobs.loopStep` decides the step.

**A review that found changes needed on your PR is your move** until you push, unless a loop is
answering it.

**Any open PR can be reviewed, yours included.** The card menu's `review its PR` and the
details' `review pr` button start the same review an agent gives a community PR, with the repo's
`/review-pr` skill when it has one, and the verdict lands on the card. The card itself carries
the `review pr` button only for somebody else's PR. A verdict on your own PR is never owed to anybody. When the task's agent is still in
its tab, the review goes to that agent.

**An issue with a PR open against it is never `to start`**, whoever opened the PR. The scan
follows each assigned issue to the PRs that close it, so a community PR moves the issue to
`in review` and shows `@author` on the PR row. Problems on somebody else's PR (conflicts, red
CI, changes requested) are shown on the card but do not make it your move, since they are the
author's to fix first. The card's `rebase` button is still there when you choose to step in, and
`skbd needs-rebase --all` includes their PRs.

**An approved community PR never waits with others.** The review is over, so its CI decides the
column. Checks still running put it `in progress`. Green and mergeable puts it in `ready to
merge`. Anything else (red CI, conflicts, behind, held workflow runs) makes it your move. The
exceptions are a manual hold, a PR stacked on an unmerged one, and a fork branch whose author did
not allow maintainer edits (`readOnly` on the ref). That last one stays with others once it needs
a fix, because only its author can push one. Green, it is still ready to merge.
No rebase and no `fix CI` is offered on a read-only PR, on the card, in the menu or from
`skbd needs-rebase --all`.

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

**A task can change agents.** One agent that has opened several PRs carries all of that in its
context, so later changes are often better made by a new one. The card menu has two items for it.
`detach its agent` does what `skbd adopt <id> --clear` does. The task lets its lead agent go and drops a
`running` claim. The lead's entry keeps the session and the name, so it can be resumed, and the
agent's tab stays open for whatever else it serves. `--clear --agent <n>` lets go of the agent at
that place in the list, and an extra agent is forgotten whole. `hand to a fresh agent…` asks
what to tell a new agent and does what `skbd spawn <id> --action ask --force` does, which starts one with
that and everything the task holds. With a live agent on the task, the fresh one is added to the
end of the list as an extra agent, and the live one keeps its tab and stays the lead. With no
agent alive, the fresh one opens in the lead's place. To tie a task to an agent that is
already running, run `skbd adopt <id> --force` from that agent's pane.

**A blocked agent makes the task `your move`.** The agent has stopped to ask, so the card says
`agent is waiting on you` whatever status the record holds. An idle agent moves nothing, because
idle cannot tell finished from asking.

`laneOf`, `urgencyOf` and `sortLane` are pure functions of a record in `crates/skbd-store/src/store.rs`, so
the terminal board and the app cannot disagree, and the ordering is unit-tested without a
window.

Measured on the live queue 2026-11-18: 90 todo, 11 waiting on me, 15 in review.

### Keys

`j` `k` move down and up a column, `h` `l` and `1`-`4` move between columns, `enter` opens the
PR (or the issue if there is none), `w` works it, `b` rebases it, `f` focuses its agent, `c`
copies the task id, `t` changes theme, `m` mutes, `/` searches by text, `F` opens the filter menu (arrows and enter choose in it), `a` keeps only tasks with a PR you authored, `g` scans, `r` reloads, `d` opens the done drawer, `?` lists all
of them. Selection survives a refetch, so a scan landing mid-read does not move your place.

The macOS menu bar carries the same commands under **Board**, **Task**, **View**, **Window** and
**Help**, and adds the standard ones: `cmd-q` quits, `cmd-w` closes, `cmd-m` minimizes, `cmd-h`
hides, `cmd-f` filters, `cmd-r` reloads, `shift-cmd-r` scans and `cmd-,` opens the settings.
**View > Theme** lists every pack, so a theme can be pinned without opening the picker.

### Holding a task, and ordering a column

**A hold** says "I looked, this is waiting on somebody else", which the refs cannot always tell.
`skbd hold <id>` (or *waiting on the community* in the card menu) moves the task to `with
others`. It records each open PR's last commit and **lapses on its own when one moves**, so the
card comes back when the other person acts. `skbd release <id>` takes it back sooner. An agent
that stopped to ask still outranks a hold.

**Order.** `o`, or the header button, cycles a column's order: *smart* (the per-column order
above, which keeps stacks together), *last update* (newest GitHub activity on any ref) and
*last commit*, and *priority* (urgent first, unset last, with the smart order inside each
priority). The choice persists.

### Which multiplexer hosts the agents

The board does not talk to a multiplexer directly. It talks to a **driver**, and four ship with it:

| Driver | An agent is | On screen | Status comes from |
| --- | --- | --- | --- |
| `builtin` (default) | a PTY the `skbd daemon` owns | as a tab of the task's details in the board    | Claude Code hooks that run `skbd hook claude-state` in the terminal, which the daemon names in `SKBD_TERM`. Codex has no hooks, so its session file says whether a turn is running, and it starts with `--no-daemon`                               |
| `herdr` | a tab in the `skeinboard` workspace | when you switch to that workspace | herdr's own agent detection |
| `tmux` | a detached session on a tmux server of its own (`-L skeinboard`) | never, until you attach | Claude Code hooks the driver passes with `--settings`, which write `working`, `blocked` or `idle` to `~/.nx-work/mux/tmux/<session>.state` |
| `orca` | a terminal agent in the Orca app, or a headless `orca serve` | as a tab in Orca, opened without taking focus | `orca agent list` (`waiting` reads as blocked, `done` as idle) |

**Which one is used.** With nothing chosen, the board goes by where `skbd ui` was run: inside
a built-in terminal it uses `builtin`, inside an Orca terminal Orca, inside a tmux pane tmux,
inside herdr herdr, and `builtin` anywhere else. The footer shows it as `agents · tmux · auto`. When a sweep folds a follow-up ticket into the task whose PR it cites, `skbd split <id> <ref>`
gives that ref a task of its own and records the pair in `apart.json`, so sweeps stop following
the link. `skbd links <id>` shows how each Linear link is read.
The board starts "fix CI" by itself when a sweep finds failing checks on an open PR of yours: once
for each commit, two agents at a time, never during a review loop (`work.fixCi off` stops it).
Beside the GitHub allowance the footer also
shows what is left of each coding plan, as `claude 87%` (each full sweep runs
`claude -p /usage --no-session-persistence` and keeps the limits in `cache/claude.json`),
`codex 99%` (read from Codex's newest session file) and `copilot 98%` (premium requests, asked of
GitHub by each full sweep and kept in `cache/copilot.json`). A plan with no reading has no chip. Clicking that steps to the next driver and
saves the choice, and **Board > Agents Run In** lists them all, with *Wherever the Board Was
Started* to go back to automatic. From a terminal, `skbd mux` lists the drivers and whether each
is reachable, `skbd mux tmux` chooses one and `skbd mux auto` forgets the choice. The choice is
stored in `~/.nx-work/config.json`, and `SKBD_MUX` overrides everything for one run. Each entry
in a task's `agents:` list has a `mux:` block that records the driver that opened the agent, so
agents already running keep working after the setting changes.

**focus** switches to the agent and then brings its app to the front. For `builtin` it opens the
task's details on the agent's tab in every open board. For herdr that is the
terminal app the herdr client is running in (Ghostty, say), found by walking up from the client
process to the first ancestor that is an app. For Orca it is Orca. For tmux it is the terminal
of whoever is already attached to the session, and with nobody attached the driver opens a new
terminal attached to it; `tmux -L skeinboard attach -t <task-id>` does the same by hand. Only
the app is raised: which of its windows comes up is the app's own choice.

Orca only works on projects it knows, so the first agent in a checkout adds that checkout with
`orca repo add`. Orca also hides worktrees it did not create, and the board makes its own for
issue work. An agent in a hidden worktree runs with no tab anywhere, so the driver sets that
project to show them (`orca repo set --external-worktree-visibility show`). That puts every
other worktree of the repo in Orca's sidebar too. Orca titles the tab from the conversation, so the task id is not its label.

**Following an agent you started yourself.** Run `skbd adopt <task-id>` inside the terminal
the agent is in. It reads which pane that is from the environment the multiplexer sets
(`HERDR_PANE_ID` and `HERDR_TAB_ID`, `TMUX`, or `ORCA_AGENT_PANE`) and writes it to the task's
`agents:` list, so the card shows the agent's status and **focus** brings it up. A terminal the
task already lists has its entry updated in place, and any other terminal becomes the lead's. It
starts nothing, and it marks the task `running` so the card moves to the in-motion column. A
finished task keeps its status. Given a GitHub or Linear link that no task holds yet
(`skbd adopt <pr-url>`), it makes the task first and reads its title from GitHub. An adopted pane is never closed by the board: a finished
task just forgets it. An agent follows one task at a time: adopting a task makes every other
task tied to that pane let go of it, and one that was `running` drops the claim, so a working
agent moves only the task it is on. `--force` repoints a task that already has a live agent, `--clear` lets
go, and `--driver` says which multiplexer when the environment does not. A tmux session started
by hand has no state hooks, so it always reads as idle.

**Adding one.** A driver is an executable file at `<store>/drivers/<name>`, with no extension. It
is run with a verb as its first argument and a JSON object on stdin, and answers with JSON on
stdout. The verbs are `available`, `list`, `status`, `open`, `send`, `rename`, `focus`, `close`,
`where` and `here`. The contract is at the top of `crates/skbd-agents/src/mux/mod.rs`. The file is
picked up by name without touching the repo.

### The built-in terminals and the daemon

The daemon hosts the `builtin` driver's terminals and runs sweeps one at a time for whoever
asks. `skbd daemon` prints its pid and every built-in agent of every task with its state
(`working`, `blocked`, `idle`, `resumable` or `ended`), and `skbd daemon stop` shuts it down
along with its terminals. A daemon that is another build than the `skbd` on disk reloads at the next command, and
`skbd daemon reload` asks by hand. It becomes the new `skbd` and keeps every terminal: it re-executes itself, so the pid, the socket and the ptys carry over. Any `skbd` command starts it when it is not running, except `help`,
`scan` and `hook`, and
`SKBD_NO_DAEMON=1` keeps commands from starting it. It listens on `<store>/daemon.sock` and logs to
`<store>/daemon.log`. It leaves after ten minutes with no terminal and no connection. A daemon
whose program was rebuilt is replaced the next time a command runs, unless it is hosting a
terminal. Closing the board ends no agent, because the daemon owns the PTYs.

Each agent's terminal is a tab of its task's details. The strip of tabs under the title has the
details first and then one tab for each agent in a built-in terminal, named by its action and
kind and showing its state. A terminal tab makes the details fill the window and has the
keyboard, but `esc` closes the details and `shift-esc` goes to its program. `cmd-shift-]` and `cmd-shift-[` step through the tabs,
`cmd-1` to `cmd-9` pick one, `cmd-v` pastes, a drag selects and `cmd-c` copies, and the wheel
scrolls back through 10,000 lines. A terminal whose program ended keeps its last screen and shows
✕ to forget it. `cmd-j` or the `terminals` chip in the footer opens the details of the task whose
agent most needs a look, on that agent's tab: an asking agent, then an idle one, then a working
one. `cmd-j` on a terminal tab closes the details, and so does a press outside them.

A terminal that no task owns, such as a shell from `skbd term open`, shows in a pane that floats
over the board and lists only those. The footer's `shells` chip opens it, and so does `cmd-j`
when no task has an agent in a built-in terminal. **+ shell** or `cmd-t` opens a login shell
there, **widen** or `cmd-enter` makes the pane fill the window, and a press outside hides it.

```bash
skbd term list                 # every terminal the daemon hosts
skbd term open [<command>…]    # a command, or a login shell, in a new terminal
skbd term attach <term>        # show it here; ctrl-\ detaches and leaves it running
skbd term close <term>         # end its program and forget it
```

### Where agent tabs live, and when they close

With the herdr driver, every tab the board opens goes into a workspace of its own, `skeinboard`, with the task id
as the tab's label and the agent's name. The workspace is made on first use and keeps one
`home` tab so it outlives its last agent. `skbd config set herdr.space <name>` names a different workspace.

A finished task gives its tab back. After every scan and every single-task refetch, and when a
task is marked done by hand, each task in the done lane has its tab closed and the tab forgotten
on the record. `skbd cleanup` does the same on demand, and `--dry-run` lists what it would
close. Three things are never closed: a tab whose agent is still `working` (a later sweep gets
it), a tab the board did not open, and a pane that no longer belongs to the task's own agent.
The last check matters because herdr's ids can come round again after it restarts.

The same pass closes a task's extra agents. An extra agent that has stopped has its tab closed
and its entry dropped (`its extra agent has stopped, so closed`), and one whose tab went away
first is dropped (`its extra agent was already gone`). One that is working, one that is blocked
and a reviewer whose review is still in progress are left. `skbd spawn` runs the same check
before it sends a job.

### Reviewing somebody's PR

**review a pr** in the header (`R`, or **Board > Review a Pull Request…**) opens a prompt that
takes one GitHub PR link per line, pre-filled with any links on the clipboard. Enter starts a
new line and cmd-enter queues them with `skbd review <links> --queue`, which finds or makes
each PR's task and marks it `queued: review`. A task made from a bare link reads its PR from
GitHub first, so the card has the title, author and CI state from the start.

**The board opens the tabs, at most three working at a time.** After every load it counts the
review agents herdr reports as `working`, plus any tab opened in the last 90 seconds, and opens
the next queued review when there are fewer than three. A blocked or idle agent does not hold
a place, since its pip already says it needs a look. Each tab is named for its task and reads a
review brief. A review makes no worktree. The tab starts in the task's worktree when one already
exists, which is a recorded `worktree` directory that exists or a standing worktree of the repo
with the task's branch checked out. The brief then
says the agent is already in the task's worktree at the PR's head. With no worktree the tab
starts in the repo's main checkout, nothing is fetched or recorded, and the brief tells the agent
to read the PR through `gh` as its reviewer would see it and not to check it out there.
`skbd spawn <id> --action review --dry-run` and `skbd review <link> --dry-run` then name the main
checkout and print no `would make worktree` line. The brief sends the agent to the repo's
`review-pr` skill when it has one, and gives it steps for reviewing through `gh` when it does not. The
board looks at the agents again every ten seconds while anything is queued or alive. The queue
lives on the task records, so it survives a restart, and it waits while herdr is off.

**A card with somebody else's PR open has a `review pr` button**, and the same action is in its
menu. It starts the same review on that task.

**A review ends with a verdict on the task.** The reviewer runs
`skbd verdict <id> passed|changes-needed --note "..."`. The card then shows a chip, green for
`review passed` and red for `changes needed`, with the note as its tooltip, and the details pane
has a `review` row. The verdict is kept with the PR's last commit. Once the PR gets a newer commit
the chip dims and says `pushed since`, and the button reads `review again`.

**A verdict is yours to deliver.** A community PR with a verdict for its current commit sits in
your move until you review the PR on GitHub, or until it gets a newer commit.

**Idle agents are closed, and come back in their own session.** An agent the board opened that
has read idle for longer than `agents.idleClose` (2h unless set, `off` for never) has its tab
closed by the sweep, because an idle agent and its helpers hold about a gigabyte for as long as
the tab is open. A working agent, one stopped on a question, and one a person opened and adopted
are never closed. Before the task lets go, the agent's session is written to its entry in the
record as `session: { kind, id, cwd }`. It is found from the agent's own saved sessions: the
newest one that began after the agent opened and whose opening prompt names the task.
`skbd adopt` run by an agent records the session it is running in.

A task whose agent is gone shows **resume agent** on its card and `resume its agent` in its menu.
That does what `skbd spawn <id> --resume` does, which opens a tab on the lead agent's own resume command in the
directory the session ran in and pastes nothing, so the agent comes back with everything it had
read and waits to be told what is next. The task's status is left alone. With no session on
record a fresh agent picks the task up with the action it last had, and the command says so.
`--resume` is refused while the lead is alive.

Any job sent to such a task does the same in one step. **rebase**, **fix ci**, **address
feedback**, **tell its agent** and the job button all run `skbd spawn <id> --action <job>`, which
resumes the gone agent's session and puts the job's prompt on the resume command line, so the
agent comes back already working on it. Three cases still start a fresh agent: a review (it is
meant to be a fresh read), `--force`, and a session whose directory no longer exists.

**Agents sit behind adapters.** `crates/skbd-agents/src/agents/` holds one file per agent program, and
Claude Code and Codex are built in. An adapter says how to start the agent on a prompt, how to
resume a session, where its saved sessions are and how to read one, and which variable names the
session a command runs inside. The `agent` setting (`SKBD_AGENT`) picks who gets new work,
`skbd spawn --agent codex` picks for one launch, and each agent's `mux` block records the `kind`
so a resume or a restart uses the same agent.

| | Claude Code | Codex |
|---|---|---|
| Saved sessions | `~/.claude/projects/<project>/<id>.jsonl` | `~/.codex/sessions/<y>/<m>/<d>/rollout-…-<id>.jsonl` |
| Resume | `claude --resume <id>` | `codex resume <id>` |
| Session variable | `CLAUDE_CODE_SESSION_ID` | `CODEX_THREAD_ID` |
| State under tmux | hooks report working, blocked and idle | none, so it reads as working and is never closed for idling |
| State under `builtin` | hooks report working, blocked and idle | working while it has written something in the last five seconds, idle otherwise |

herdr and Orca track both agents themselves. The briefs the board writes are the same for either
agent, and some name Claude Code skills by slash command.

**An idle agent is not running its task.** A `running` task whose agent reads idle is placed by its
PRs when one is open or merged. With no such PR the task waits on you, because the agent stopped
with nothing on GitHub to show. The board writes that status into the record when it loads, and
the journal keeps the reason ("its agent has stopped"). A tab that is gone is shown on the card
and never written, because a multiplexer that did not answer reads the same way.

A queued card has a **cancel review** button. A review that cannot start (no checkout for the
repo, say) is taken out of the queue and the reason is logged. From a terminal,
`skbd review <link>` opens a tab straight away, and `--dry-run` says what it would do.

### What "work it" does, and the action log

The button's label says what it will start, because it depends on the card. An issue with
nothing open gets a worker in a tab of its own: `skbd spawn` makes the worktree from the remote
base, writes the brief, and the tab that opens *is* the worker. It does not go through
`/work-assigned-issues`, which is the batch driver and would open a second tab. A PR with a failed check gets an agent told to find
out why CI is red (starting with whether the base branch has the same failure). A PR with
unanswered changes requested gets one told to address the review. Any other open PR gets one
told to work out what it needs next. Every one of these jobs changes code, so it starts in the
task's worktree, which `skbd spawn` finds or makes first and records, so the board can remove it
when the task is done. A detached `pr-<N>` worktree for a PR you cannot push to is made the same
way, by a job that changes code. A review and an `ask` make no worktree. They run in the one the
task has, and in the repo's main checkout when it has none.

While a tab is opening the button shows a spinner and reads `starting`, and cannot be pressed
again. Opening one takes several seconds.

**Linear needs a token.** `skbd` is wrapped with secreq (`secreq wrap skbd --secret
LINEAR_TOKEN`), so `skbd ui` asks for approval and the board's scans then read Linear. `skbd scan` and
`skbd daemon` keep the token too. Every other `skbd` command hands it to the running daemon for its
next sweep and then drops it, so no agent inherits it. The app
takes it out of its own environment at launch and hands it to the daemon with each sweep it asks
for, and to nothing else. Without it the scan still runs, GitHub only: the log says
`linear skipped` on every sweep and the header shows `⚠ no Linear`.

Every sweep and every action taken from the board (status changes, holds, queued requests,
spawned and focused agents, refetches) writes one line to `~/.nx-work/board.log` with the time
and whether it worked. A failed scan writes its whole failure there: the step that failed and
what `gh` returned. The board shows the failure at the foot of the window until a scan succeeds,
with a `copy` for the same text. Reads are not logged.

Every scan and refetch also writes a `quota` entry: what it cost against GitHub's GraphQL
allowance, how much is left and until when, and how much other tools spent since the last
reading. The steps and their costs are on the line beneath. `skbd ui` prints the log wrapped to
the terminal, with failures in red.

`skbd ui` stays attached to the terminal and prints those lines as they are written, with the
time of day in local time, until the board closes. A scan's line says whether the timer or the
button asked for it. Ctrl-C closes the board. `skbd ui --detach` opens the board and returns.

### Task details

Clicking a card selects it and opens its details: every reason in full, the task's facts
(status, priority, projects, labels, branch, worktree, agents, note), each linked ticket, issue
and PR with its whole title, and the notes written on the record. A linked row opens its page.
Each action sits beside what it acts on, and each is offered under the card menu's conditions.
The task row has **copy**. The status is a pill that lays the other statuses out beside it when
pressed. Every agent with a terminal on record has a row with its state, its action and kind,
and its multiplexer, and the first has **focus**, **resume** and **launch** or **tell it**. The waiting-on
row hands the task to the community or takes it back. A linked row has **copy link**, and a PR's
row has **mark ready** or **approve CI** when they apply. The foot keeps **refetch**, **rebase
it**, **address feedback** and the task's job button.
`esc` closes it. Any other key closes it and then acts on the task, so a click followed by `w`
still works it. The card menu has the same view under **details**. On the card, a reason that
does not fit its line is cut with an ellipsis.

**A working agent puts its card in `in motion`, whatever the record says.** Typing into an
agent's pane by hand starts work the store never hears about, so the board reads the live agent
state. A task whose agent is working shows as running until the agent stops, and then falls
back to what its record and PRs say. The stored status is not changed.

**A task found not reproducible stays in `your move` until its issue is closed.** The finding
ends the work, not the issue. While the task holds an open GitHub issue that is yours, its card
says so and offers **close issue**, and the sweep keeps asking about the issue so a close made
on GitHub settles the task too.

**Local work keeps a task in `in motion` while an agent is working on it.** A task whose
recorded worktree has uncommitted changes, or commits that were never pushed, counts as running
whatever its record and PRs say, and its card says which (`3 unpushed commit(s) in its
worktree`). With no agent alive, or one that has stopped, the work is stranded on this machine,
so the card goes to `your move` and says `…, with no agent on it` or `…, and its agent has
stopped`. Its chip reads `? your move`, and `? agent is asking` only when an agent is blocked. A review loop that is waiting on a second opinion still
starts it, because that review is of the PR the first reviewer passed. An agent that stopped to ask
or failed still puts the card in `your move`. A branch with no upstream counts as unpushed when
no remote branch holds its head commit, except on a task whose PRs are all somebody else's. The
look costs a `git status` per worktree, so it is remembered for a minute in
`~/.nx-work/cache/worktrees.json`.

### Progress and failures

An action on a task (merge, refetch, mark ready, approve CI, a status change, starting an
agent) shows on the button that started it. The button's words give way to a spinner,
it keeps its size, and it takes no presses until the action ends. The task's other buttons dim.
When the action goes right the button shows a tick for a moment. `throb.rs` holds the helpers
for both.

Mark ready and approve CI write to GitHub, so their buttons take two presses. The first turns
the button into **confirm?**, and its tooltip says what the write does. A second press within six
seconds runs it, and escape or the wait disarms it. Picking either from the card menu arms the
card's button the same way.

Merging a PR that somebody already merged is a success. `skbd merge` marks the stored PR
merged and says it was already merged, so a card the sweep has not caught up on does not fail.

A toast is for what nothing else on screen shows: something that was asked for and did not
happen, a copy to the clipboard, a reload, the summary of a scan started by hand, and the sound
switch. An action that worked says nothing, because its button ticks and its card changes.

A failure does not pass in a toast. It stays on the task until it is dismissed or the task is
acted on again: a red plate at the foot of the window with `details` and `dismiss`, a `✕ failed`
button on the card, and the whole error text at the top of the details view. Every failure is
also in `~/.nx-work/board.log`.

Merging asks nothing, because the PR is already approved, green and clean and the CLI checks
GitHub again. Acting from the details view leaves it open, except for focus and launch, which
take you elsewhere.

### The card menu

Right-click a card for its own menu, themed like the rest and with the pack's sounds: open each
PR and issue, **refetch**, work it, rebase it, address review feedback, focus its agent, copy the id or the
link, and mark it done, dismissed or triaged. Arrow keys and `enter` work inside it.

**Launch an agent** (shown as **tell its agent** when one is live) opens a text box for
instructions. `cmd-enter` does what `skbd spawn <id> --action ask --say=<text>` does. The agent gets a
brief at `~/.nx-work/briefs/<id>.md` holding what you typed, then everything the task holds
(ticket text, issues, PRs, notes), and its tab is tied to the card like any other agent. With
nothing typed it reads the task, says what it needs next and waits. A live agent is told the
instructions instead of a second one starting.
An agent launched this way does not mark the task as running, because a hand-written ask has
no finish to report. The card sits in `in motion` while the agent is working and returns to its
own column when the agent goes quiet.

Refetch brings that one task up to date without sweeping the queue: `skbd scan --task <id>`
asks GitHub about exactly the refs the task holds and picks up any PR newly linked to its
issues. With a Linear token it also rechecks attachments both ways. It rereads the task's
tickets and takes on the issues and PRs they attach, and it asks Linear which tickets attach
one of the task's GitHub links and takes on those that are yours. A ref another task holds
stays where it is, because folding tasks together is the sweep's job. Without a token the
refetch covers GitHub only and says so.

**The sweep also rechecks what fell out of its own scope.** It asks for *open* issues and PRs,
so a PR that merges simply stops matching and the stored copy would say `open` forever. Every
open ref the store holds that the sweep did not return is now asked about by name.

**Somebody else's PR that merged finishes its task.** A task whose PRs are all other people's,
with none still open and at least one merged, is done even when a ticket on it was never
closed. That covers a PR you reviewed and a community PR that fixed your ticket. A merged PR
of your own does not do this while its issue or ticket is still open.

**An issue or ticket assigned to somebody else leaves the board.** The sweep only finds what
is yours, so anything it stops returning is looked up by name, and that lookup asks who holds
it. A new owner (or `nobody`) is recorded on the ref as `handedTo`. A task that only a scan has
moved (`triaged` or `pr-open`) is then dismissed with the note `handed to <name>`, unless a PR
you wrote or asked for changes on is still open there, or another unfinished issue on it is
still yours. Somebody else's open PR does not keep it. It comes back by itself if the issue is
assigned to you again. A task with an agent on it stays where it is.

### The inbox

`i` swaps the columns for an inbox: every task as a thread, ordered by what waits on the
person (a question from an agent, a draft to read, their move, unread messages, then the
rest). A thread is the task's record read as messages: `skbd note` entries from its agent,
`skbd tell` messages from other agents, what the person sent, and the questions and drafts
they answered. Quiet lines between them mark CI results, review feedback and PR state
changes, which the store logs to `<store>/timeline/<task>.jsonl` as it writes each task.
So a note you write with `skbd note` is what the person reads in your thread: say what you
found or did in plain sentences, and lead with the part they need.

### Asking the person a question

When you are an agent on a task and need a decision, ask with `skbd ask-user`. The person
answers in a form under your terminal, and the board tells them it is waiting.

```bash
skbd ask-user "Which base should this go on?" --option "master: the default" --option "release: ships sooner"
skbd ask-user --json /tmp/questions.json     # up to four, as {"questions": [...]}
```

Run it in the background and end your turn, because it waits up to `--wait` (4h). The first
line of stdout is `skbd ask-user: status=answered`, `status=cancelled` or `status=timeout`,
and each `Q:` follows with its `A:` (a choice) and `A (typed):` (their own words). A typed
answer can replace or add to a choice, so read both. `cancelled` and `timeout` are not
answers: carry on with a sensible default only if the task allows one, and say which you took.
After a timeout, or if you stop the command, the question stays on the board, and a later
answer arrives as a message that starts "Your `skbd ask-user` command stopped waiting".
`skbd preview` does the same with a draft and its decision.

In a built-in terminal, Claude Code's `AskUserQuestion` tool is refused by a hook that names
this command and the file your questions were saved to. Run that command as it is given.

### Showing the person a draft

Every terminal the board runs has `SKBD_TERM` set. That is how you know the board is
there to show a draft in.

When you have written something another person will read (a PR body, a comment, a Slack
message), put it in front of the person you work for before it goes anywhere:

```bash
skbd preview /tmp/draft.md --title "PR body for owner/repo#12" --on-accept "post it as you"
```

It blocks until they decide, for up to `--wait` (4h), so run it in the background and read its
output when it ends. The board shows the draft as rendered markdown, where they note on a block or on
the words they select, and edit a block in place as a suggestion. **The first line of stdout is the
outcome:**

| first line | what to do |
| --- | --- |
| `skbd preview: status=approved …` | approval. Do what `--on-accept` named, after reading any notes and taking any edits |
| `skbd preview: status=changes …` | read the notes, revise, and show it again |
| `skbd preview: status=rejected …` | do not send it. Read the notes and ask what they want instead |
| `skbd preview: status=cancelled` | they took it down. Leave the draft alone and ask |
| `skbd preview: status=timeout` | nobody decided. Not approval. Ask, and offer to show it again |

Notes follow, one block each. `review` is a note on the whole draft. `draft.md:5` and
`draft.md:1-3` are the draft's own line numbers, and a line starting `>` quotes the words they
selected. A block headed `draft.md:9 edit` is an edit they made: the `-` lines are yours and the
`+` lines are what they want there. When there are edits, the second line of stdout names a
file holding the whole draft with every edit made (`<file>.suggested`); your file is not
touched. Take their edits as written unless one breaks a fact, and say so if it does. Set `--on-accept` whenever approving does something that cannot be undone, because
they see that line as they decide. Without it, approval means the text is fine and nothing more.
A nonzero exit means the preview broke, and is never an answer about the prose.

### The look

The board picks **one theme pack per load**. A pack is a directory of plain files — a
`theme.json`, images and sounds — so themes ship separately from the board and install without
a rebuild. Two are built in: Skein and Slate.

```bash
skbd themes                     # packs found, and anything broken
skbd theme install ./my-theme   # validate, then copy into ~/.nx-work/themes
```

A pack may also carry a quiet music loop and any number of backdrops, images or videos, shown
behind translucent columns. One backdrop is picked at random with the theme. A video loops
unless its entry says otherwise, and one that plays once settles on a still when it ends. Each
column can have its own sound, played as the cursor enters it and meant to match its icon. A pack controls the palette, the icons, which icons move, the hint lines, the six sounds,
and two layout choices: selection style and density. Column order is fixed in every theme,
because where a column sits is muscle memory. Slate runs compact and selects with an outline, and Skein is roomier and selects with a glow. The
format is in `themes/README.md`.

The current theme's name sits in the bottom bar; clicking it opens the picker. Packs are down
the left; the chosen pack's backdrops and music tracks are on the right. Nothing chosen means a
random pick on each load. Choosing one highlights it and keeps it, per theme, and `clear` (or
clicking it again) goes back to chance. A pack that fails validation is listed in the picker
with the reason, not silently dropped.

`t` picks another pack (and unpins), `m` mutes sound and music, `v` toggles the backdrop, and `skbd ui --theme <id>` starts on one pack, which is what makes a
visual bug reproducible. Sounds fire on moving, changing column, acting on a card, a sweep finishing, and
an agent blocking — the last two are the ones worth hearing with the board in another window.

The sound mixer sets a level (0 to 100%) and an on/off switch for each sound effect and each
music track of the current pack, under one master for all effects and one for music. Open it
with `mixer…` beside the sound switch in the picker, or **View > Sound Mixer…**. Drag a bar or
click along it to set a level, and press a row's play button to hear the effect at that level.
An effect plays at pack volume × its built-in gain × the effects master × its own level, and a
track at its volume × the music master × its own level; one that is switched off, or under a
master that is, does not play. Effect settings are kept by sound name (`mix:sfx:<name>`), so
they carry across packs. Track settings are kept per pack (`mix:music:<pack>:<src>`), and the
masters are `mix:master:sfx` and `mix:master:music`. Each is stored in `app-settings.json` as
`<percent>,on` or `<percent>,off`, and only while it differs from 100% and on. `m` still mutes
everything. The sounds a column makes when the pointer arrives share one channel, shown as one **column enter** row.

**The built-in art is original and the sounds are synthesized** (`pnpm sfx`). Nothing is
taken from a game. A pack built from assets you own installs into your own directory and never
enters the repo.

## 4. Keeping it current while you work

Three different things keep the board honest, and they are not interchangeable.

**A worker records its own progress.** One call claims a task and says where the work is
happening, and one call ends it. Half-written claims are what make the board lie about who is on
what, so prefer these over a `set` plus three `field`s.

```bash
skbd start 37815 --agent tab-4 --branch fix/37815 --sessionUrl <url>
skbd note 37815 "reproduced on 23.1.2, the daemon drops the watcher"
skbd finish 37815 --pr https://github.com/nrwl/nx/pull/37884
```

`start` sets `running` and stamps `startedAt`, so the card shows how long the agent has been at
it. `finish` attaches the PR and moves to `pr-open`. Both clear any pending request.

**The scan advances only what nobody owns.** A sweep never overwrites a lifecycle a worker is
holding. The one exception is a record still sitting at `triaged`, which by definition nobody
has picked up: if its refs now include an open PR, the sweep moves it to `pr-open`. Without that
rule the status column reads `triaged` next to an open PR forever.

**Background agents get their own tab.** Pressing `w` or `b` on a card opens a tab, starts
Claude in it, and submits a prompt built from the task's own refs. The task records which tab it
got, so the board can take you back to it.

```bash
skbd spawn 37815 --action work     # or --action rebase, --action address
skbd agents                        # every agent of every task, blocked first
skbd tell <id|pr-url> "message"    # send the agent on another task a message, named as from your task
skbd focus 37815                   # jump to the agent that needs you
skbd focus 37815 --agent 2         # jump to the second agent in its list
```

**A task lists any number of agents, and their order decides what each gets.** The record keeps
them in one list, `agents:`. Each entry has a `name` (what the card calls the agent), a `mux:`
block for its terminal and a `session` to resume. A record that still has `mux`, `agent`,
`agentSession` or `reviewer` is read as the same list, and is written back with `agents:` only.

- The first entry is the lead agent. Follow-up jobs (fix, address, rebase, ask, a review's
  fixes) go to it. Its tab is labelled with the task id.
- Every later entry is an extra agent, and a second reviewer is one. The sweep closes an extra
  agent's tab and drops its entry once it has stopped.
- When the lead's tab is gone and an extra agent is alive, the first live one takes the job the
  lead would have.
- The lead keeps its place when its tab ends. Its entry keeps the session and the name, and a
  tab opened for the task while no agent is alive takes that entry. A lead with no tab, no
  session and no name is dropped, and the next entry leads.
- When a sweep folds two tasks together, the folded task's agents join the kept task's list
  after its own.

One rule decides the card. Any agent working means the task is in motion. With none working, any
agent blocked means it needs you. With none working or blocked, every agent has stopped and the
PR decides, as it does for one agent. The card shows the lead's state chip and one more for each
extra agent with a tab, and the details have a row for every agent.

`skbd agents` prints one row for each agent, and its JSON rows carry a `position` counted from 1.
`skbd focus` brings up a blocked agent, then an idle one, then a working one, and `--agent <n>`
picks one by its place in the list. `skbd move` moves every agent a task lists, or the one
`--agent` names. Its lines for an extra agent start with `<id> agent <n>`, and two agents never
resume the same session, because the earlier one in the list keeps it.

While the lead agent is alive, `skbd spawn` and
the card's buttons send the next job to it as a message instead of opening a second tab, so the
agent that fixed CI is the one asked to rebase. A blocked agent is refused, because a paste would
answer whatever it is asking; answer it first. `--force` with a live agent starts a fresh agent
and adds it to the end of the list, and the live one keeps its tab and stays the lead. With no
agent alive, `--force` opens a fresh agent in the lead's place, and so does a job sent to a task
whose lead has no session to resume.

`--action address` starts an agent on the review feedback for the task's own open PRs. A card has an
**address feedback** button when comments are waiting. A comment waits when the task has an open PR
of yours and somebody else wrote the comment after that PR's last commit, on the PR, on an issue the
task holds, or on one of its Linear tickets. A review counts as a comment. Your own comments, a bot's
conversation comments and any author named in `feedback.ignore` never count. The task's details
list each waiting comment under **said since the last push**, with **address feedback** and **not
review feedback** beneath them. The second does what `skbd feedback <id> --dismiss` does, which sets aside
what is there now; a later comment brings the button back. `skbd feedback <id>` prints the list. A
scan saves what was said on each ref under `<store>/feedback/`, and reads a ref again only when its
`updatedAt` has moved. A
card in your column with changes requested gets the same brief from its job button. The brief sends the agent to the GitHub reviews, inline
comments and conversation, and it quotes the comments on every Linear ticket the task holds,
because teammates post critiques there as well. A refetch saves those comments under
`<store>/tickets/<KEY>.comments.md`, and the board refetches the task before it starts the agent.
From the command line, run `skbd scan --task <id>` first, or the agent is told to read the tickets
itself. The agent checks each point against the code, changes or declines it, pushes, and posts
nothing: no replies, no resolved threads, no Linear comments.

A worker sent at a red check looks at the base branch first. A failure the PR caused gets fixed and
pushed. A failure the base branch has since fixed gets the PR rebased onto the base and pushed
without asking, because the rebase is the fix. A failure that is not ours, with no fix on the base and the base's latest runs green, is a
flake. The worker reruns the failed jobs with `gh run rerun --failed` without asking, once per
run, and reports instead if it fails the same way again. A base that is still red is reported
and left alone.

`f` on a card does the same jump, and the header grows a pulsing **N blocked** button whenever an
agent has stopped — one click lands you in the tab that is waiting on you. That button is the
whole point of the integration: a blocked agent is invisible until you go looking, and this makes
it the loudest thing on the page.

**An agent's status is read live, never stored.** A stored status is a lie within seconds. The
board asks the task's driver each time it builds (for herdr, it joins `herdr agent list` on the
pane id), so a pane that is gone reads
as `gone` rather than as whatever it was doing when it died. Join on the pane, not the agent
name: a name can be reused by a later spawn and a pane cannot.

**`idle` does not mean finished.** No driver can tell "done" from "waiting on a question", so the
board never treats a quiet agent as success. It says `idle` and leaves the judgement to you.

When the chosen driver is not reachable, `w` and `b` fall back to the queue, and a drainer picks the work up:

```bash
skbd requests --json        # what the board has asked for
skbd take --json            # claim the oldest, clearing it
```

`take` clears the request in the same write, which keeps two drainers off one task — the second
sees an empty queue rather than a request somebody is already working.

## 5. The two follow-through workflows

The board identifies work. These two do it.

**Stale PRs.** `mergeStateStatus` is the only field that reports a merely-behind branch;
`mergeable` calls one of those `MERGEABLE`, so a board reading `mergeable` alone would show 0
when 4 PRs needed a rebase.

```bash
skbd needs-rebase          # prints the set, and the command for it
```

A card's `rebase` button and `skbd spawn <id> --action rebase` do not use that skill, or brain.
The agent gets a plain-git brief, written to `~/.nx-work/briefs/<id>.md`. It maps the PR's
stack with `gh`, trial-merges every PR in it against its own base and against the default
branch with `git merge-tree`, restacks bottom first in per-branch worktrees, checks each branch
with `git range-diff`, and pushes with a lease on the old tip. It rebases whenever it is asked, on
any task with an open PR. The trial merges only say where conflicts will be, and the one case it
skips is a stack that already sits on the tip of the default branch. Testing against the default
branch matters because GitHub reports a stacked PR as conflicting when it conflicts with the
default branch, even while it sits cleanly on its own base.

The batch path is separate. `skbd needs-rebase` emits a ready-made `/rebase-conflicting-prs <refs>` line, and the header's `rebase N` button
copies the same line to the clipboard. Run it, then re-scan to pick up the new state. The rebase
itself is local and reversible; the force-push at the end is the one public act, and it needs
your approval regardless.

**Untouched issues.** `/work-assigned-issues` scores the `todo` column and fans background
workers at the ones an agent can land, each in its own worktree, each ending at a draft PR. Those workers write this same store, so their progress appears on the
board as they go.

## Addressing a task

Every command takes whatever you already have — a task id, a bare issue number, an
`owner/repo#N` ref, a full URL, or a Linear key.

```bash
skbd show 37815                 # bare issue number
skbd show nrwl/nx#37883         # the PR on that same task
skbd board
skbd list --lane mine
skbd set 37815 done
skbd attach 37815 <pr-url>      # hang a new PR on an existing task
skbd note 37815 "what I found"
```

A PR ref and the issue it closes resolve to the **same task**, which is the correlation paying
off at the command line.

## What it will not do

- **It writes to GitHub in exactly four ways.** A draft PR of yours can be
  marked ready for review from its card (`skbd ready <id>`), which notifies the PR's reviewers.
  The workflow runs GitHub holds on somebody else's PR can be approved from its card
  (`skbd approve-ci <id>`), which lets the author's workflow code run. Only the runs on the
  PR's current head commit are approved. A PR that is approved, green, free of conflicts and
  not stacked on an unmerged one can be squash-merged from its card (`skbd merge <id>`). The
  commit message is the PR's title with its number and the PR's body, GitHub is asked again
  just before, and the merge is pinned to the head commit that was checked. `--dry-run` prints
  the commit without merging. An open issue on a task found not reproducible can be closed
  from its card (`skbd close-issue <id> --comment=<text>`). The comment is required, the card's
  prompt starts it from the task's note, and it is shown for editing before anything is sent.
  Nothing else here writes to GitHub or Linear. Every outward-facing act stays in the workflow that owns it, behind the approval that
  workflow already has.
- **It launches agents only through `skbd spawn`.** The handler never builds a command. It
  passes a task id that must match `t-<id>` *and* resolve to a record on disk, and the prompt
  comes from a fixed template chosen by the action. Nothing a caller sends reaches a shell.
  Start it with `--no-spawn` to turn the capability off entirely.
- **It holds no state of its own.** Kill it and restart it and nothing is lost, because the
  files are the truth.

## Changing the UI

The app is a Rust crate in `app/`, built on gpui, the UI framework behind Zed.

```bash
cd ~/repos/work-board
app/bundle                 # release build of the board and skbd, wrapped as app/target/Skeinboard.app
pnpm nx run-many -t test   # the Rust tests of the CLI and the app, the skill's spec and the site's tests
pnpm nx run cli:lint       # clippy
```

`skbd ui` opens the bundle when there is one, then a plain release build, then a debug build.
**Re-run `app/bundle` after editing anything in `app/src` or `crates/`**, or `skbd` and the board
stay the old build. A debug build is several times slower to draw, so use it only for a quick look.

What each file is for:

| File | What |
| --- | --- |
| `lib.rs`, `main.rs` | the window: header, columns, keys, actions, the theme picker; `main.rs` only calls `skeinboard::run()` |
| `kit.rs`, `popup.rs` | GPUI Kit's theme set from the board's palette and the board's button on the kit's base button; the kit menus and the notification the board keeps open |
| `pictures.rs` | draws the board off screen to PNGs for the `pictures` example, behind the `pictures` feature |
| `review.rs` | the review prompt: picking PR links out of a paste and queueing them as `skbd review` does |
| `mixer.rs` | the sound mixer: each effect's and track's level and switch, how they are stored, and the panel |
| `menubar.rs` | the macOS menu bar and the `Command` each item and key runs |
| `card.rs`, `overlay.rs` | a card; the menu, help, done list and Slack draft that float over the board |
| `throb.rs` | a button's busy state: the kit's spinner over its unseen words, so its size does not change |
| `field.rs`, `linked.rs` | the text boxes, which are the kit's input and textarea. A `Field` keeps the text and its kit state, and `tend_fields` gives the keyboard to the box that should have it. `linked.rs` is the Slack draft's box, where a link is one piece |
| `prose.rs`, `blocks.rs` | the draft an agent put up for a read, with its notes, edits and verdict; cutting markdown into the blocks it is drawn and noted on by, and the board's markdown style |
| `slack.rs` | which PRs go in the Slack draft. The draft lists every PR of yours in review as a row you click to put in or take out, with when you last asked about it. Copying records that time per PR in the settings file under `asked:<owner/repo#N>`, and a PR asked about within the last day starts unpicked. It is copied as text with `[words](address)` links, which Slack turns into links on paste |
| `state.rs`, `derive.rs`, `menu.rs` | filters, sort and selection; ages and PR state words; what a card's menu offers. No window needed, so these carry the tests |
| `theme.rs`, `picker.rs`, `icons.rs` | packs and their colours; the theme picker; pixel-art, spinning and animated icons |
| `backdrop.rs`, `video.rs`, `webm.rs`, `audio.rs` | pictures, the colour wash and blur; video backdrops (MP4 through AVFoundation, WebM decoded in software); sounds and music |
| `term/` | the built-in terminals: the hub of sessions, the surface that draws one, and the pane for the ones no task owns |
| `cli.rs`, `settings.rs` | the bridge to the `skbd-ops` library and the daemon; what the app remembers in `~/.nx-work/app-settings.json` |

Launch switches for looking at the app without touching it: `SKBD_SHOW=help,menu,select,review,picker,
mixer,slack,drawer,filters` opens overlays at launch, `SKBD_MUTE=1` silences one launch,
`SKBD_BACKGROUND=1` leaves focus where it is, `SKBD_FLOAT=1` keeps the window above
the others, and `SKBD_PERF=1` prints frame timings.

Two probes answer "is it the file or the machine" without opening the board. `skeinboard
--probe-video <file>...` plays each for three seconds and reports the frames that arrived, and
`skeinboard --probe-audio <file>...` plays each through the sound device at 2% volume and reports
how much of it played. The binary is `app/target/Skeinboard.app/Contents/MacOS/skeinboard`.

The tests in `app/src/ui_tests.rs` drive the real board through gpui's own event dispatch (keys,
clicks, the card menu, the theme picker, the Slack draft, the close button) against a throwaway
store and the real `skbd` CLI. A test window cannot be moved, so the header drag is tested only as
far as the press reaching gpui's window-move call.

## Configuration

Settings live in `~/.skeinboard/config.json`. `skbd config` lists every one with its
value and where it came from, `skbd config set <key> <value>` writes one, and
`skbd config unset <key>` drops it.

The board edits the same file. **Settings…** in the Skeinboard menu, or `cmd-,`, opens a window
with a sidebar of sections: Sweeps, Repos, Agents, Board and Prompts. A section's badge counts
what the file holds for it. Which section a setting is in is its group in `crates/skbd-config/src/config.rs`, so a new
setting needs no change to the app. Prompts is the editor for the `prompts` setting. It unfolds to every repo and
each repo, and a repo to its briefs. A brief opens in a code editor, and `cmd-s` saves through
`skbd prompt`. Under every repo the editor holds the brief's template. Under a repo it holds that
repo's instructions, with a toggle between extend and replace.
`SKBD_SHOW=settings:prompts` opens the window on a section, for looking at it.

The other sections list each
setting with its value, where the value came from and what it is for. Pressing a setting opens
it for typing, enter saves it, and an empty value takes it out of the file. A true-or-false
setting flips on a press, and **reset** drops a setting the file holds. Each change goes through
`skbd config set` or `unset`, so a value of the wrong kind is refused with the CLI's own reason
and nothing is written. The store and the sweep timer are read when the board opens, so a
change to `store`, `ui.rescan` or `ui.scan` waits for the next launch. `app/src/config.rs`
holds the window.

| Key | What it is | Without it |
|---|---|---|
| `store` | where tasks, notes, the log and theme packs are kept | beside the settings, in `~/.skeinboard` |
| `github.org` | the one org a sweep covers | the sweep covers everything of yours |
| `github.defaultRepo` | the `owner/repo` a bare number means | a bare number is refused |
| `github.limit`, `linear.limit` | how many items a sweep asks for | 100 |
| `github.bin` | the `gh` program | `gh` |
| `checkouts` | `owner/repo` to `{path, baseRef?}` as JSON: its main checkout, and the ref its new work is cut from when pinned (`skbd config checkout` and `skbd config base` each set one repo's) | `reposDir` is used, and the base is the remote HEAD, then `main` or `master` |
| `reposDir` | where other repos are, as `<reposDir>/<repo>` | a repo not in `checkouts` has no checkout |
| `worktreeRoot` | worktrees go at `<worktreeRoot>/<repo>/<name>` | `<store>/worktrees` |
| `themesDir` | your theme packs | `<store>/themes` |
| `ui.scan`, `ui.rescan` | whether the board sweeps as it opens, and how often after | `true`, `5m` (`off` for never) |
| `mux` | where new agents open | wherever the board was started |
| `herdr.bin`, `herdr.space`, `tmux.bin`, `tmux.socket`, `orca.bin` | each multiplexer's program and place | the program's own name, `skeinboard` |

Nothing that describes one person's machine has a built-in value. Each setting has an
environment variable that overrides the file for one run (`skbd config` names it when it is in
effect), which is what the tests use (`SKBD_STORE` is the one for `store`). Two things stay in the environment only: `SKBD_DIR`,
which names a different directory for the settings file (and for the store, unless `store` is
set), and `LINEAR_TOKEN`, because a secret does not belong in the file.

Everything lives in `~/repos/work-board`, symlinked into `~/.local/bin` (`skbd`, from
`app/target/Skeinboard.app/Contents/MacOS/skbd`) and
`~/.claude/skills/skeinboard` (this file). It depends on nothing in the nx checkout.
