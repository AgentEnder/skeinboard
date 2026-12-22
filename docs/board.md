# The board

The board is a native macOS app. It shows every live task as a card, in columns by who the task is waiting on. `skbd` opens it. Everything on this page is done in that window, with the mouse or the keyboard.

![The board with sample tasks in all six columns](../docs-site/public/pictures/board.jpg)

## Columns

The board has six columns, in this order. The order is the same in every theme.

| Column         | Lane        | What it holds                                                 |
| -------------- | ----------- | ------------------------------------------------------------- |
| to start       | `todo`      | nothing is open against the task yet                          |
| with others    | `community` | only somebody else's PR is open, and it is not waiting on you |
| in motion      | `active`    | an agent is on the task or about to be, or CI is running      |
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
| 4   | is `needs-input`, or is `failed` with something still open                                                                                   | `mine`      |
| 5   | is `running`, `queued` or `reproduced`, or has a review loop about to send its next review or fix                                            | `active`    |
| 6   | has a review loop whose reviewer stopped without a verdict                                                                                   | `mine`      |
| 7   | has a review verdict on somebody else's PR that you have not delivered                                                                       | `mine`      |
| 8   | has a PR of yours with conflicts, a branch behind its base, failed CI or unanswered changes requested                                        | `mine`      |
| 9   | has somebody else's PR that was pushed after you requested changes                                                                           | `mine`      |
| 10  | has a PR whose workflow runs wait for a maintainer's approval                                                                                | `mine`      |
| 11  | has a PR of yours, or an approved PR of somebody else's, with CI still running                                                               | `active`    |
| 12  | has a PR that is approved, with passed checks, mergeable, up to date and not stacked on an open PR, and no feedback on it is being addressed | `ready`     |
| 13  | has an approved PR that is not yet ready to merge, unless it is somebody else's read-only branch and needs a fix                             | `mine`      |
| 14  | has a draft of yours with green CI, or a review found changes needed on your PR and no review loop is answering it                           | `mine`      |
| 15  | has open PRs that are all somebody else's                                                                                                    | `community` |
| 16  | has any other open PR                                                                                                                        | `review`    |
| 17  | has nothing open left, holds only somebody else's PRs with one merged, or its PR merged and another task's open PR carries its ticket        | `done`      |
| 18  | has every PR of yours merged and an issue or started ticket still open                                                                       | `mine`      |
| 19  | anything else                                                                                                                                | `todo`      |

An approved PR stacked on another open PR is never ready to merge and never makes the card your move. It cannot land until the PR under it does.

### What the live agent changes

The board reads each agent's state from its multiplexer every time it builds, and adjusts the status before the rules above run. The stored status is not changed.

| The agent                                           | Effect                                                                        |
| --------------------------------------------------- | ----------------------------------------------------------------------------- |
| is working, whatever the record says                | the task counts as `running`, so the card is **in motion**                    |
| is blocked on a question                            | the task counts as `needs-input`, so the card is **your move**                |
| is idle while the record says `running`             | the PR decides the lane. With no open or merged PR, the card is **your move** |
| is gone while the record says `running` or `queued` | the PR decides the lane, and the card says `its agent's tab is gone`          |

A working agent also outranks a `not-reproducible` finding, because an agent that carries on after finding nothing is working again. A task marked `done` or `dismissed` stays where it is.

A task can list several agents, and one rule covers them. The task counts as `running` while any agent is working. With none working, it counts as `needs-input` while any agent is blocked. With none working or blocked, every agent has stopped, and the PR decides as it does for one agent.

The board writes an idle agent's correction into the record, so the file and the card agree, and the journal keeps the reason. A record marked `running` that names no agent and has an open PR of yours is corrected the same way. A tab that is gone is only shown on the card. A multiplexer that did not answer looks the same as a closed tab, so the record keeps its claim.

Uncommitted or unpushed work in the task's worktree keeps the card **in motion** while an agent is working on it. With no agent on it, the card goes to **your move** and says how much work is stranded. Commits are not counted as unpushed while the task holds an open PR of yours that no sweep has read yet, because a branch pushed by another tool leaves no trace in the worktree and only the PR can say what it holds.

A worktree can also fall behind its PR, when CI, a reviewer or another machine pushes to the branch. The card then says **its worktree lacks the newest commits on** the PR. Each sweep and refetch tells the task's live agent to fetch and integrate them, once for each commit that arrives. An agent waiting on a question is told on a later sweep. The check compares the time of the PR's last commit with the worktree's history, so it runs no fetch. A worktree whose own head is on no remote is left alone, because a branch rewritten here and not yet pushed looks the same. So is one whose head was made after the PR's last commit, which is what a rebase pushed from the worktree looks like until the next refetch.

### Notifications

The app raises a macOS notification each time a task moves into **your move**. The notification names the task and the first reason on its card. Several tasks that arrive together share one notification.

| Detail              | Behavior                                                                           |
| ------------------- | ---------------------------------------------------------------------------------- |
| When the app starts | Tasks already in **your move** are not announced.                                  |
| While the app is up | A notification shows even when the board is the app in front.                      |
| A click             | Opens the task's details, or the draft. One about several tasks opens the board.   |
| Sound               | The notification is silent while the board's sound is muted.                       |
| Switching them off  | Pick **View > Turn Notifications Off**. The choice is kept in `app-settings.json`. |
| The first launch    | macOS asks once whether Skeinboard may notify you.                                 |

Only the app sends notifications, so none arrive while it is closed. The setting in **System Settings > Notifications > Skeinboard** decides how they look.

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

## Filters

The header has a search box and a **filter** button. They narrow every column and the done drawer. A column that is hiding cards counts what it shows over what it holds, such as `3/5`.

Press `/` or click the search box to type. The text is matched against each task's title, id, status, priority, projects, labels and linked refs. `enter` ends typing and `esc` clears the text.

Press `F` or click **filter** to open the filter menu. It lists what the tasks on the board carry, in sections, with a count of tasks beside each row.

| Section     | Rows                                              |
| ----------- | ------------------------------------------------- |
| top row     | only tasks with a PR of yours                     |
| GitHub      | each organization, with its repositories under it |
| Linear team | the team key of each ticket, such as `NXC`        |
| Priority    | each priority, and **no priority**                |
| Project     | each project, and **no project**                  |
| Label       | each label, and **no label**                      |

The GitHub and Linear team sections come from those plugins, and a plugin you install can add sections of its own. See [Filter sections](plugins.md#filter-sections).

Every row is on until you turn it off. Click a row to turn it off or on, and the menu stays open. A task is shown when every section passes it. A section passes a task when any of the task's rows in that section is on. A task with no row in a section passes that section, so a task with only a Linear ticket is never hidden by a repository.

An organization that is off hides the tasks of all its repositories, and those repository rows are dimmed. A task with refs in two repositories stays while either one is on.

| Action                        | Does                                                          |
| ----------------------------- | ------------------------------------------------------------- |
| click a row                   | turns it off or on                                            |
| `option`-click a row          | leaves that row on and turns off the rest of its kind         |
| **all** on a section          | turns every row of the section on                             |
| **none** on a section         | turns every row of the section off                            |
| **clear all**                 | turns everything back on. It shows only when something is off |
| `j` `k` or the arrows         | move through the rows                                         |
| `enter` or `space`            | turns the row off or on. `option-enter` leaves only it on     |
| `esc`, `F` or a press outside | closes the menu and keeps what you chose                      |

A section with more than nine rows lists the eight most common and a **more** row that opens the rest. Rows that are off are always listed.

The button says how much is narrowed, such as `filter · my PRs · 3 off`. What is off persists between launches. Only what is off is stored, so an organization, repository or team first seen in a later sweep shows straight away. `a` still switches **only tasks with a PR of yours** without opening the menu.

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

| Chip                                  | Meaning                                                                                                                                                                                                                       |
| ------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `? agent is asking`                   | an agent of the task has stopped at a question or a permission prompt                                                                                                                                                         |
| `? your move`                         | the task is `needs-input` for another reason. The tooltip says which                                                                                                                                                          |
| `✕ agent failed`                      | the task's status is `failed`                                                                                                                                                                                                 |
| `high`, `medium`, `low`               | confidence that an agent can land it, shown in **to start**                                                                                                                                                                   |
| `✓ review passed`, `✕ changes needed` | the last review verdict. Its note is the tooltip. It dims and adds `pushed since` when the PR has a newer commit                                                                                                              |
| `review loop next`                    | a review loop is set, and no review has started because the agent is still on the work. The chip is dim until the first review is sent                                                                                        |
| `reviewing 2/5`                       | review 2 of up to 5 is running. `fixing review 2/5` means the agent is fixing what that review found. The chip reads `codex reviewing 1/5` while the second reviewer has the PR. The verdict chip is hidden while a loop runs |
| `✕ review gave no verdict`            | the reviewer stopped without a verdict, so the loop is not moving. The task is in **your move**. Pick **review again** or **stop review loop** from the card's menu                                                           |
| `✕ review could not finish`           | the agent reviewing the PR reported that it failed, so there is no verdict and any review loop has stopped. The chip's tooltip gives the agent's reason. `✕ agent failed` is the same for any other job                       |
| `⧖ review queued 2/4`                 | a review the board owes the task is second of four waiting for one of the three review places. The tooltip gives the limit. It reads `review starting` or `fix starting` once the step is being sent                          |
| the branch name                       | the branch recorded on the task                                                                                                                                                                                               |
| `queued: review`                      | a job is queued for the task                                                                                                                                                                                                  |
| `working`, `blocked`, `idle`, `gone`  | the live state of the task's lead agent. Each extra agent with a terminal has one more chip                                                                                                                                   |
| `session`                             | opens the agent's session link                                                                                                                                                                                                |

[Reviews](./reviews.md) covers verdicts and the review loop. [Agents](./agents.md) covers agent state.

### Buttons

A card carries only the buttons that apply to it.

| Button                                                        | Shown when                                                                                                                                      | Does                                                            |
| ------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------- |
| **work it**, **fix CI**, **address feedback**, **look at PR** | the card is in **to start** or **your move**. The label says which job it starts. **look at PR** is left out when the task already has an agent | starts an agent on the task, or sends the job to its live agent |
| **focus**                                                     | its agent is alive                                                                                                                              | brings the agent that needs you to the front                    |
| **resume agent**                                              | its agent's tab is gone                                                                                                                         | reopens the agent in the session it had                         |
| **rebase**                                                    | an open PR conflicts or is behind                                                                                                               | sends a rebase to an agent                                      |
| **address feedback**                                          | comments arrived after the last push                                                                                                            | sends the comments to an agent                                  |
| **review PR**, **review again**                               | somebody else's PR is open                                                                                                                      | starts a review of it                                           |
| **cancel review**                                             | a review is queued                                                                                                                              | takes it out of the queue                                       |
| **mark ready**                                                | a draft of yours is open                                                                                                                        | marks it ready for review on GitHub                             |
| **approve CI**                                                | workflow runs are held                                                                                                                          | approves the runs on the PR's head commit                       |
| **merge**                                                     | a PR is ready to merge                                                                                                                          | squash-merges it                                                |
| **close issue**                                               | the task is not reproducible and its issue is open                                                                                              | shows a comment to edit, then closes the issue                  |
| **✕ failed**                                                  | the last action on the task failed                                                                                                              | opens the details, with the error at the top                    |

While an action runs, its button shows a spinner and takes no presses. It shows a tick when the action works.

**mark ready** and **approve CI** write to GitHub, so they take two presses. The first press turns the button into **confirm?**. A second press within six seconds runs it, and `esc` disarms it.

A failure stays on the task until you dismiss it or act on the task again. It is also written to `board.log` in the store.

## Details

Click a card to open its details. The card menu's **details** item opens the same view.

The details show every reason in full, the task's facts (status, agents, priority, projects, labels, branch, worktree, note), each linked ticket, issue and PR with its whole title, and the notes written on the record.

A task with no agent opens its details as a compact box. A task with an agent opens them at one full size, with a column of tabs on the left.

Each action sits beside what it acts on.

| Row          | Actions                                                                                       |
| ------------ | --------------------------------------------------------------------------------------------- |
| task         | **copy** the id                                                                               |
| status       | a pill. Press it to lay out **done**, **dismissed** and **triaged**, then press one to set it |
| agents       | a count, such as `1` or `none`. **focus**, **resume**, and **launch…** or **message…**        |
| waiting on   | **hand to the community**, or **take back**                                                   |
| a linked ref | opens its page, and **copy link** copies its address                                          |
| FEEDBACK     | each waiting comment, with **dismiss feedback** under them                                    |
| the foot     | **refetch**, **rebase**, **review PR**, the job button, and **approve CI** and its like       |

`esc` closes the details. Any other key closes them and then acts on the task, so a click followed by `w` still works it. A press outside the details closes them too.

### Agent tabs

A task with an agent has a column of tabs on the left of its details. The first tab is **details**. Each tab after it is one agent. A tab is named by the agent's action and kind, such as `review · claude`, and by the agent's name when it has neither. It shows the agent's state as **working**, **asking**, **idle**, **ended** or **gone**, and as **running** when an agent in a built-in terminal has not reported one. The details keep the same size on every tab.

What an agent's tab shows depends on where the agent runs.

| The agent runs in   | Its tab shows                                                                    |
| ------------------- | -------------------------------------------------------------------------------- |
| a built-in terminal | the terminal, which takes the keyboard                                           |
| herdr, tmux or Orca | one button, such as **Open in herdr**, which brings the agent to the front there |

The tab of an agent that is **gone** shows no terminal. When the agent left a session, the tab lists the multiplexers and a **Resume in** button. The multiplexer new agents open in is picked first. Pick another to bring the agent back there.

A right click on an agent's tab opens a menu for that agent, and so does the **⋯** that takes the place of the tab's dot while the pointer is over the tab.

| Item                      | Does                                                                      |
| ------------------------- | ------------------------------------------------------------------------- |
| **end terminal**          | ends the program in a built-in terminal and forgets the terminal          |
| **open in herdr**         | brings an agent in another multiplexer to the front there                 |
| **resume in builtin**     | reopens a gone agent in its session, in the multiplexer picked on its tab |
| **detach from this task** | takes the agent off the task and leaves its terminal open                 |
| **add agent…**            | opens the form that starts one more agent on the task                     |

**+ new agent** under the tabs opens the same form. Pick the kind of agent, give it a role, and say what it should do.

On a terminal tab, every key typed without `cmd` goes to the terminal's program, except `esc`. Three `cmd` keys go to it too, as they do in a Mac terminal. `cmd-backspace` deletes to the start of the line, and `cmd-left` and `cmd-right` go to the line's ends. `esc` closes the details on every tab and the program does not hear it. `shift-esc` sends the program its escape.

| Key                             | Does                                           |
| ------------------------------- | ---------------------------------------------- |
| `cmd-shift-]` and `cmd-shift-[` | go to the next or the previous tab             |
| `cmd-1` to `cmd-9`              | pick a tab. `cmd-1` is the details             |
| `cmd-j`                         | close the details when a terminal tab is shown |
| `cmd-v`                         | paste                                          |
| `cmd-c`                         | copy what a drag selected                      |

The keys that change tabs work on the details tab too, and stepping past the last tab wraps round to the first. **hide** at the end of the column closes the details. The wheel scrolls back through 10,000 lines. A terminal whose program ended keeps its last screen, and its tab shows **✕** to forget it.

`f` on a card, the card's **focus** button and the menu's **focus agent** open the details on the tab of the agent that needs you, when that agent is in a built-in terminal. An agent in another multiplexer comes to the front there. `cmd-j` and the **terminals** chip in the footer open the built-in terminal that most needs a look on the whole board. Both pick an asking agent first, then an idle one, then a working one. The chip counts the terminals and the agents that are asking.

## The card menu

Right-click a card for its menu. Arrow keys and `enter` work inside it. An item appears only when it applies.

![The menu of a card in to start](../docs-site/public/pictures/card-menu.jpg)

| Item                                          | Shown when                                                    | Does                                                                                                              |
| --------------------------------------------- | ------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------- |
| open PR `#N`, open issue `#N`, open ticket    | the ref has a link (up to three of each)                      | opens it in the browser                                                                                           |
| mark `#N` ready for review                    | a draft of yours                                              | marks it ready on GitHub, after a second press on the card                                                        |
| close `#N`…                                   | the issue of a not-reproducible task                          | closes the issue, after you edit the comment                                                                      |
| merge `#N`                                    | the PR is ready to merge                                      | squash-merges it                                                                                                  |
| approve CI on `#N`                            | workflow runs are held                                        | approves the held runs, after a second press on the card                                                          |
| details                                       | always                                                        | opens the details                                                                                                 |
| refetch                                       | always                                                        | brings this one task up to date from every provider                                                               |
| focus agent                                   | its agent is alive                                            | goes to the agent that needs you                                                                                  |
| resume agent                                  | its agent is gone                                             | reopens the agent in the session it had                                                                           |
| work it, fix CI, address feedback, look at PR | the card is in **to start**, **your move** or **with others** | starts the job the label names, or sends it to the live agent                                                     |
| launch agent…, message agent…                 | agents can be opened                                          | asks what to say, then starts an agent on it or tells the task's agent                                            |
| replace agent…                                | the task has an agent                                         | asks what to say, then starts a new agent and leaves the old one running                                          |
| add agent…                                    | the task has a live agent                                     | asks which agent to start, what it is for and what to say, then starts it in a tab of its own beside the live one |
| detach agent                                  | the task has an agent                                         | the task lets its agent go, and the agent's terminal stays open                                                   |
| rebase                                        | an open PR whose branch takes a push                          | sends a rebase to an agent                                                                                        |
| review PR, review PR again                    | any open PR, yours included                                   | starts a review of the PR                                                                                         |
| review and fix until it passes                | the task has an open PR you can push to                       | starts a review loop                                                                                              |
| review again                                  | a review loop's reviewer stopped without a verdict            | starts the loop again from its first review                                                                       |
| stop review loop                              | a review loop is on                                           | stops the loop                                                                                                    |
| address feedback                              | comments are waiting                                          | sends the waiting comments to an agent                                                                            |
| dismiss feedback                              | comments are waiting                                          | sets the waiting comments aside                                                                                   |
| hand to the community                         | the card is in **your move**, **in review** or **to start**   | holds the task                                                                                                    |
| take back                                     | the task is held                                              | releases the hold                                                                                                 |
| rename…                                       | always                                                        | edits the task's name, in the header when its details are open. Emptied, it takes its issue's or PR's title again |
| copy task id, copy link                       | always, and when a ref has a link                             | copies to the clipboard                                                                                           |
| mark done, mark dismissed, mark triaged       | the task does not already have that status                    | sets the status. A finished task you put back stays in **your move** until you finish it again                    |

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
| `b`        | rebase                                                |
| `f`        | focus agent                                           |
| `cmd-j`    | open the terminal of the agent that most needs a look |
| `cmd-k`    | open the command palette                              |
| `c`        | copy the task id                                      |
| `/`        | search by text. `esc` clears                          |
| `F`        | open the filter menu                                  |
| `a`        | show only tasks with a PR you wrote                   |
| `g`        | sweep every provider now                              |
| `r`        | reload from disk                                      |
| `d`        | show what is done                                     |
| `t`        | switch to another theme                               |
| `m`        | sound and music on or off                             |
| `i`        | the inbox in place of the columns, or back            |
| `v`        | backdrop on or off                                    |
| `o`        | cycle the order                                       |
| `s`        | draft a Slack message asking for review of your PRs   |
| `R`        | review a pull request from its link                   |
| `n`        | start a new task                                      |
| `?`        | show the keys                                         |
| `esc`      | close whatever is open, a terminal tab too            |

The command palette is a box you type in to find something to do. Press `cmd-k` or choose **Board > Command Palette…** to open it. It lists the actions of the task at hand first, then what the menu bar offers, then tasks whose title or id has the words you typed. The task at hand is the one whose details are open, or the open thread in the inbox, or the selected card. Type to narrow the list, with the words in any order. The arrows or `tab` move through it, `enter` runs the row, and `esc` or `cmd-k` closes the box. Choosing a task opens its details, or its thread when the inbox is open. A task that was merged into another opens the task that took it, and its row says which.

Paste a link or an id into the palette and its rows are about that thing. It takes a GitHub issue or pull request link, a Linear ticket link, an id such as `owner/repo#12` or `NXC-12`, and whatever a plugin says is one of its own. When a task on the board holds it, the rows open that task and offer its actions. When none does, **work it** makes a task and starts an agent on it, **review it** queues a review of a pull request, and **track it as a task** makes the task and opens its details. A link also has **open it in the browser**. With agents off, only the last two are offered. While you write a Slack draft, `cmd-k` adds a link there and does not open the palette.

The menu bar adds the standard macOS keys.

| Key           | Does              |
| ------------- | ----------------- |
| `cmd-,`       | open the settings |
| `cmd-n`       | start a new task  |
| `cmd-f`       | search            |
| `cmd-r`       | reload            |
| `shift-cmd-r` | sweep             |
| `cmd-w`       | close the window  |
| `cmd-m`       | minimize          |
| `cmd-h`       | hide              |
| `cmd-q`       | quit              |

The same commands are in the **Board**, **Task** and **View** menus. **Board > Agents Run In** chooses the multiplexer, and **View > Theme** pins a theme.

## The terminal pane

A built-in terminal that no task owns has no details to be a tab of. A shell opened with **+ shell** is one. The pane floats over the board and lists only these terminals.

The footer shows a **shells** chip while there is such a terminal, and the chip opens the pane. `cmd-j` and the **terminals** chip open the pane when no task has an agent in a built-in terminal. A press outside the pane hides it.

Tabs along the top of the pane name each terminal and its state. **+ shell** opens a login shell in a new tab. A terminal whose program ended keeps its last screen, and its tab shows **✕** to forget it.

| Key                | Does                          |
| ------------------ | ----------------------------- |
| `cmd-j` or `esc`   | hide the pane                 |
| `shift-esc`        | send the program its escape   |
| `cmd-t`            | open a login shell            |
| `cmd-1` to `cmd-9` | pick a tab                    |
| `cmd-v`            | paste                         |
| `cmd-c`            | copy what a drag selected     |
| `cmd-enter`        | make the pane fill the window |

The **widen** button does the same as `cmd-enter`. The wheel scrolls back through 10,000 lines.

The daemon owns every built-in terminal, so closing the board ends no agent. [Agents](./agents.md#the-built-in-terminals) covers the terminals.

## The inbox

The inbox shows every task as a thread of messages, in place of the columns. Press `i`, the **✉ inbox** button in the header, or **View > Show Inbox** to open it, and the same again to go back to the board. The button carries a count of the threads that want a look.

![The inbox, with the list of tasks on the left and an agent's note in the open thread](../docs-site/public/pictures/inbox.jpg)

The list on the left is ordered by what waits on you:

1. A task whose agent asked a question.
2. A task with a draft to read.
3. A task in **your move**. Its row says why.
4. A task with a message you have not read. Its title is bold and has a dot.
5. A task in **your move** that is only a reminder, marked **reminder**. A draft PR with green CI is one, because nothing is stuck until you mark it ready.
6. Everything else, by lane. **ready to merge** comes first, then **in motion**, **in review** and the rest.

The count on the **✉ inbox** button is of the first four. A task in your column that the board is about to send to an agent, as between two rounds of a review loop, counts as in progress here and raises no notification.

Within each of these the newest comes first. Done tasks are listed last, and only while the done drawer is open. The search box and the filters apply to the list as they do to the columns.

The thread on the right is the task's record read as a conversation, oldest first.

| Message                               | From                                                                                                             |
| ------------------------------------- | ---------------------------------------------------------------------------------------------------------------- |
| `✻ Claude`, `◎ Codex`                 | the answer an agent ended a turn with, read from its session. A session you named shows as `✻ Claude · the name` |
| `agent's note`                        | a note the task's agent wrote with `skbd note`                                                                   |
| `agent on <task>`                     | a message another task's agent sent with `skbd tell`                                                             |
| `you`                                 | a message you sent from the inbox or typed to the agent in its terminal, drawn on the right                      |
| `the agent asked`                     | a question from `skbd ask-user`, with your answer                                                                |
| `the agent showed a draft`            | a draft from `skbd preview`, with your verdict                                                                   |
| `<name> reviewed`, `<name> commented` | a review or comment on the task's PR, issue or ticket that nobody has dealt with yet. **open ↗** goes to it      |
| `record`                              | what the task was opened with, or a section with no date                                                         |

Messages in a row from one sender are named once and run down one bar in the sender's colour. Each has how long ago it was written beside it, and hovering that shows the date and time.

What you typed and what the agent answered come from the agent's own session file, for Claude and for Codex. The inbox reads the sessions on the task's record when a thread opens, the session running in each agent's terminal, and every session that began with a brief for the task, so a reviewer that has left the task is still heard. It keeps what it read in `<store>/said/<task>.json`, so the conversation stays after the task moves to a new session. The briefs and messages Skeinboard types to an agent itself are left out. A message longer than 4,000 characters is cut there.

Message text is drawn as the markdown it is, with headings, lists, code blocks, tables, bold, inline code and links.

Between the messages, a quiet line marks each thing that happened to the task. Examples are `CI failed on owner/repo#12`, `CI passed`, `received review feedback`, `new commits`, `changes requested`, `approved`, `merged` and `the agent stopped to ask`. A line with **↗** opens the PR or issue when pressed. The store records these as it writes each task, in `<store>/timeline/<task>.jsonl`, so a thread has them from the day this was installed and not before.

While a task's agent is at work, its row in the list has a spinner, and the thread says what the agent is on under its messages, as in `✻ Claude is running Bash`. The words are `is thinking`, `is typing`, `is running <tool>`, `is waiting on a command` and `is waiting on background work`, which is an agent whose own turn has ended while its subagents run. The last is for an agent that ended its turn with a background command still out, which otherwise reads as idle. A task with several agents at work has a line for each, with its job, as in `◎ Codex (review) is running shell`. The inbox reads this from the end of the agent's session every two seconds, for Claude and for Codex.

While review comments wait on a task, the thread has two buttons under its messages. A button you press shows dots until its work is sent, and once an agent has the feedback the buttons give way to a line that says so. **address feedback** starts an agent on what the reviewers said, and **dismiss feedback** sets the comments aside. Both do what the same items in the task's menu do.

While you scroll the list or a thread, a handle on its right edge shows where you are in it, and it fades out when you stop. Scrolling past either end pulls the list or the thread a little way, and it goes back when you let go. The board's columns do the same.

A table in a message is drawn as a grid. A drag selects text across paragraphs, table cells and messages, and cmd-c copies it. The thread of somebody else's open PR opens with a line saying a review is requested, from the PR's author.

Under the thread's title is where the task stands now, which is why it sits where it does in the list. Under the messages are the form for a question its agent is waiting on, and a button for a draft it put up. The box at the bottom sends a message to the task's lead agent. When a task has more than one agent in a terminal, a row of chips above the box names them, and the one you pick gets the message. It is typed into the agent's terminal exactly as you wrote it, with nothing added, as if you had typed it there. Otherwise the agent is resumed, or a new one starts, to read it.

| Key                                            | Does                                                                       |
| ---------------------------------------------- | -------------------------------------------------------------------------- |
| `j` / `k` or the arrows                        | open the next or the previous thread                                       |
| `r`                                            | start a message in the box. `cmd-enter` sends it, and `esc` leaves the box |
| `enter`, `w`, `f`, `d` and the other task keys | act on the open thread's task, as on the board                             |
| `i` or `esc`                                   | go back to the board                                                       |

When the task has an open PR, the thread's title bar has a GitHub button to the left of **details** that opens the PR in the browser. With more than one open PR it opens the first.

Opening a thread counts its messages as read. What you have read is kept between launches.

## The header

The header has the **+ new task** and **review PRs** buttons, the search box, the **filter** button, the order button, **scan** and **?**. The **scan** button's tooltip says when the last sweep ran and what it read.

While an agent waits on an answer from you, the header shows **? 1 question**. [Agents](./agents.md#an-agent-asks-you-a-question) covers the form it opens.

While an agent waits on your read of a draft, the header shows **✎ 1 draft to read**. [Agents](./agents.md#an-agent-shows-you-a-draft) covers the window it opens. The draft takes the right half of the window and its task keeps the left, so you can read what the agent said beside what it wrote. With the inbox open, the left half is the task's thread. Otherwise it is the terminal of the agent that wrote the draft, as a tab of the task's details, or the details themselves when no terminal runs. A draft from no task on the board has a window of its own. A new draft opens by itself when its task is open, or when the board is showing with nothing open over it. With another task or a form open it waits in the header. Escape puts a draft away. Closing the task puts it away too. Press either half to type there. Drag the seam between the two to give either more room.

Six things appear in the header only when they apply.

- **● N blocked** pulses when an agent has stopped to ask. Click it to go to that agent.
- **↻ relaunch** appears when the app has been rebuilt while it runs. Click it to restart the board in the newer build.
- **rebase N** appears when N of your PRs need a rebase. It copies a request that names them, for you to paste to an agent.
- **ask for review N** appears when N of your PRs are in review. It opens the Slack draft, as `s` does.
- **⚠ no Linear** shows when sweeps run without a Linear token.
- **notifications are off** shows when notifications are on in the board and macOS refuses to show them. Click it to open the board's row in System Settings > Notifications. Relaunch the board after you allow them.

## The footer

The footer runs along the bottom of the window.

| Item                    | Shows                                                    | A click                                      |
| ----------------------- | -------------------------------------------------------- | -------------------------------------------- |
| **done N**              | how many tasks are finished                              | opens or closes the done drawer, as `d` does |
| `github 87%`            | what is left of GitHub's hourly allowance                | nothing. The tooltip has the detail          |
| `claude 87%` and others | what is left of each coding plan                         | nothing. The tooltip has the detail          |
| **agents · builtin**    | where new agents run, with `· auto` when nothing is kept | switches to the next multiplexer             |
| **terminals**           | how many built-in terminals are open, and how many ask   | opens the terminal that most needs a look    |
| **shells · N**          | the terminals no task owns, while there are any          | opens the terminal pane                      |
| the theme's name        | the theme in use, with `· random` when none is kept      | opens the theme picker                       |

The **agents** label turns red when its multiplexer is not reachable. A row in the done drawer opens that task's details. A failed action shows in a bar above the footer, with **details**, **copy** and **dismiss**.

## New task

**+ new task** (`n`, `cmd-n`, or **Board > New Task…**) starts a task with no issue, ticket or PR behind it.

1. Type what the agent should do. The first line becomes the task's title.
2. Pick the repos the agent needs a worktree in. The list holds the repos with a checkout on this machine, and your default repo starts picked. With no repo picked, the agent starts in your home folder.
3. Press `cmd-enter` to start, or `esc` to cancel.

[Worktrees](./worktrees.md#start-a-task-with-no-issue-behind-it) covers the task, the branch and the worktrees it makes.

## Settings

**Skeinboard > Settings…** (`cmd-,`) opens a window over `~/.skeinboard/config.json`. A sidebar lists six sections.

| Section | Holds                                                                    |
| ------- | ------------------------------------------------------------------------ |
| Sweeps  | how often a sweep runs, and whose feedback it leaves out                 |
| Repos   | where repos are checked out and where worktrees are made                 |
| Agents  | which agent does the work, where its tab opens and how far it goes alone |
| Board   | where the board keeps its own files                                      |
| Plugins | each plugin with what it may reach, its switch and its own settings      |
| Prompts | your own instructions, added to the briefs agents are sent               |

Each setting shows its value, where the value came from and what it is for. Press a setting to type a new value, and press `enter` to save. An empty value takes the setting out of the file. A true-or-false setting flips on a press. **reset** drops a setting the file holds.

The Plugins section lists every provider and agent the board has. Press one to see what it may reach and to change its settings, such as the org a GitHub sweep covers. Its switch turns it off without removing it. [Plugins](plugins.md#in-the-board) covers installing one there.

A value of the wrong kind is refused and nothing is written. Changes to `store`, `ui.scan` and `ui.rescan` take effect the next time the board opens.

In **Prompts**, pick a repo or every repo, press a brief, write its instructions and save with `cmd-enter`. See [Prompts](./prompts.md). Every setting is listed in [Settings](./settings.md).

## From the command line

The board opens from a terminal, and `skbd board` prints the same lanes without the app.

### Opening the board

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

### The board in a terminal

`skbd board` prints the same lanes as text.

```bash
skbd board
skbd board --all     # include done tasks
skbd board --json    # the lanes as JSON
```

The headings are the app's column names in capitals, with two more for the lanes that are not columns.

| Heading            | Lane        |
| ------------------ | ----------- |
| READY TO MERGE     | `ready`     |
| YOUR MOVE          | `mine`      |
| IN MOTION          | `active`    |
| IN REVIEW          | `review`    |
| WITH OTHERS        | `community` |
| TO START           | `todo`      |
| DONE               | `done`      |
| UNREADABLE RECORDS | `broken`    |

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

`--lane` takes `todo`, `community`, `active`, `mine`, `review`, `ready`, `done` or `broken`. The [CLI reference](./cli-reference.md) lists the commands that act on what these print.
