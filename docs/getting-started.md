# Getting started

This page walks one task from an assigned issue to a merged PR. It assumes you finished [Install](./install.md). Agents run in the board's built-in terminals unless you choose herdr, tmux or Orca.

## 1. Run a sweep

```bash
skbd scan
```

The sweep reads your assigned issues, your PRs and your Linear tickets, and writes one record per task into the store.

```text
github 42 item(s), linear 0 item(s), 17 link edge(s)
correlated into 31 task(s)
  new 31   updated 0   merged 0   files written 31
  ! linear skipped: LINEAR_TOKEN not set, so tickets are missing
```

The last line appears when no Linear token is set. The board still works with GitHub alone. [The sweep](./scan.md) explains the rest of the output.

## 2. Open the board

```bash
skbd
```

A bare `skbd` is the same as `skbd ui`. The app opens, and the terminal stays attached and prints each sweep and action as the board logs it. Ctrl-C closes the board. Use `skbd ui --detach` to get the terminal back.

The board sweeps once as it opens and every five minutes after that.

## 3. Read the columns

Each column answers who a task is waiting on.

| Column         | Who it waits on                           |
| -------------- | ----------------------------------------- |
| to start       | nobody has started it                     |
| with others    | somebody else's PR is open against it     |
| in motion      | an agent, or CI                           |
| your move      | you                                       |
| in review      | a reviewer                                |
| ready to merge | you, and the only thing left is the merge |

**your move** is the only column that is a to-do list. Start there. [The board](./board.md#columns) has the full rules.

## 4. Read a card

Pick a card in **to start** with `j` and `k`, or click it. Clicking opens its details.

A card shows the task's title and one row for each issue, ticket and PR. A PR row carries its CI state (`✕ ci failed`, `✓ ci passed`) and its review or merge state (`✓ approved`, `⚠ conflicts`). Below the rows, chips show the branch, any review verdict and the state of the task's agent. A card also lists the reasons a PR row cannot show, such as `agent is waiting on you`.

Press `enter` to open the PR in a browser, or the issue when the task has no PR.

## 5. Put an agent on it

Press `w` on the card, or press its **work it** button.

For an issue with nothing open against it, Skeinboard makes a worktree, writes a brief from the task's refs and opens an agent on that brief in a tab of its own. The button reads `starting` while the tab opens, which takes a few seconds.

The card moves to **in motion**. Its agent chip reads `working`.

```bash
skbd agents          # every task with an agent, blocked first
skbd focus <id>      # bring that agent to the front
```

Press `f` on a card to do the same jump from the board. [Agents](./agents.md) covers the multiplexers, and [Worktrees](./worktrees.md) covers where the worktree goes.

> [!NOTE]
> With no multiplexer reachable, `w` queues the job instead of opening a tab. The keyboard help (`?`) says so when that is the case.

## 6. Answer the agent when it asks

An agent that stops to ask a question makes its card **your move**, with the reason `agent is waiting on you`. The header shows a pulsing **N blocked** button. Click it to land in the tab that is waiting, answer there, and the card goes back to **in motion**.

An agent that reads `idle` has stopped, and the board cannot tell whether it finished or is waiting. Look at it.

## 7. See it come back with a PR

When the agent opens a draft PR, it records the PR on the task and sets the status to `pr-open`. The card gains a PR row.

The board then reviews that PR before you do. It starts a review, sends what the review finds back to the task's agent to fix, and reviews again. The card shows a chip such as `review loop 2/5` while this runs. The loop ends when a review passes or the rounds run out. [Reviews](./reviews.md) covers the loop, the verdicts and the second reviewer.

A draft whose checks are still running sits in **in motion**. A draft of yours with green CI is **your move**, because nobody reviews a draft until you mark it ready.

## 8. Review it and send it out

Open the card's details by clicking it. Read the verdict chip and its note, then open the PR with `enter` and read the diff.

When you are satisfied, press **mark ready** on the card. The button turns into **confirm?** because this writes to GitHub and notifies reviewers. Press it again within six seconds.

The card moves to **in review** and waits on a reviewer. From there it comes back to **your move** when it needs you again. That happens on conflicts, a branch behind its base, red CI or changes requested. The card's **rebase**, **fix CI** and **address feedback** buttons send the matching job to the task's agent.

## 9. Merge

An approved PR with green checks that GitHub reports as mergeable moves its card to **ready to merge**. That column appears only when something is in it.

Press **merge** on the card. Skeinboard asks GitHub again, then squash-merges with the PR's title and body as the commit message.

```bash
skbd merge <id> --dry-run    # print the commit without merging
```

## 10. Clean up

The next sweep sees the merged PR. When nothing open is left on the task, the card leaves the columns and appears in the done drawer (`d`).

A finished task gives back what it held. After each sweep, the board closes the agent tab of every finished task and removes its worktree. A worktree with uncommitted work is left in place and reported.

```bash
skbd cleanup --dry-run    # list what would be closed and removed
skbd cleanup              # do it now
```

## Next

- [The board](./board.md) for every column rule, key and menu action.
- [Tasks](./tasks.md) for editing a task from the terminal.
- [Reviews](./reviews.md) for reviewing somebody else's PR.
- [Prompts](./prompts.md) for adding your own instructions to an agent's brief.
- [Themes](./themes.md) for changing how the board looks and sounds.
