# Reviews

Skeinboard starts an agent on a pull request, and the agent records what it found as a verdict on the task. A review is a draft for you to read. The reviewing agent posts nothing. You post what you want from it in the [review pane](./review-pane.md).

The review loop repeats that for a PR of your own. The board reviews the PR, sends the findings to the task's agent to fix, and reviews again until a review passes.

## The review board

Press `p`, or the **reviews** tab in the header, to see the tasks whose PRs are under review. The tab counts the ones that are ready for you. `skbd board --review` prints the same columns.

![The review board, with pull requests that are queued, under review by an agent and ready for you](../docs-site/public/pictures/review-board.jpg)

| Column                 | What it holds                                                                                |
| ---------------------- | -------------------------------------------------------------------------------------------- |
| queued for review      | reviews waiting for a place                                                                  |
| in agent review        | an agent is reviewing the PR, or fixing what a review found                                  |
| ready for human review | a verdict is recorded, a review came to nothing, or your draft PR has no agent at work on it |

Somebody else's PR is only on this board while its review is yours to do. When you have posted the review it goes back to the main board. Your own tasks stay on the main board. They are on this one too while their PR is a draft or in the [review loop](#the-review-loop).

**open review** on a card opens the [review pane](./review-pane.md).

## Review somebody's pull request

Press `R`, or the **review PRs** button in the header. **Board > Review PRs…** opens the same box.

1. Paste one GitHub PR link per line. An `owner/repo#N` ref works too. The box starts with any PR links on the clipboard.
2. Press `cmd-enter`, or **review**, to queue them. `esc` cancels.

For each link the board finds the task that holds the PR, or makes one, and queues a review on it. A task you finished or dismissed comes back to the board. A task made from a bare link reads its PR from GitHub first, so the card has a title, an author and a CI state from the start.

A card that already holds somebody else's open PR has a **review PR** button, which puts the review in the queue. It starts at once when a place is free. The card shows `review queued 2/4` while a review waits its turn, with its place among the reviews waiting, and **cancel review** takes it out of the queue.

A review makes no worktree. The agent starts in the worktree that has the PR's branch checked out, and in the repo's main checkout when there is none. [Worktrees](./worktrees.md#a-review-makes-no-worktree) covers the rule.

### Three at a time

The board opens queued reviews itself and keeps up to three working at once. An agent that is blocked or idle does not hold a place. The queue survives a restart of the app. A review that cannot start is taken out of the queue, and the reason is written to the log.

### What the reviewer is told

The brief tells the agent to look for a skill named `review-pr`, either in its list of skills or at `.claude/skills/review-pr/SKILL.md` in the checkout. When the repo has one, the agent runs `/review-pr <link>` and follows it to the end.

When the repo has none, the agent reads the PR through `gh`, judges it against a fixed list of questions, sorts its findings into blocking findings and suggestions, and writes a draft to `<store>/drafts/<task>-review.md`. Either way it then files each finding on its lines with `skbd comment`, which is what the review pane shows. For somebody else's PR it is told not to check the code out, install its dependencies or run anything from it.

You can add your own instructions to this brief for one repo or all of them. See [Prompts](./prompts.md).

## Review your own pull request

Any open PR can be reviewed, yours included. Right-click the card and pick **review PR**, or press **review PR** at the foot of the task's details. Both start the same review. The card itself shows a **review PR** button only when the task holds somebody else's open PR.

When the task's agent is still alive in its terminal, the review brief is sent to that agent. A task whose agent is gone gets a fresh agent, because a review is meant to be a fresh read.

## Verdicts

A review ends when the reviewer records a verdict. `passed` means the reviewer would approve the PR as it stands. `changes-needed` means it has at least one blocking finding.

### On the card

The card shows a chip that reads `review passed` or `changes needed`, with the reviewer's note as its tooltip. The task's details have a **review** row with the same verdict and note.

The verdict is stored with the PR's last commit. When the PR gets a newer commit the chip dims and reads `passed, pushed since` or `changes needed, pushed since`, and the review button reads **review again**.

A reviewer that cannot finish marks the task failed, and the card shows `review could not finish` with the reason as its tooltip.

### How a verdict moves the card

| The PR          | The verdict                                   | Lane                                                                        |
| --------------- | --------------------------------------------- | --------------------------------------------------------------------------- |
| somebody else's | either, for the PR's current commit           | the review board only, until you post your review or it gets a newer commit |
| yours           | `changes-needed`, for the PR's current commit | **your move**, unless a review loop is running on the task                  |
| yours           | `passed`                                      | no change                                                                   |

A verdict on somebody else's PR is yours to deliver, so the task waits in **ready for human review**. Post it from the review pane, or review the PR on GitHub. A `changes-needed` on your own PR leaves **your move** once you push.

Lanes and their rules are described in [The board](./board.md).

## Auto review

A task with auto review on gets a new review each time its PR is pushed after a review requested changes. The request can be a `changes-needed` verdict from the board, or your own **Request changes** on GitHub. A request from another person does not count.

Right-click the card and pick **turn on auto review**, or use the **auto review** row in the details. The card shows an `auto review` chip while it is on. It works on anybody's PR, and you can [turn it on for several cards at once](./board.md#act-on-several-cards).

- A sweep finds the push, so the review starts after the next [sweep](./scan.md), while the board is open.
- Each push is reviewed once. A rebase or a merge from the base branch counts as a push.
- The review waits its turn with the others, [three at a time](#three-at-a-time).
- The reviewer is told that nobody is watching, as it is in the review loop. The review is still yours to post.
- After a `passed` verdict the next push starts nothing, unless your own request for changes still stands on GitHub.
- Auto review waits while the task has a review loop, an agent at work, or the status `needs-input` or `failed`.

A review that cannot start or ends without a verdict puts the card in **your move**, and the next push is tried again. Auto review stays on until you turn it off.

## Green drafts

Your own draft PR with passing CI is your move, because nobody reviews a draft. Press **mark ready** on the card, then **confirm?** within six seconds. The card menu has **mark `#N` ready for review** for each draft of yours, and the details have **mark ready** beside the PR.

Marking a draft ready notifies the PR's reviewers, which is why the button takes two presses.

A green draft stacked on another draft is not your move yet. It waits in **in review** until the PR under it is out of draft, and its card says which PR that is.

## The review loop

In the loop, one agent reviews a PR and the task's own agent fixes what the review found, until a review passes. It works on any open PR you can push to, which includes a contributor's PR that allows edits from maintainers. Fixes to a contributor's PR are added as new commits, and the agent is told never to rewrite their branch.

Each round is one review. `work.reviewRounds` sets how many rounds one reviewer gets. The default is 5, and 0 turns the loop off.

![A reviewer at work in the second tab of the task](../docs-site/public/pictures/review-loop.jpg)

### How it starts

- **start work** on an issue or a ticket starts a loop, and so does a new task started from the board. The loop takes its first step when the agent hands back a PR.
- For a PR that already exists, right-click the card and pick **review and fix until it passes**.

The menu item is offered for a task that is `pr-open` or `triaged` and has an open PR you can push to.

### What each round does

1. The board starts a review of the PR once the task's agent has stopped working.
2. The reviewer records a verdict.
3. On `changes-needed`, the board sends the task's lead agent a `fix` brief. The brief points at the review draft and the filed findings, and tells the agent to check each blocking finding against the code, fix the ones that hold, push, and set the task back to `pr-open`.
4. The next review starts.

A `passed` verdict ends the loop. So does a `changes-needed` in the last round, and the card then goes to **your move** and says the review found changes needed.

The card's chip says which step the loop is on. It reads `review next`, drawn dim, until the first review is sent. After that it reads `reviewing 2/5` while a review runs and `fixing review 2/5` while the agent fixes what that review found. A reviewer can stop without giving a verdict, for example when its program exits early. The loop cannot go on from there, so the chip turns to `review gave no verdict` and the task moves to **your move**. Right-click the card and pick **review again** to start the loop over, or stop the loop.

To stop a loop, right-click the card and pick **stop review loop**. Stopping a loop leaves the agent and the PR as they are.

Two more rules apply inside a loop:

- The reviewer is told that nobody is watching. Where the review skill would ask a question, it takes the stricter answer and says so in the draft.
- An agent that sets `needs-input` pauses the loop. It picks up again when the task is next `pr-open`, so a fix that was held up is still reviewed. An agent that sets `failed` ends the loop.
- Uncommitted or unpushed work in the task's worktree, with no agent working, holds a first review, because the PR lacks that work. A fix still goes ahead, since the agent it goes to works in that worktree. This is what restarts a fix whose agent was cut off.

A fix goes to the task's lead agent in its terminal. The lead is the first agent the task lists, and [Agents](./agents.md#a-tasks-agents) covers the order. When the terminal is gone the agent is resumed in its own session, and a task that never had an agent gets a fresh one.

A fix changes code, so it makes the task's worktree when the task has none. Later reviews of the task run in that worktree.

### The second reviewer

After the first `passed`, another agent reviews the PR once more. `work.secondReviewer` decides who. Set it in the **Agents** section of the settings window (`cmd-,`).

| Value            | Who reviews                                                                     |
| ---------------- | ------------------------------------------------------------------------------- |
| `auto` (default) | the other installed agent, so `codex` after `claude` and `claude` after `codex` |
| an agent's name  | that agent, unless it is the one that did the work                              |
| `off`            | nobody. The first `passed` ends the loop                                        |

The second reviewer runs in a terminal of its own, as an extra agent on the task. The card's chip reads `codex reviewing 1/5` while it has the PR.

It gets as many rounds as the first reviewer had. A pass ends the loop. Anything it finds goes back to the task's lead agent to fix. If its last round still needs changes, the loop ends and the card goes to **your move**. Its terminal closes once the review is over.

### When the loop runs

The app drives the loop. It runs only while the board is open and a multiplexer is reachable. With the board closed, a task stays where its last step left it, and the loop continues when you open the board again. [Terminals](./terminals.md) covers multiplexers.

## Merge

A PR that is approved, green and free of conflicts puts its card in **ready to merge**. Press **merge** on the card, or pick **merge `#N`** in the card menu.

Skeinboard squash-merges the PR. The commit message is the PR's title with its number, then the PR's body. It asks GitHub about the PR again before it merges, and it pins the merge to the head commit it checked. A PR that somebody already merged counts as a success.

## Feedback from human reviewers

Comments that arrive on your PR after its last push are tracked apart from verdicts. The card gains an **address feedback** button, and the task's details list the comments under **FEEDBACK** with **address feedback** and **dismiss feedback**. The sweep collects them, so the details are in [Sweeps](./scan.md#review-feedback).

## Ask for review in Slack

Press `s`, or the header's **ask for review (N)** button, to draft a Slack message that asks for review of your PRs in **in review**. Click a PR in the list to put it in the message or take it out. The draft is markdown. The PRs are a list, and a PR stacked on another one in the message is nested right under it, one step for each PR below it. When the PRs come from more than one repository, each repository's PRs sit together under its name in bold. Edit the text freely, and press `cmd-enter` or **copy** to copy it. The links paste into Slack as links. A link is one piece of the text, so it is selected and deleted whole. To link some words, select them and press `cmd-k`. The board posts nothing itself.

## From the command line

Agents record verdicts with `skbd verdict`, and a script can queue reviews and merge. The [CLI reference](./cli-reference.md) has every flag.

```bash
skbd review https://github.com/owner/repo/pull/123
skbd review owner/repo#123 owner/repo#124 --queue
```

| Flag        | What it does                                                                            |
| ----------- | --------------------------------------------------------------------------------------- |
| `--queue`   | marks each task as queued for review and leaves opening the terminals to the board      |
| `--focus`   | brings the new agent's terminal to the front                                            |
| `--dry-run` | prints the task, the directory the agent would start in and the first line of its brief |

Without `--queue`, each link opens a terminal straight away.

```bash
skbd verdict <id> passed --note "one line on why" --draft ~/reviews/123.md
skbd verdict <id> changes-needed --note "the main blocking finding"
```

| Flag                | What it does                                                                                            |
| ------------------- | ------------------------------------------------------------------------------------------------------- |
| `--pr owner/repo#N` | names the PR when the task holds more than one. Without it the verdict goes to the task's first open PR |
| `--note "..."`      | one line shown with the verdict, up to 500 characters                                                   |
| `--draft <path>`    | where the review draft was saved. A fix brief points the agent at this file                             |

A task that was `running` becomes `pr-open` when the verdict is recorded. A reviewer that cannot finish runs `skbd set <id> failed --note "..."`.

```bash
skbd loop <id> on
skbd loop <id> off
skbd auto-review <id> on
skbd ready <id> --pr owner/repo#123
skbd merge <id> --pr owner/repo#123 --dry-run
skbd config set work.secondReviewer codex
```

`skbd loop <id> on` refuses a task with no open PR you can push to, a task that is neither `pr-open` nor `triaged`, and a `work.reviewRounds` of 0. `skbd ready` runs `gh pr ready`. Pass `--pr` to `ready` or `merge` when the task has more than one PR that qualifies. `skbd merge --dry-run` prints the commit message without merging, which the board cannot do.
