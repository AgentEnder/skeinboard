# Getting started

This page walks one task from an assigned issue to a merged PR, all from the board. It assumes you finished [Install](./install.md). Agents run in the board's built-in terminals unless you choose herdr, tmux or Orca.

The pictures follow one sample task, issue 412 of a made-up `acme/api` repo.

## 1. Open the board

```bash
skbd
```

The app opens. The terminal stays attached and prints each sweep and action as the board logs it. Ctrl-C closes the board.

The board sweeps as it opens and every five minutes after that. A sweep reads your assigned issues, your PRs and your Linear tickets, and writes one record per task into the store. The **scan** button in the header shows three pulsing dots while a sweep runs, and the cards appear when it ends. The button's tooltip says when the last sweep ran and what it read.

**⚠ no Linear** beside the **scan** button means no Linear token is set. The board still works with GitHub alone. [The sweep](./scan.md) explains what a sweep covers.

Press `g`, or the **scan** button, to sweep again at any time.

## 2. Read the columns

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

![The board with sample tasks in six columns. Issue 412 is the first card in to start.](../docs-site/public/pictures/board.jpg)

## 3. Read a card

Pick a card in **to start** with `j` and `k`, or click it. Clicking opens its details.

A card shows the task's title and one row for each issue, ticket and PR. A PR row carries its CI state (`✕ ci failed`, `✓ ci passed`) and its review or merge state (`✓ approved`, `⚠ conflicts`). Below the rows, chips show the branch, any review verdict and the state of the task's agent. A card also lists the reasons a PR row cannot show, such as `agent is waiting on you`.

Press `enter` to open the PR in a browser, or the issue when the task has no PR. Right-click a card for its menu.

## 4. Put an agent on it

Press `w` on the card, or press its **work it** button.

For an issue with nothing open against it, Skeinboard makes a worktree, writes a brief from the task's refs and opens an agent on that brief in a terminal of its own. The button shows three pulsing dots while the terminal opens, which takes a few seconds.

The card moves to **in motion**. Its agent chip reads `working`.

Press `f` on the card, or its **focus** button, to go to the agent. An agent in a built-in terminal is a tab of the task's details, and the keyboard goes to it. `cmd-j` closes the details again. [Agents](./agents.md) covers the multiplexers, and [Worktrees](./worktrees.md) covers where the worktree goes.

![The task open on its agent tab. The terminal shows the agent writing a failing test and fixing it.](../docs-site/public/pictures/agent-working.jpg)

> [!NOTE]
> With no multiplexer reachable, `w` queues the job and opens no agent. The keyboard help (`?`) says so when that is the case.

## 5. Answer the agent when it asks

An agent that stops to ask a question makes its card **your move**, with the reason `agent is waiting on you`. The header shows a pulsing **● N blocked** button. Click it to land in the terminal that is waiting, answer there, and the card goes back to **in motion**.

An agent can also ask through the board. The question then shows as a form under the agent's terminal, and the header shows **? 1 question**. Pick an answer or type your own, then press **send**.

![The agent's question in a form under its terminal, with two answers to pick from](../docs-site/public/pictures/agent-asks.jpg)

An agent that reads `idle` has stopped, and the board cannot tell whether it finished or is waiting. Look at it.

## 6. See it come back with a PR

When the agent opens a draft PR, it records the PR on the task and sets the status to `pr-open`. The card gains a PR row.

The board then reviews that PR before you do. It starts a review, sends what the review finds back to the task's agent to fix, and reviews again. The card shows a dim `review loop next` chip while the agent is still on the work, then `reviewing 2/5` or `fixing review 2/5` once reviews begin. The loop ends when a review passes or the rounds run out. [Reviews](./reviews.md) covers the loop, the verdicts and the second reviewer.

![The task with two agent tabs. The reviewer is working and the agent that wrote the fix is idle.](../docs-site/public/pictures/review-loop.jpg)

A draft whose checks are still running sits in **in motion**. A draft of yours with green CI is **your move**, because nobody reviews a draft until you mark it ready.

## 7. Review it and send it out

Open the card's details by clicking it. Read the verdict chip and its note, then open the PR with `enter` and read the diff.

![The details of the task, with a passed review, a green draft PR and the mark ready button](../docs-site/public/pictures/review-passed.jpg)

When you are satisfied, press **mark ready** on the card. The button turns into **confirm?** because this writes to GitHub and notifies reviewers. Press it again within six seconds.

The card moves to **in review** and waits on a reviewer. From there it comes back to **your move** when it needs you again. That happens on conflicts, a branch behind its base, red CI or changes requested. The card's **rebase**, **fix CI** and **address feedback** buttons send the matching job to the task's agent.

## 8. Merge

An approved PR with green checks that GitHub reports as mergeable moves its card to **ready to merge**. That column appears only when something is in it.

Press **merge** on the card. Skeinboard asks GitHub again, then squash-merges with the PR's title and body as the commit message.

![Issue 412 in the ready to merge column, with its merge button](../docs-site/public/pictures/ready-to-merge.jpg)

## 9. Clean up

The next sweep sees the merged PR. When nothing open is left on the task, the card leaves the columns and appears in the done drawer (`d`).

A finished task gives back what it held. After each sweep, the board closes the agent terminal of every finished task and removes its worktree. A worktree with uncommitted work is left in place.

## Next

- [The board](./board.md) for every column rule, key and menu action.
- [Agents](./agents.md) for where agents run and how to reach them.
- [Reviews](./reviews.md) for reviewing somebody else's PR.
- [Prompts](./prompts.md) for adding your own instructions to an agent's brief.
- [Themes](./themes.md) for changing how the board looks and sounds.
- [All commands](./cli-reference.md) for what agents and scripts run.
