# Reviews and the review loop

Skeinboard starts an agent on a pull request, and the agent records what it found as a verdict on the task. A review is a draft for you to read. The reviewing agent posts nothing to GitHub, Linear or Slack.

The review loop repeats that for a PR of your own. The board reviews the PR, sends the findings to the task's agent to fix, and reviews again until a review passes.

## Review somebody's pull request

Press `R`, or the **review PRs** button in the header. **Board > Review a Pull Request…** opens the same box.

1. Paste one GitHub PR link per line. An `owner/repo#N` ref works too. The box starts with any PR links on the clipboard.
2. Press `cmd-enter`, or **review**, to queue them. `esc` cancels.

For each link the board finds the task that holds the PR, or makes one, and queues a review on it. A task you finished or dismissed comes back to the board. A task made from a bare link reads its PR from GitHub first, so the card has a title, an author and a CI state from the start.

A card that already holds somebody else's open PR has a **review PR** button, which starts the review straight away. The card shows `⧖ review queued 2/4` while a review waits its turn, with its place among the reviews waiting, and **cancel review** takes it out of the queue.

A review makes no worktree. The agent starts in the task's worktree when the task already has one, and in the repo's main checkout when it has none. [Worktrees](./worktrees.md#a-review-makes-no-worktree) covers the rule.

### Three at a time

The board opens queued reviews itself. After every load it counts the review agents that are working, plus any terminal opened in the last 90 seconds, and opens the next queued review when fewer than three are counted. An agent that is blocked or idle does not hold a place.

The queue is kept on the task records, so it survives a restart of the app. It waits while no multiplexer is reachable. A review that cannot start is taken out of the queue, and the reason is written to the log.

### What the reviewer is told

The brief tells the agent to look for a skill named `review-pr`, either in its list of skills or at `.claude/skills/review-pr/SKILL.md` in the checkout. When the repo has one, the agent runs `/review-pr <link>` and follows it to the end.

When the repo has none, the agent reads the PR through `gh`, judges it against a fixed list of questions, sorts its findings into blocking findings and suggestions, and writes a draft to `<store>/drafts/<task>-review.md`. For somebody else's PR it is told not to check the code out, install its dependencies or run anything from it.

The brief also says where the agent is. In the task's worktree, it says the agent is already there, at the PR's head. In the main checkout, it tells the agent to read the PR through `gh` as its reviewer would see it, and not to check the PR out there.

You can add your own instructions to this brief for one repo or all of them. See [Prompts per repository](./prompts.md).

## Review your own pull request

Any open PR can be reviewed, yours included. Right-click the card and pick **review PR**, or press **review PR** at the foot of the task's details. Both start the same review. The card itself shows a **review PR** button only when the task holds somebody else's open PR.

When the task's agent is still alive in its terminal, the review brief is sent to that agent. A task whose agent is gone gets a fresh agent, because a review is meant to be a fresh read.

## Verdicts

A review ends when the reviewer records a verdict. `passed` means the reviewer would approve the PR as it stands. `changes-needed` means it has at least one blocking finding.

### On the card

The card shows a chip that reads `✓ review passed` or `✕ changes needed`, with the reviewer's note as its tooltip. The task's details have a **review** row with the same verdict and note.

The verdict is stored with the PR's last commit. When the PR gets a newer commit the chip dims and reads `✓ passed, pushed since` or `✕ changes needed, pushed since`, and the review button reads **review again**.

A reviewer that cannot finish marks the task failed, and the card shows `✕ review could not finish` with the reason as its tooltip.

### How a verdict moves the card

| The PR          | The verdict                                   | Lane                                                                       |
| --------------- | --------------------------------------------- | -------------------------------------------------------------------------- |
| somebody else's | either, for the PR's current commit           | **your move**, until you review the PR on GitHub or it gets a newer commit |
| yours           | `changes-needed`, for the PR's current commit | **your move**, unless a review loop is running on the task                 |
| yours           | `passed`                                      | no change                                                                  |

A verdict on somebody else's PR is yours to deliver, so the card says to post it or approve on GitHub. A `changes-needed` on your own PR leaves **your move** once you push.

Lanes and their rules are described in [The board](./board.md).

## Green drafts

Your own draft PR with passing CI is your move, because nobody reviews a draft. Press **mark ready** on the card, then **confirm?** within six seconds. The card menu has **mark `#N` ready for review** for each draft of yours, and the details have **mark ready** beside the PR.

Marking a draft ready notifies the PR's reviewers, which is why the button takes two presses.

## The review loop

The loop needs a task with an open PR you can push to. That is a PR of yours, or a contributor's PR that allows edits from maintainers. Your own PR must be `pr-open`. A contributor's PR nobody has worked yet is `triaged`, and the loop starts from there too. Fixes to a contributor's PR are added as new commits on their branch, and the agent is told never to amend, rebase or force-push it. Each round is one review. `work.reviewRounds` sets how many rounds one reviewer gets. The default is 5, and 0 turns the loop off. The count starts again whenever a different agent takes the review over.

![A reviewer at work in the second tab of the task](../docs-site/public/pictures/review-loop.jpg)

### How it starts

- **work it** on an issue or a Linear ticket starts a loop, and so does a new task started from the board. The loop takes its first step when the agent hands back a PR.
- For a PR that already exists, right-click the card and pick **review and fix until it passes**.

The menu item is offered for a task that is `pr-open` or `triaged` and has an open PR you can push to.

### What each round does

1. The board starts a review of the PR once the task's agent has stopped working.
2. The reviewer records a verdict.
3. On `changes-needed`, the board sends the task's lead agent a `fix` brief. The brief points at the review draft and tells the agent to check each blocking finding against the code, fix the ones that hold, push, and set the task back to `pr-open`.
4. That `pr-open` starts the next review. An agent that has not started on the fix within a minute of being sent it counts as stopped, and the next review starts then.

A `passed` verdict ends the loop. So does a `changes-needed` in the last round, and the card then goes to **your move** and says the review found changes needed.

The card's chip says which step the loop is on. It reads `review loop next`, drawn dim, until the first review is sent. After that it reads `reviewing 2/5` while a review runs and `fixing review 2/5` while the agent fixes what that review found. A reviewer can stop without giving a verdict, for example when its program exits early. The loop cannot go on from there, so the chip turns to `✕ review gave no verdict` and the task moves to **your move**. Right-click the card and pick **review again** to start the loop over, or stop the loop.

To stop a loop, right-click the card and pick **stop review loop**. Stopping a loop leaves the agent and the PR as they are.

Three more rules apply inside a loop:

- A loop's review counts against the three reviews allowed at once. A fix does not, because it goes to the task's lead agent.
- The reviewer is told that nobody is watching. Where the review skill would ask a question, it takes the stricter answer and says so in the draft.
- An agent that sets `needs-input` pauses the loop. It picks up again when the task is next `pr-open`, so a fix that was held up is still reviewed. An agent that sets `failed` ends the loop.

A fix goes to the task's lead agent in its terminal. The lead is the first agent the task lists, and [Agents](./agents.md#a-tasks-agents) covers the order. When the terminal is gone the agent is resumed in its own session, and a task that never had an agent gets a fresh one.

A fix changes code, so it makes the task's worktree when the task has none. Later reviews of the task run in that worktree.

### The second reviewer

After the first `passed`, another agent reviews the PR once more. `work.secondReviewer` decides who. Set it in the **Agents** section of the settings window (`cmd-,`).

| Value            | Who reviews                                                                     |
| ---------------- | ------------------------------------------------------------------------------- |
| `auto` (default) | the other installed agent, so `codex` after `claude` and `claude` after `codex` |
| an agent's name  | that agent, unless it is the one that did the work                              |
| `off`            | nobody. The first `passed` ends the loop                                        |

The second reviewer is added to the end of the task's list of agents, as an extra agent in a terminal labelled `<task>-review`. The task's lead agent keeps its place and gets the fixes. The card shows the lead's state chip and one more for the second reviewer. While the second reviewer has the PR the card's chip reads `codex reviewing 1/5`, the task sits in **in motion**, and the first review's verdict chip is hidden until the loop ends.

The round count starts again for the second reviewer, so it gets the same `work.reviewRounds` rounds the first reviewer had. Its `passed` ends the loop. Its `changes-needed` goes back to the task's lead agent as a `fix`, and the second reviewer reviews again. A `changes-needed` in its last round ends the loop and leaves the card in **your move**.

The second reviewer's terminal stays open while its review is in progress. Once the review is over and the agent has stopped, its terminal is closed and its entry is dropped from the list. A second reviewer of the same kind left from an earlier round is closed before the next one opens.

### When the loop runs

The app drives the loop. It runs only while the board is open and a multiplexer is reachable. With the board closed, a task stays where its last step left it, and the loop continues when you open the board again. Multiplexers are covered in [Agents](./agents.md).

## Merge

A PR that is approved, green and free of conflicts puts its card in **ready to merge**. Press **merge** on the card, or pick **merge `#N`** in the card menu.

Skeinboard squash-merges the PR. The commit message is the PR's title with its number, then the PR's body. It asks GitHub about the PR again before it merges, and it pins the merge to the head commit it checked. A PR that somebody already merged counts as a success.

## Feedback from human reviewers

Comments that arrive on your PR after its last push are tracked apart from verdicts. The card gains an **address feedback** button, and the task's details list the comments under **FEEDBACK** with **address feedback** and **dismiss feedback**. The sweep collects them, so the details are in [The sweep](./scan.md#review-feedback).

## Ask for review in Slack

Press `s`, or the header's **ask for review N** button, to draft a Slack message that asks for review of your PRs in **in review**. Click a PR in the list to put it in the message or take it out. Edit the text freely, and press `cmd-enter` or **copy** to copy it. The links paste into Slack as links. A link is one piece of the text, so it is selected and deleted whole. To link some words, select them and press `cmd-k`. The board posts nothing itself.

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
skbd ready <id> --pr owner/repo#123
skbd merge <id> --pr owner/repo#123 --dry-run
skbd config set work.secondReviewer codex
```

`skbd loop <id> on` refuses a task with no open PR you can push to, a task that is neither `pr-open` nor `triaged`, and a `work.reviewRounds` of 0. `skbd ready` runs `gh pr ready`. Pass `--pr` to `ready` or `merge` when the task has more than one PR that qualifies. `skbd merge --dry-run` prints the commit message without merging, which the board cannot do.
