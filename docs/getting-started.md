# Getting started

This page takes one task from an open issue to a merged pull request. [Install](./install.md) Skeinboard first. The pictures follow a sample task, issue 412 of a made-up `acme/api` repo.

## 1. Open the board

```bash
skbd
```

The board reads your assigned issues and your pull requests from GitHub, and a card appears for each job. It reads them again every five minutes. To read them now, press `g` or the **scan** button.

## 2. Read the columns

A card's column says who the task is waiting on.

| Column         | Who it waits on                           |
| -------------- | ----------------------------------------- |
| to start       | nobody has started it                     |
| with others    | somebody else's PR is open against it     |
| in motion      | an agent, or CI                           |
| your move      | you                                       |
| in review      | a reviewer                                |
| ready to merge | you, and the only thing left is the merge |

Treat **your move** as your to-do list. You never drag a card, because it moves by itself when its pull request or its agent changes. [The board](./board.md#columns) has the full rules.

![The board with sample tasks in six columns. Issue 412 is the first card in to start.](../docs-site/public/pictures/board.jpg)

## 3. Read a card

A card shows the task's title, with a row for each issue and pull request in it. A pull request's row carries its checks and its review, such as a green check and `approved`. Below the rows, chips show the branch, the last review and what the agent is doing. The rows with a ticket icon in the picture are Linear tickets, which you see only if you [connect Linear](./linear.md).

Click a card to open its details. Right-click it for its menu. `j` and `k` move between cards, and `?` lists every key.

## 4. Put an agent on it

Press `w` on the card, or press its **start work** button. A dialog asks which repos the work needs, with the issue's own repo already picked, and takes any instructions you want to add. Press `cmd-enter` to start. On Linux and Windows, hold `ctrl` wherever these guides say `cmd`.

Skeinboard makes a git worktree for the issue, then starts Claude Code or Codex in it with a brief written from the issue. The card moves to **in motion**.

Press `f`, or the card's **focus** button, to watch the agent work. `cmd-j` closes the terminal again, and the agent keeps going.

![The task open on its agent tab. The terminal shows the agent writing a failing test and fixing it.](../docs-site/public/pictures/agent-working.jpg)

## 5. Answer the agent when it asks

When the agent needs a decision, the card moves to **your move** and the header shows **1 question**. Press it, pick an answer or type your own, and press **send**.

![The agent's question in a form under its terminal, with two answers to pick from](../docs-site/public/pictures/agent-asks.jpg)

An agent can also stop in its terminal without asking through the board, for example at a permission prompt. The header then shows **1 blocked**, and pressing that takes you to the terminal.

## 6. See it come back with a PR

The agent opens a draft pull request, and the card gains a row for it.

The board then has a second agent review the draft before you do. What the review finds goes back to the first agent to fix, and the review runs again. The card counts the rounds, as in `reviewing 2/5`. The loop ends when a review passes or the rounds run out.

![The task with two agent tabs. The reviewer is working and the agent that wrote the fix is idle.](../docs-site/public/pictures/review-loop.jpg)

When the review and the checks are done, the card comes back to **your move**. [Reviews](./reviews.md) covers the loop and how to change it.

## 7. Review it and send it out

Click the card and read the review's verdict.

![The details of the task, with a passed review, a green draft PR and the mark ready button](../docs-site/public/pictures/review-passed.jpg)

Press **open review** to read the changes. They open in a tab of the board, with the agent's findings on their lines. Press the **+** beside a line to comment on it, and **ask agent** to have the agent answer or fix it.

![Another pull request open in the review pane, with a comment thread under a line of the diff](../docs-site/public/pictures/pane.jpg)

[The review pane](./review-pane.md) covers the rest, such as suggested edits and posting a review on somebody else's pull request.

When you are happy with it, press **mark ready**, then **confirm?**. The board asks twice because this writes to GitHub and notifies your reviewers.

The card moves to **in review**. If a reviewer asks for changes, a check fails or the branch conflicts, it comes back to **your move** with a button that sends the agent to deal with it.

## 8. Merge

Once the pull request is approved and green, the card moves to **ready to merge**. Press **merge**. Skeinboard checks with GitHub one last time, then squash-merges it.

![Issue 412 in the ready to merge column, with its merge button](../docs-site/public/pictures/ready-to-merge.jpg)

The next sweep moves the finished task to the done drawer (`d`), closes its agent and removes its worktree. A worktree with uncommitted work is left alone.

## Next

- [The board](./board.md) explains the columns, the cards and the keys.
- [Agents](./agents.md) covers starting them, talking to them and reading their drafts.
- [Worktrees](./worktrees.md#start-a-task-with-no-issue-behind-it) shows how to start a task that has no issue.
- [Prompts](./prompts.md) adds your own instructions to what an agent is told.
