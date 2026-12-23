# The board

The board is a desktop app for macOS, Linux and Windows. It shows every live task as a card, in columns by who the task is waiting on. Run `skbd` to open it.

![The board with sample tasks in all six columns](../docs-site/public/pictures/board.jpg)

## Columns

| Column         | What it holds                                                 |
| -------------- | ------------------------------------------------------------- |
| to start       | nothing is open against the task yet                          |
| with others    | only somebody else's PR is open, and it is not waiting on you |
| in motion      | an agent is on the task or about to be, or CI is running      |
| your move      | the next step is yours                                        |
| in review      | your PR is open and waiting on a reviewer                     |
| ready to merge | a PR is approved, green and mergeable                         |

**ready to merge** appears only when a card is in it. Finished tasks go to a drawer at the bottom of the window, which `d` opens. A record that Skeinboard cannot read shows in a red banner across the top.

You cannot drag a card. Its column is worked out from the task's PRs, its status and its agent, so it moves when one of those changes. [How Skeinboard works](./overview.md#statuses-and-lanes) explains why.

### What puts a card in a column

A card lands in **your move** for one of these reasons.

- An agent asked you something, failed, or stopped with work it never pushed.
- Your PR has conflicts, is behind its base, failed CI, or has changes requested that nobody has answered.
- Your draft PR is green and can be marked ready.
- A review by an agent found changes needed on your PR, or stopped without a verdict.
- A PR's workflow runs wait for a maintainer to approve them.
- A PR is approved and something other than CI keeps it from merging.
- Every PR of yours merged, and the issue is still open.
- An agent could not reproduce the issue, and the issue is still open.

A working agent comes before any problem on the PR. A card with failed CI stays **in motion** while an agent fixes it.

An approved PR that sits on another open PR waits for the one under it, so it is not **ready to merge** until that one lands. A PR whose feedback an agent is addressing has to wait too.

### What the live agent changes

The board watches each agent and moves the card with it.

| The agent      | The card                                                                        |
| -------------- | ------------------------------------------------------------------------------- |
| is working     | is **in motion**                                                                |
| stopped to ask | is **your move**                                                                |
| goes idle      | goes where its PR puts it, or to **your move** when it has no open or merged PR |
| is gone        | goes where its PR puts it, and says `its agent's tab is gone`                   |

With several agents on a task, one that is working counts first, then one that is asking.

When CI or another person pushes to a PR's branch, the card says `its worktree lacks the newest commits on` that PR. The board tells the task's live agent to fetch them.

### Notifications

You get a desktop notification when a task moves into **your move**, when an agent asks a question, and when an agent shows you a draft. Click the notification to open the task or the draft.

Only the open app sends notifications. They are silent while the board's sound is muted. Turn them off with **View > Turn Notifications Off**.

### Order inside a column

Each column starts in smart order.

| Column                 | Smart order                                                                                                      |
| ---------------------- | ---------------------------------------------------------------------------------------------------------------- |
| your move              | a question, a failed agent, an approved PR, a review or draft that needs you, red CI, conflicts, a branch behind |
| in review, with others | oldest update first, because a quiet PR is the one to nudge                                                      |
| to start               | highest confidence first, then newest                                                                            |
| the rest               | newest first                                                                                                     |

Press `o` or the order button to switch to last update, last commit or priority. The board remembers your choice.

A card whose PR is stacked on another card's PR is indented beneath it. Its `↓ on #N` and `↑ #N` chips jump along the stack.

## The review board

The board has a second set of columns for PRs under review. Press the **reviews** tab to go there, or `p` to go there and back. Somebody else's PR is only there while its review is yours to do. [Reviews](./reviews.md#the-review-board) describes its columns.

## Filters

Press `/` or click the magnifying glass in the header to search. The text is matched against titles, ids, statuses, priorities, projects, labels and linked issues and PRs. `enter` ends typing and `esc` clears the search.

Press `F` or click the funnel in the header for the filter menu.

| Section     | Rows                                              |
| ----------- | ------------------------------------------------- |
| top row     | only tasks with a PR of yours, the same as `a`    |
| GitHub      | each organization, with its repositories under it |
| Linear team | each team, when you use [Linear](./linear.md)     |
| Priority    | each priority, and **no priority**                |
| Project     | each project, and **no project**                  |
| Label       | each label, and **no label**                      |

A section shows only when one of your tasks has something in it. [Plugins](./plugins.md) can add sections of their own.

Every row starts on. Turning rows off hides the tasks that have nothing else on in that section. A task with no row in a section is not hidden by it, so turning off a repository leaves tasks with no GitHub link alone.

| Action                                  | Does                                                  |
| --------------------------------------- | ----------------------------------------------------- |
| click, `enter` or `space`               | turns a row off or on                                 |
| **only**, or `option` with any of those | leaves that row on and turns off the rest of its kind |
| **all**, **none**                       | turns a whole section on or off                       |
| **clear all**                           | turns everything back on                              |
| `j` `k` or the arrows                   | moves through the rows                                |
| `esc`, `F` or a click outside           | closes the menu and keeps what you chose              |

The button says how much is hidden, such as `filter · my PRs · 3 off`, and a column that hides cards counts them as `3/5`. The board keeps your filters between launches.

## Cards

A card shows its title, its priority, project and labels, the reasons it needs attention, and a row for each issue, ticket and PR. Click a row to open its page.

The clock in the corner is the time since the last update. In **in motion** it is how long the agent has run. It changes color in **in review** after five days. Cards in **to start** have no clock.

### PR rows

| Marker                | Meaning                                                                          |
| --------------------- | -------------------------------------------------------------------------------- |
| a green check         | checks passed                                                                    |
| a turning arc         | checks still running                                                             |
| `CI failed`           | a check failed                                                                   |
| `CI held`             | workflow runs wait for a maintainer's approval                                   |
| `draft`               | not ready for review                                                             |
| `approved`            | approved                                                                         |
| `changes`             | changes requested                                                                |
| `re-review`           | changes were requested, and the author has since pushed or resolved every thread |
| `conflicts`, `behind` | the branch conflicts with its base, or is behind it                              |
| `merged`, `closed`    | no longer open                                                                   |
| `read-only`           | a fork branch you cannot push to                                                 |

### Chips

Hover a chip for the detail behind it.

| Chip                                 | Meaning                                                                  |
| ------------------------------------ | ------------------------------------------------------------------------ |
| `agent is asking`                    | an agent stopped at a question or a permission prompt                    |
| `waiting on you`                     | the task needs you for another reason                                    |
| `agent failed`                       | the agent reported that it could not finish                              |
| `high`, `medium`, `low`              | how likely an agent is to land it, in **to start**                       |
| `review passed`, `changes needed`    | the last review's verdict. `pushed since` means it is out of date        |
| `review next`                        | a review starts when the agent finishes                                  |
| `reviewing 2/5`, `fixing review 2/5` | the review loop is on round 2 of up to 5                                 |
| `review gave no verdict`             | the reviewer stopped early. Pick **review > review again** from the menu |
| `review could not finish`            | the reviewing agent failed                                               |
| `review queued 2/4`                  | the review is second of four in line                                     |
| `review queued`                      | a job is queued for the task                                             |
| the branch name                      | the task's branch                                                        |
| `working`, `blocked`, `idle`, `gone` | the state of each agent on the task                                      |
| `session`                            | opens the agent's session link                                           |

[Reviews](./reviews.md) covers verdicts and the review loop. [Agents](./agents.md#agent-states) covers agent states.

### Buttons

A card carries only the buttons that apply to it.

| Button                                                           | Shown when                                   | Does                                             |
| ---------------------------------------------------------------- | -------------------------------------------- | ------------------------------------------------ |
| **start work**, **fix CI**, **address feedback**, **look at PR** | the card is in **to start** or **your move** | gives the job to the task's agent, or starts one |
| **address feedback**                                             | comments are waiting                         | sends the comments to an agent                   |
| **rebase**                                                       | a PR conflicts or is behind                  | sends a rebase to an agent                       |
| **review PR**, **review again**                                  | somebody else's PR is open                   | queues a review of it                            |
| **cancel review**                                                | a review is queued                           | takes it out of the queue                        |
| **focus**                                                        | the task's agent is alive                    | takes you to the agent                           |
| **resume agent**                                                 | the agent's tab is gone                      | reopens the agent in its session                 |
| **mark ready**                                                   | your PR is a draft                           | marks it ready for review on GitHub              |
| **approve CI**                                                   | workflow runs are held                       | approves the runs                                |
| **merge**                                                        | a PR is ready to merge                       | squash-merges it                                 |
| **close issue**                                                  | the issue could not be reproduced            | shows a comment to edit, then closes the issue   |
| **failed**                                                       | the last action on the task failed           | opens the details, with the error at the top     |

**mark ready** and **approve CI** ask you to **confirm?** with a second press. **merge** does not, so one press merges the PR.

## Details

Click a card to open its details. They show every reason in full, the task's facts, its issues and PRs, the comments waiting on it and the notes on its record.

| Where        | What you can do                                                     |
| ------------ | ------------------------------------------------------------------- |
| the title    | click it to rename the task                                         |
| task         | **copy** the id                                                     |
| status       | press it, then pick **done**, **dismissed** or **triaged**          |
| agents       | **focus**, **resume**, and **launch…** or **message…**              |
| waiting on   | **hand to the community**, or **take back**                         |
| a linked ref | open its page, or **copy link**                                     |
| FEEDBACK     | read each waiting comment, or **dismiss feedback**                  |
| the foot     | **refetch**, **rebase**, **review PR** and the card's other buttons |

Press `esc` or click outside to close them. The card's keys work from here too, so you can click a card and press `w`.

### Agent tabs

A task with an agent has a column of tabs on the left of its details, one for each agent. The tab of an agent in a built-in terminal is the terminal itself. An agent in herdr, tmux or Orca has a button that takes you to it there.

An agent that is **gone** has a **resume in** button, with the multiplexers to choose from beside it.

Right-click a tab for its menu, or press the **…** button that shows when you point at it.

| Item                      | Does                                               |
| ------------------------- | -------------------------------------------------- |
| **end terminal**          | ends the program in a built-in terminal            |
| **open in herdr**         | takes you to an agent in another multiplexer       |
| **resume in builtin**     | reopens a gone agent in its session                |
| **detach from this task** | takes the agent off the task and leaves it running |
| **add agent…**            | starts one more agent on the task                  |

**+ add agent** under the tabs does the same as the last item. Pick the kind of agent, give it a role, and say what it should do.

On a terminal tab your typing goes to the program, except for these keys. On Linux and Windows, `cmd-j` is `ctrl-shift-j` here, and paste and copy take `shift` too.

| Key                             | Does                               |
| ------------------------------- | ---------------------------------- |
| `cmd-shift-]` and `cmd-shift-[` | go to the next or the previous tab |
| `cmd-1` to `cmd-9`              | pick a tab. `cmd-1` is the details |
| `esc` or `cmd-j`                | close the details                  |
| `shift-esc`                     | send `esc` to the program          |
| `cmd-v`                         | paste                              |
| `cmd-c`                         | copy what you selected             |

Closing the details, or the whole board, leaves the agent running. Press `f` on a card to go to its agent, or `cmd-j` anywhere on the board to go to the agent that most needs you.

## The card menu

Right-click a card for its menu. An item appears only when it applies.

![The menu of a card in to start](../docs-site/public/pictures/card-menu.jpg)

| Item                                             | Does                                                                            |
| ------------------------------------------------ | ------------------------------------------------------------------------------- |
| open PR, open issue, open ticket                 | opens it in the browser                                                         |
| details                                          | opens the details                                                               |
| mark `#N` ready for review                       | marks your draft ready, after a second press on the card                        |
| close `#N`…                                      | closes an issue that could not be reproduced, after you edit the comment        |
| merge `#N`                                       | squash-merges a PR that is ready                                                |
| approve CI on `#N`                               | approves the held runs, after a second press on the card                        |
| focus agent                                      | goes to the agent that needs you                                                |
| resume agent                                     | reopens a gone agent in its session                                             |
| start work, fix CI, address feedback, look at PR | gives the job to the task's agent, or starts one                                |
| rebase                                           | sends a rebase to an agent                                                      |
| refetch                                          | brings this one task up to date                                                 |
| hand to the community                            | moves the card to **with others** until somebody pushes to its PR               |
| take back                                        | ends that hold                                                                  |
| rename…                                          | changes the task's name. Leave it empty to go back to the issue's or PR's title |

The other items are in menus of their own. Point at one, or press the right arrow, to open it. With one item to offer, a menu gives way to that item. A task with several other links keeps them under **open**.

| Menu    | Item                           | Does                                                                                                |
| ------- | ------------------------------ | --------------------------------------------------------------------------------------------------- |
| agent   | launch…, message…              | asks what to say, then starts an agent or tells the one there                                       |
|         | replace…                       | starts a new agent on what you type, and leaves the old one running                                 |
|         | add…                           | starts another agent beside the live one                                                            |
|         | detach                         | takes the agent off the task and leaves it running                                                  |
| review  | open review                    | opens the [review pane](./review-pane.md)                                                           |
|         | review PR, review PR again     | queues a review, of your own PR too                                                                 |
|         | review and fix until it passes | starts a [review loop](./reviews.md)                                                                |
|         | review again                   | restarts a loop whose reviewer gave no verdict                                                      |
|         | turn on auto review            | [reviews the PR again](./reviews.md#auto-review) when it is pushed after a review requested changes |
|         | stop review loop               | stops the loop                                                                                      |
|         | dismiss feedback               | sets the waiting comments aside                                                                     |
| copy    | task id, link                  | copies to the clipboard                                                                             |
| mark as | done, dismissed, triaged       | sets the status                                                                                     |

A finished task that you mark **triaged** stays in **your move** until you finish it again.

## Act on several cards

Hold `cmd` and click a card to choose it, or press `x` on the selected card. On Linux and Windows, hold `ctrl`. The same again lets go of it. A click without the key still opens a card's details.

While any card is chosen, a bar above the footer counts them and has a button for each thing all of them can do.

| Button                                        | Does                                                                                                                                                                             |
| --------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **merge `N` issues and work on them**, or `w` | opens the **start work** dialog for the first card you chose, with the others as [related tasks](./agents.md#work-several-tasks-in-one-pr). One agent settles them all in one PR |
| **rebase**, or `b`                            | sends a rebase for each                                                                                                                                                          |
| **refetch**, **mark done** and the others     | do what they do in the card menu, for each                                                                                                                                       |

The merge button shows when nobody has started any of them. `esc` clears the choice, and so does pressing one of the buttons.

## Keyboard

Press `?`, or choose **Help > Keyboard Shortcuts**, for this list in the app.

These guides write shortcuts as a Mac has them. On Linux and Windows, hold `ctrl` where a guide says `cmd`. Inside a terminal, hold `ctrl` and `shift`, because plain `ctrl` belongs to the program running there. `ctrl-shift-c` copies and `ctrl-c` interrupts, for example.

| Key                | Does                                                  |
| ------------------ | ----------------------------------------------------- |
| `j` `k`            | move down and up the column. The arrow keys also work |
| `h` `l`            | move between columns                                  |
| `1` to `6`         | jump to a column                                      |
| `enter`            | open the PR, or the issue when there is none          |
| `w`                | start work                                            |
| `b`                | rebase                                                |
| `f`                | focus agent                                           |
| `cmd-j`            | go to the agent that most needs you                   |
| `cmd-k`            | open the command palette                              |
| `c`                | copy the task id                                      |
| `x`                | [choose the card](#act-on-several-cards), or let go   |
| `/`                | search                                                |
| `F`                | open the filter menu                                  |
| `a`                | show only tasks with a PR of yours                    |
| `g`                | [sweep](./scan.md) now                                |
| `r`                | reload from disk                                      |
| `d`                | show done tasks                                       |
| `t`                | switch to another theme                               |
| `m`                | sound and music on or off                             |
| `i`                | open the [inbox](./inbox.md), or go back              |
| `p`                | open the review board, or go back                     |
| `cmd-1` to `cmd-9` | go to a [tab of the header](#the-header) by its place |
| `v`                | backdrop on or off                                    |
| `o`                | change the order                                      |
| `s`                | draft a Slack message asking for review of your PRs   |
| `R`                | review a pull request from its link                   |
| `n`                | start a new task                                      |
| `?`                | show the keys                                         |
| `esc`              | close whatever is open                                |

The menus have keys of their own. macOS shows the menus in its menu bar, and on Linux and Windows they are along the top of the window.

| Key           | Does                                          |
| ------------- | --------------------------------------------- |
| `cmd-,`       | open the settings                             |
| `cmd-n`       | start a new task                              |
| `cmd-f`       | search                                        |
| `cmd-r`       | reload                                        |
| `shift-cmd-r` | sweep                                         |
| `cmd-w`       | close the review in front, or else the window |
| `cmd-q`       | quit                                          |
| `cmd-m`       | minimize, on macOS                            |
| `cmd-h`       | hide, on macOS                                |

### Where the board opens

The board opens where you left it, after a relaunch or a quit. The view or review that was in front is in front again, with the task details or inbox thread that was open. A review returns to its file, its line and what you had typed.

### The command palette

Press `cmd-k` and type what you want to do. The palette lists the actions of the selected card, then what the menus offer, then tasks whose title or id matches. `enter` runs a row.

Paste a link to an issue or PR, or an id such as `owner/repo#12`, to act on that. When a task holds it, you get that task's actions. When none does, choose from these.

- **start work** makes a task and starts an agent on it.
- **review** queues a review of the pull request.
- **track as a task** makes the task and starts nothing.
- **open in browser** opens a link.

## The terminal pane

Shells that belong to no task open in a pane that floats over the board. A chip in the footer, such as `2 shells`, opens the pane while there are any. With no agent in a built-in terminal, `cmd-j` opens it too, and **shell** in the pane starts a login shell.

| Key                | Does                          |
| ------------------ | ----------------------------- |
| `cmd-t`            | open a login shell            |
| `cmd-1` to `cmd-9` | pick a tab                    |
| `cmd-enter`        | make the pane fill the window |
| `cmd-j` or `esc`   | hide the pane                 |
| `shift-esc`        | send `esc` to the program     |
| `cmd-v`            | paste                         |
| `cmd-c`            | copy what you selected        |

On Linux and Windows, add `shift` to these while a program has the pane. `ctrl-1` to `ctrl-9` work without it.

A terminal whose program ended keeps its last screen until you press the close button on its tab. [Terminals and multiplexers](./terminals.md#the-built-in-terminals) covers how they run.

## The header

The header starts with tabs for the **board**, the **inbox** and the **reviews**, and one more for each [open review](./review-pane.md). `cmd-1` to `cmd-9` go to a tab by its place, and `shift-cmd-[` and `shift-cmd-]` go to the one beside it.

After the tabs come **+ new task**, **review PRs**, the search and filter icons, the order button and **scan**. The search icon opens into a box, which stays open while it has text. The filter icon is lit while a filter is on. The search, the filter and the order are for cards, so they are away while a review is in front. In a narrow window some buttons are left out to make room for the tabs. Their keys and menu items still work. Hover **scan** to see when the last sweep ran.

Other marks appear only when they apply.

| Mark                      | Means                                                                   | What to do                                                                                                                                     |
| ------------------------- | ----------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------- |
| **N blocked**             | agents have stopped to ask                                              | click to go to the first one                                                                                                                   |
| **1 question**            | an agent waits on [an answer](./agents.md#an-agent-asks-you-a-question) | click to open the form                                                                                                                         |
| **1 draft to read**       | an agent waits on [your read](./agents.md#an-agent-shows-you-a-draft)   | click to open the draft beside its task                                                                                                        |
| **ask for review (N)**    | PRs of yours are in review                                              | click to draft the Slack message, as `s` does                                                                                                  |
| **notifications are off** | the system is not showing the board's notifications                     | click to open the notification settings on macOS or Windows, and relaunch the board after you allow them. On Linux, `board.log` has the reason |
| **relaunch**              | a newer build of the app is ready                                       | click to restart in it                                                                                                                         |
| **no Linear**             | you use [Linear](./linear.md), and the last sweep could not read it     | hover for the reason                                                                                                                           |

## The footer

| Item                         | Shows                                               | What to do                                   |
| ---------------------------- | --------------------------------------------------- | -------------------------------------------- |
| **done N**                   | how many tasks are finished                         | click to open the done drawer, as `d` does   |
| `github 87%`                 | what is left of GitHub's hourly allowance           | hover for the detail                         |
| `claude 87%` and others      | what is left of each coding plan                    | hover for the detail                         |
| the driver's name, `builtin` | where new agents run. Red means it is not reachable | click to switch to the next multiplexer      |
| **terminals**                | open built-in terminals, and how many are asking    | click to go to the agent that most needs you |
| **N shells**                 | terminals that no task owns                         | click to open the terminal pane              |
| the theme's name             | the theme in use                                    | click to choose a theme                      |

An action that fails shows in a bar above the footer until you dismiss it.

## New task

Press `n` or **+ new task** to start a task with no issue or PR behind it.

1. Type what the agent should do. The first line becomes the task's title.
2. Press `tab` to move to the repos, and type to find the ones the agent needs. `enter` picks the highlighted match, and `backspace` in the empty box takes the last pick back. Your default repo starts picked. With none picked, the agent starts in your home folder.
3. Press `cmd-enter` to start, or `esc` to cancel.

[Worktrees](./worktrees.md#start-a-task-with-no-issue-behind-it) covers the branch and the worktrees it makes.

## Settings

Press `cmd-,` to open the settings.

| Section | Holds                                                                    |
| ------- | ------------------------------------------------------------------------ |
| Sweeps  | how often a sweep runs, and whose feedback it leaves out                 |
| Repos   | where repos are checked out and where worktrees are made                 |
| Agents  | which agent does the work, where its tab opens and how far it goes alone |
| Board   | where the board keeps its own files                                      |
| Plugins | each plugin, its switch, its settings and what it may reach              |
| Prompts | your own [instructions for agents](./prompts.md)                         |

Press a setting to change it and `enter` to save. **reset** puts it back to its default. [Settings](./settings.md) lists them all.

## From the command line

### Opening the board

`skbd ui` opens the board and prints each sweep and action as it happens. Ctrl-C closes the board.

```bash
skbd ui [--theme <id>] [--rescan 5m] [--scan] [--no-spawn]
```

| Flag           | Does                                                |
| -------------- | --------------------------------------------------- |
| `--theme <id>` | start on this [theme](./themes.md)                  |
| `--scan`       | sweep as the board opens, whatever the settings say |
| `--no-scan`    | do not sweep as the board opens                     |
| `--rescan 10m` | sweep this often, 60 seconds at least               |
| `--no-rescan`  | sweep only when asked                               |
| `--no-spawn`   | never open agents. Cards queue their jobs instead   |
| `--detach`     | open the board and return                           |

Without flags, the board sweeps as it opens and every five minutes after. The `ui.scan` and `ui.rescan` settings change that.

### The board in a terminal

`skbd board` prints the same columns as text, with every reason a task is where it is. `skbd list` prints tasks without grouping.

```bash
skbd board
skbd board --all          # include done tasks
skbd board --json
skbd list --lane mine     # one column, in smart order
```

`--lane` takes the column's short name.

| Column             | Lane        |
| ------------------ | ----------- |
| to start           | `todo`      |
| with others        | `community` |
| in motion          | `active`    |
| your move          | `mine`      |
| in review          | `review`    |
| ready to merge     | `ready`     |
| done               | `done`      |
| unreadable records | `broken`    |

The [CLI reference](./cli-reference.md) lists every command.
