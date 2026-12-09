# The board

The board is a native macOS app. It shows every live task as a card, in columns by who the task is waiting on. `skbd` opens it.

## Columns

The board has six columns, in this order. The order is the same in every theme.

| Column         | Lane        | What it holds                                                 |
| -------------- | ----------- | ------------------------------------------------------------- |
| to start       | `todo`      | nothing is open against the task yet                          |
| with others    | `community` | only somebody else's PR is open, and it is not waiting on you |
| in motion      | `active`    | an agent is on the task, or CI is running                     |
| your move      | `mine`      | the next step is yours                                        |
| in review      | `review`    | your PR is open and waiting on a reviewer                     |
| ready to merge | `ready`     | a PR is approved, green and mergeable                         |

**ready to merge** appears only when a card is in it. **address feedback** takes a card out of it, because more work is on the way. The card comes back when the agent reports that it has finished, or when a new commit lands and passes its checks.

Two more lanes are not columns. `done` is a drawer at the bottom of the window, opened with `d`. `broken` holds records whose front matter does not parse, and the board shows those in a red banner across the top.

A lane is computed and never stored, so cards do not drag between columns. [How Skeinboard works](./overview.md#statuses-and-lanes) explains why.

### What puts a card in a column

The rules run in this order, and the first one that matches decides the lane.

| #   | The task                                                                                                                                     | Lane        |
| --- | -------------------------------------------------------------------------------------------------------------------------------------------- | ----------- |
| 1   | is `not-reproducible` and still holds an open GitHub issue of yours                                                                          | `mine`      |
| 2   | is `done`, `dismissed` or `not-reproducible`                                                                                                 | `done`      |
| 3   | has a hold that still stands, and its agent has not asked or failed                                                                          | `community` |
| 4   | is `needs-input` or `failed`                                                                                                                 | `mine`      |
| 5   | is `running`, `queued` or `reproduced`                                                                                                       | `active`    |
| 6   | has a review verdict on somebody else's PR that you have not delivered                                                                       | `mine`      |
| 7   | has a PR of yours with conflicts, a branch behind its base, failed CI or unanswered changes requested                                        | `mine`      |
| 8   | has somebody else's PR that was pushed after you requested changes                                                                           | `mine`      |
| 9   | has a PR whose workflow runs wait for a maintainer's approval                                                                                | `mine`      |
| 10  | has a PR of yours, or an approved PR of somebody else's, with CI still running                                                               | `active`    |
| 11  | has a PR that is approved, with passed checks, mergeable, up to date and not stacked on an open PR, and no feedback on it is being addressed | `ready`     |
| 12  | has an approved PR that is not yet ready to merge, unless it is somebody else's read-only branch and needs a fix                             | `mine`      |
| 13  | has a draft of yours with green CI, or a review found changes needed on your PR and no review loop is answering it                           | `mine`      |
| 14  | has open PRs that are all somebody else's                                                                                                    | `community` |
| 15  | has any other open PR                                                                                                                        | `review`    |
| 16  | has nothing open left, holds only somebody else's PRs with one merged, or its PR merged and another task's open PR carries its ticket        | `done`      |
| 17  | has every PR of yours merged and an issue or started ticket still open                                                                       | `mine`      |
| 18  | anything else                                                                                                                                | `todo`      |

An approved PR stacked on another open PR is never ready to merge and never makes the card your move. It cannot land until the PR under it does.

### What the live agent changes

The board reads each agent's state from its multiplexer every time it builds, and adjusts the status before the rules above run. The stored status is not changed.

| The agent                                           | Effect                                                                        |
| --------------------------------------------------- | ----------------------------------------------------------------------------- |
| is working, whatever the record says                | the task counts as `running`, so the card is **in motion**                    |
| is blocked on a question                            | the task counts as `needs-input`, so the card is **your move**                |
| is idle while the record says `running`             | the PR decides the lane. With no open or merged PR, the card is **your move** |
| is gone while the record says `running` or `queued` | the PR decides the lane, and the card says `its agent's tab is gone`          |

A task can list several agents, and one rule covers them. The task counts as `running` while any agent is working. With none working, it counts as `needs-input` while any agent is blocked. With none working or blocked, every agent has stopped, and the PR decides as it does for one agent.

The board writes an idle agent's correction into the record, so the file and the card agree, and the journal keeps the reason. A record marked `running` that names no agent and has an open PR of yours is corrected the same way. A tab that is gone is only shown on the card. A multiplexer that did not answer looks the same as a closed tab, so the record keeps its claim.

Uncommitted or unpushed work in the task's worktree keeps the card **in motion** while an agent is working on it. With no agent on it, the card goes to **your move** and says how much work is stranded.

### Order inside a column

Each column has its own default order, called smart order.

| Column                 | Order                                                                                                                  |
| ---------------------- | ---------------------------------------------------------------------------------------------------------------------- |
| your move              | an agent waiting on you, then a failed agent, an approved PR, a re-review or draft, red CI, conflicts, a branch behind |
| in review, with others | oldest update first, because the PR nothing has happened on is the one to nudge                                        |
| to start               | highest confidence first, then newest                                                                                  |
| the rest               | newest first                                                                                                           |

Stacked PRs stay together. A card whose PR sits on another card's PR is indented beneath it with a dashed edge. The `↓ on #N` and `↑ #N` chips jump along the stack.

Press `o`, or the order button in the header, to cycle through smart order, last update, last commit and priority. The choice persists.

## Cards

A card shows, from top to bottom:

- **The title**, and a clock on the right. **in motion** shows how long the agent has run. Other columns show the time since the last update, and **in review** marks it stale after five days.
- **Tags** for the priority, each Linear project and up to three labels.
- **Reasons**, one line each, for what the rows below cannot show. Examples are `agent is waiting on you`, `held: waiting on the community` and `its agent's tab is gone`.
- **Stack chips**, when its PR is stacked.
- **One row per ref.** A row has the kind (`ISSUE`, `PR`, `LINEAR`), the ref, the author when the PR is somebody else's, and the title. Clicking a row opens its page.
- **A foot** with chips and buttons.

### PR rows

A PR row ends with two markers.

| Marker                    | Meaning                                                   |
| ------------------------- | --------------------------------------------------------- |
| `✓ ci passed`             | checks passed                                             |
| `◌ ci running`            | checks still running                                      |
| `✕ ci failed`             | a check failed                                            |
| `▶ approve ci`            | workflow runs are held for a maintainer's approval        |
| `open`, `◇ draft`         | no review decision yet                                    |
| `✓ approved`              | approved                                                  |
| `✎ changes`               | changes requested, not yet answered                       |
| `✎ changes · pushed`      | changes requested, and the author has pushed since        |
| `✎ changes · resolved`    | changes requested, and every thread is resolved           |
| `⚠ conflicts`, `↧ behind` | the branch conflicts with its base, or is behind it       |
| `✓ merged`, `✕ closed`    | no longer open                                            |
| `read-only`               | a fork branch whose author did not allow maintainer edits |

### Chips

| Chip                                  | Meaning                                                                                                                                                                                                 |
| ------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `? agent is asking`                   | an agent of the task has stopped at a question or a permission prompt                                                                                                                                   |
| `? your move`                         | the task is `needs-input` for another reason. The tooltip says which                                                                                                                                    |
| `✕ agent failed`                      | the task's status is `failed`                                                                                                                                                                           |
| `high`, `medium`, `low`               | confidence that an agent can land it, shown in **to start**                                                                                                                                             |
| `✓ review passed`, `✕ changes needed` | the last review verdict. Its note is the tooltip. It dims and adds `pushed since` when the PR has a newer commit                                                                                        |
| `review loop 2/5`                     | a review loop is on round 2 of 5. It reads `codex review 1/5` while the second reviewer has the PR. The verdict chip is hidden while a loop runs                                                        |
| `✕ review could not finish`           | the agent reviewing the PR reported that it failed, so there is no verdict and any review loop has stopped. The chip's tooltip gives the agent's reason. `✕ agent failed` is the same for any other job |
| the branch name                       | the branch recorded on the task                                                                                                                                                                         |
| `queued: review`                      | a job is queued for the task                                                                                                                                                                            |
| `working`, `blocked`, `idle`, `gone`  | the live state of the task's lead agent. Each extra agent with a terminal has one more chip                                                                                                             |
| `session`                             | opens the agent's session link                                                                                                                                                                          |

[Reviews](./reviews.md) covers verdicts and the review loop. [Agents](./agents.md) covers agent state.

### Buttons

A card carries only the buttons that apply to it.

| Button                                                      | Shown when                                                                       | Does                                                            |
| ----------------------------------------------------------- | -------------------------------------------------------------------------------- | --------------------------------------------------------------- |
| **work it**, **fix CI**, **address review**, **look at it** | the card is in **to start** or **your move**. The label says which job it starts | starts an agent on the task, or sends the job to its live agent |
| **focus**                                                   | its agent is alive                                                               | brings the agent that needs you to the front                    |
| **resume agent**                                            | its agent's tab is gone                                                          | reopens the agent in the session it had                         |
| **rebase**                                                  | an open PR conflicts or is behind                                                | sends a rebase to an agent                                      |
| **address feedback**                                        | comments arrived after the last push                                             | sends the comments to an agent                                  |
| **review pr**, **review again**                             | somebody else's PR is open                                                       | starts a review of it                                           |
| **cancel review**                                           | a review is queued                                                               | takes it out of the queue                                       |
| **mark ready**                                              | a draft of yours is open                                                         | marks it ready for review on GitHub                             |
| **approve ci**                                              | workflow runs are held                                                           | approves the runs on the PR's head commit                       |
| **merge**                                                   | a PR is ready to merge                                                           | squash-merges it                                                |
| **close issue**                                             | the task is not reproducible and its issue is open                               | shows a comment to edit, then closes the issue                  |
| **✕ failed**                                                | the last action on the task failed                                               | opens the details, with the error at the top                    |

While an action runs, its button shows three pulsing dots and takes no presses. It shows a tick when the action works.

**mark ready** and **approve ci** write to GitHub, so they take two presses. The first press turns the button into **confirm?**. A second press within six seconds runs it, and `esc` disarms it.

A failure stays on the task until you dismiss it or act on the task again. It is also written to `board.log` in the store.

## Details

Click a card to open its details. The card menu's **details** item opens the same view.

The details show every reason in full, the task's facts (status, priority, projects, labels, branch, worktree, agents, note), each linked ticket, issue and PR with its whole title, and the notes written on the record.

Each action sits beside what it acts on.

| Row                      | Actions                                                                                     |
| ------------------------ | ------------------------------------------------------------------------------------------- |
| task                     | **copy** the id                                                                             |
| status                   | a pill. Press it to lay out the other statuses, then press one to set it                    |
| agents                   | **focus**, **resume**, and **launch…** or **tell it…**, on the first agent's row            |
| waiting on               | **hand to the community**, or **take it back**                                              |
| a linked ref             | opens its page. **copy link**, and on a PR **mark ready** or **approve CI** when they apply |
| SAID SINCE THE LAST PUSH | each waiting comment, with **address feedback** and **not review feedback**                 |
| the foot                 | **refetch**, **rebase it**, **review pr** and the task's job button                         |

Every agent with a terminal on record has a row under **agents**. The row gives the agent's state, its action and kind, and the multiplexer it runs in.

`esc` closes the details. Any other key closes them and then acts on the task, so a click followed by `w` still works it. A press outside the details closes them too.

### Terminal tabs

A task with an agent in a built-in terminal has a strip of tabs under its title. The first tab is the details. Each tab after it is the terminal of one agent. A tab is named by the agent's action and kind, such as `review · claude`, and by the agent's name when it has neither. It shows the agent's state as **working**, **asking**, **idle** or **ended**, and as **running** when the agent has not reported one. An agent in herdr, tmux or Orca has a row in the details and no tab.

A terminal tab makes the details fill the window and gives the terminal the keyboard. `esc` and every key typed without `cmd` go to the terminal's program.

| Key                             | Does                                           |
| ------------------------------- | ---------------------------------------------- |
| `cmd-shift-]` and `cmd-shift-[` | go to the next or the previous tab             |
| `cmd-1` to `cmd-9`              | pick a tab. `cmd-1` is the details             |
| `cmd-j`                         | close the details when a terminal tab is shown |
| `cmd-v`                         | paste                                          |
| `cmd-c`                         | copy what a drag selected                      |

The keys that change tabs work on the details tab too, and stepping past the last tab wraps round to the first. **hide** at the end of the strip closes the details. The wheel scrolls back through 10,000 lines. A terminal whose program ended keeps its last screen, and its tab shows **✕** to forget it.

`f` on a card, the card's **focus** button and the menu's **focus its agent** open the details on the tab of the agent that needs you, when that agent is in a built-in terminal. `cmd-j` and the **terminals** chip in the footer do the same for the whole board. Both pick an asking agent first, then an idle one, then a working one. The chip counts the terminals and the agents that are asking.

## The card menu

Right-click a card for its menu. Arrow keys and `enter` work inside it. An item appears only when it applies.

| Item                                        | Shown when                                                    | Runs                                                  |
| ------------------------------------------- | ------------------------------------------------------------- | ----------------------------------------------------- |
| open PR `#N`, open issue `#N`, open ticket  | the ref has a link (up to three of each)                      | opens it in the browser                               |
| mark `#N` ready for review                  | a draft of yours                                              | `skbd ready`, after a second press on the card        |
| close `#N`…                                 | the issue of a not-reproducible task                          | `skbd close-issue`, after you edit the comment        |
| merge `#N`                                  | the PR is ready to merge                                      | `skbd merge`                                          |
| approve CI on `#N`                          | workflow runs are held                                        | `skbd approve-ci`, after a second press on the card   |
| details                                     | always                                                        | opens the details                                     |
| refetch                                     | always                                                        | `skbd scan --task <id>`                               |
| focus its agent                             | its agent is alive                                            | `skbd focus`                                          |
| resume its agent                            | its agent is gone                                             | `skbd spawn <id> --resume`                            |
| work it, fix CI, address review, look at it | the card is in **to start**, **your move** or **with others** | `skbd spawn <id> --action work`                       |
| launch an agent…, tell its agent…           | agents can be opened                                          | asks what to say, then `skbd spawn <id> --action ask` |
| hand to a fresh agent…                      | the task has an agent                                         | `skbd spawn <id> --action ask --force`                |
| detach its agent                            | the task has an agent                                         | `skbd adopt <id> --clear`                             |
| rebase it                                   | an open PR whose branch takes a push                          | `skbd spawn <id> --action rebase`                     |
| review its PR, review its PR again          | any open PR, yours included                                   | `skbd spawn <id> --action review`                     |
| review and fix until it passes              | the task has an open PR you can push to                       | `skbd loop <id> on`                                   |
| stop its review loop                        | a review loop is on                                           | `skbd loop <id> off`                                  |
| address review feedback                     | comments are waiting                                          | `skbd spawn <id> --action address`                    |
| not review feedback                         | comments are waiting                                          | `skbd feedback <id> --dismiss`                        |
| waiting on the community                    | the card is in **your move**, **in review** or **to start**   | `skbd hold <id>`                                      |
| take it back                                | the task is held                                              | `skbd release <id>`                                   |
| copy task id, copy link                     | always, and when a ref has a link                             | copies to the clipboard                               |
| mark done, mark dismissed, mark triaged     | the task does not already have that status                    | `skbd set <id> <status>`                              |

A hold moves a task to **with others**. It lapses when one of the task's open PRs gets a new commit, so the card comes back when the other person acts.

## Keyboard

Press `?` for this list in the app.

| Key        | Does                                                  |
| ---------- | ----------------------------------------------------- |
| `j` `k`    | move down and up the column. The arrow keys also work |
| `h` `l`    | move between columns                                  |
| `1` to `6` | jump to a column                                      |
| `enter`    | open the PR, or the issue when there is none          |
| `w`        | work it                                               |
| `b`        | rebase it                                             |
| `f`        | focus its agent                                       |
| `cmd-j`    | open the terminal of the agent that most needs a look |
| `c`        | copy the task id                                      |
| `/`        | filter by text. `esc` clears                          |
| `p`        | open the priority filter                              |
| `a`        | show only tasks with a PR you wrote                   |
| `g`        | sweep GitHub and Linear now                           |
| `r`        | reload from disk                                      |
| `d`        | show what is done                                     |
| `t`        | switch to another theme                               |
| `m`        | sound and music on or off                             |
| `v`        | backdrop on or off                                    |
| `o`        | cycle the order                                       |
| `s`        | draft a Slack message asking for review of your PRs   |
| `R`        | review a pull request from its link                   |
| `n`        | start a new task                                      |
| `?`        | show the keys                                         |
| `esc`      | close whatever is open                                |

The menu bar adds the standard macOS keys.

| Key           | Does              |
| ------------- | ----------------- |
| `cmd-,`       | open the settings |
| `cmd-n`       | start a new task  |
| `cmd-f`       | filter            |
| `cmd-r`       | reload            |
| `shift-cmd-r` | sweep             |
| `cmd-w`       | close the window  |
| `cmd-m`       | minimize          |
| `cmd-h`       | hide              |
| `cmd-q`       | quit              |

The same commands are in the **Board**, **Task** and **View** menus. **Board > Agents Run In** chooses the multiplexer, and **View > Theme** pins a theme.

## The terminal pane

A built-in terminal that no task owns has no details to be a tab of. A shell opened with `skbd term open` is one. The pane floats over the board and lists only these terminals.

The footer shows a **shells** chip while there is such a terminal, and the chip opens the pane. `cmd-j` and the **terminals** chip open the pane when no task has an agent in a built-in terminal. A press outside the pane hides it.

Tabs along the top of the pane name each terminal and its state. **+ shell** opens a login shell in a new tab. A terminal whose program ended keeps its last screen, and its tab shows **✕** to forget it.

| Key                | Does                          |
| ------------------ | ----------------------------- |
| `cmd-j`            | hide the pane                 |
| `cmd-t`            | open a login shell            |
| `cmd-1` to `cmd-9` | pick a tab                    |
| `cmd-v`            | paste                         |
| `cmd-c`            | copy what a drag selected     |
| `cmd-enter`        | make the pane fill the window |

The **widen** button does the same as `cmd-enter`. The wheel scrolls back through 10,000 lines.

The daemon owns every built-in terminal, so closing the board ends no agent. [Agents](./agents.md#the-built-in-terminals) covers the terminals and the `skbd term` commands.

## The header

The header has the **+ new task** and **review a pr** buttons, the filters (**my prs**, priority, text), the order button, **scan** and **?**. The **scan** button's tooltip says when the last sweep ran and what it read.

Three things appear in the header only when they apply.

- **● N blocked** pulses when an agent has stopped to ask. Click it to go to that agent.
- **rebase N** appears when N of your PRs need a rebase. It copies a `/rebase-conflicting-prs` line for them to the clipboard.
- **⚠ no Linear** shows when sweeps run without a Linear token.

## New task

**+ new task** (`n`, `cmd-n`, or **Board > New Task…**) starts a task with no issue, ticket or PR behind it.

1. Type what the agent should do. The first line becomes the task's title.
2. Pick the repos the agent needs a worktree in. The list holds the repos with a checkout on this machine, and your default repo starts picked. With no repo picked, the agent starts in your home folder.
3. Press `cmd-enter` to start, or `esc` to cancel.

The dialog runs `skbd launch`. [Worktrees](./worktrees.md) covers the branch and worktree it makes.

## Settings

**Skeinboard > Settings…** (`cmd-,`) opens a window over `~/.skeinboard/config.json`. A sidebar lists five sections.

| Section | Holds                                                                    |
| ------- | ------------------------------------------------------------------------ |
| Sweeps  | what a sweep of GitHub and Linear covers, and how often it runs          |
| Repos   | where repos are checked out and where worktrees are made                 |
| Agents  | which agent does the work, where its tab opens and how far it goes alone |
| Board   | where the board keeps its own files                                      |
| Prompts | your own instructions, added to the briefs agents are sent               |

Each setting shows its value, where the value came from and what it is for. Press a setting to type a new value, and press `enter` to save. An empty value takes the setting out of the file. A true-or-false setting flips on a press. **reset** drops a setting the file holds.

Each change runs `skbd config set` or `skbd config unset`, so a value of the wrong kind is refused and nothing is written. Changes to `store`, `ui.scan` and `ui.rescan` take effect the next time the board opens.

In **Prompts**, pick a repo or every repo, press a brief, write its instructions and save with `cmd-enter`. See [Prompts](./prompts.md). Every setting is listed in [Settings](./settings.md).

## Opening the board

```bash
skbd ui [--theme <id>] [--rescan 5m] [--scan] [--no-spawn]
```

| Flag           | Does                                                                      |
| -------------- | ------------------------------------------------------------------------- |
| `--theme <id>` | start on this theme pack                                                  |
| `--scan`       | sweep once as the board opens, whatever `ui.scan` says                    |
| `--no-scan`    | do not sweep as the board opens                                           |
| `--rescan 10m` | sweep this often. `90s`, `5m` and `1h` work, and a bare number is seconds |
| `--no-rescan`  | sweep only when asked                                                     |
| `--no-spawn`   | never open agents. Cards queue their jobs instead                         |
| `--detach`     | open the board and return, without following its log                      |

Without flags, the board sweeps as it opens and every five minutes after. The `ui.scan` and `ui.rescan` settings change that for every launch. A rescan interval under 60 seconds is raised to 60 seconds.

`skbd ui` stays attached and prints each sweep and board action as it is logged. Ctrl-C closes the board.

Run `skbd themes` for the theme ids. [Themes](./themes.md) covers packs, backdrops and sound.

## The board in a terminal

`skbd board` prints the same lanes as text.

```bash
skbd board
skbd board --all     # include done tasks
skbd board --json    # the lanes as JSON
```

The headings differ from the app's column names.

| Heading               | Lane        |
| --------------------- | ----------- |
| READY TO MERGE        | `ready`     |
| WAITING ON YOU        | `mine`      |
| IN FLIGHT             | `active`    |
| WAITING ON A REVIEWER | `review`    |
| WITH THE COMMUNITY    | `community` |
| READY TO START        | `todo`      |
| DONE                  | `done`      |
| UNREADABLE RECORDS    | `broken`    |

Each task prints its id, status, title, refs and every reason it is in its lane.

```text
t-owner-repo-123  [pr-open]
  Watcher drops events after a rename
  ...
  -> owner/repo#456 CI failed
```

`skbd list` prints tasks without grouping. `--lane` keeps one lane, in that lane's smart order.

```bash
skbd list --lane mine
skbd list --all --json
```

`--lane` takes `todo`, `community`, `active`, `mine`, `review`, `ready`, `done` or `broken`. [Tasks](./tasks.md) covers the commands that act on what these print.
