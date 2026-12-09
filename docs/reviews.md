# Reviews and the review loop

Skeinboard starts an agent on a pull request, and the agent records what it found as a verdict on the task. A review is a draft for you to read. The reviewing agent posts nothing to GitHub, Linear or Slack.

The review loop repeats that for a PR of your own. The board reviews the PR, sends the findings to the task's agent to fix, and reviews again until a review passes.

## Review somebody's pull request

```bash
skbd review https://github.com/owner/repo/pull/123
skbd review owner/repo#123 owner/repo#124 --queue
```

`skbd review` takes one or more GitHub PR links, or `owner/repo#N` refs. For each link it finds the task that holds the PR, or makes one, and starts an agent on it.

| Flag        | What it does                                                                            |
| ----------- | --------------------------------------------------------------------------------------- |
| `--queue`   | marks each task as queued for review and leaves opening the tabs to the board           |
| `--focus`   | brings the new agent's tab to the front                                                 |
| `--dry-run` | prints the task, the directory the agent would start in and the first line of its brief |

Without `--queue`, each link opens a tab straight away. A review makes no worktree. The agent starts in the task's worktree when the task already has one, and in the repo's main checkout when it has none. [Worktrees](./worktrees.md#a-review-makes-no-worktree) covers the rule. A task made from a bare link reads its PR from GitHub first, so the card has a title, an author and a CI state from the start.

In the app, press `R` or the header's **review a pr** button. The prompt takes one link per line and starts with any links on the clipboard. `cmd-enter` queues them with `skbd review <links> --queue`.

### Three at a time

The board opens queued reviews itself. After every load it counts the review agents that are working, plus any tab opened in the last 90 seconds, and opens the next queued review when fewer than three are counted. An agent that is blocked or idle does not hold a place.

The queue is kept on the task records, so it survives a restart of the app. It waits while no multiplexer is reachable. A review that cannot start is taken out of the queue, and the reason is written to the log.

### What the reviewer is told

The brief tells the agent to look for a skill named `review-pr`, either in its list of skills or at `.claude/skills/review-pr/SKILL.md` in the checkout. When the repo has one, the agent runs `/review-pr <link>` and follows it to the end.

When the repo has none, the agent reads the PR through `gh`, judges it against a fixed list of questions, sorts its findings into blocking findings and suggestions, and writes a draft to `<store>/drafts/<task>-review.md`. For somebody else's PR it is told not to check the code out, install its dependencies or run anything from it.

The brief also says where the agent is. In the task's worktree, it says the agent is already there, at the PR's head. In the main checkout, it tells the agent to read the PR through `gh` as its reviewer would see it, and not to check the PR out there.

You can add your own instructions to this brief for one repo or all of them. See [Prompts per repository](./prompts.md).

## Review your own pull request

Any open PR can be reviewed, yours included. The card menu has **review its PR**, and the task's detail page has a **review pr** button. Both start the same review. The card itself shows a `review pr` button only when the task holds somebody else's open PR.

When the task's agent is still alive in its tab, the review brief is sent to that agent. A task whose agent is gone gets a fresh agent, because a review is meant to be a fresh read.

## Verdicts

A review ends when the reviewer records a verdict.

```bash
skbd verdict <id> passed --note "one line on why" --draft ~/reviews/123.md
skbd verdict <id> changes-needed --note "the main blocking finding"
```

`passed` means the reviewer would approve the PR as it stands. `changes-needed` means it has at least one blocking finding.

| Flag                | What it does                                                                                            |
| ------------------- | ------------------------------------------------------------------------------------------------------- |
| `--pr owner/repo#N` | names the PR when the task holds more than one. Without it the verdict goes to the task's first open PR |
| `--note "..."`      | one line shown with the verdict, up to 500 characters                                                   |
| `--draft <path>`    | where the review draft was saved. A fix brief points the agent at this file                             |

A task that was `running` becomes `pr-open` when the verdict is recorded. A reviewer that cannot finish runs `skbd set <id> failed --note "..."` instead.

### On the card

The card shows a chip that reads `review passed` or `changes needed`, with the note as its tooltip. The detail page has a `review` row.

The verdict is stored with the PR's last commit. When the PR gets a newer commit the chip reads `passed, pushed since` or `changes needed, pushed since`, and the review button reads `review again`.

### How a verdict moves the card

| The PR          | The verdict                                   | Lane                                                                       |
| --------------- | --------------------------------------------- | -------------------------------------------------------------------------- |
| somebody else's | either, for the PR's current commit           | **your move**, until you review the PR on GitHub or it gets a newer commit |
| yours           | `changes-needed`, for the PR's current commit | **your move**, unless a review loop is running on the task                 |
| yours           | `passed`                                      | no change                                                                  |

A verdict on somebody else's PR is yours to deliver, so the card says to post it or approve on GitHub. A `changes-needed` on your own PR leaves **your move** once you push.

Lanes and their rules are described in [The board](./board.md).

## Green drafts

Your own draft PR with passing CI is your move, because nobody reviews a draft. Mark it ready from the card's **mark ready** button or from a terminal.

```bash
skbd ready <id>
skbd ready <id> --pr owner/repo#123
```

`skbd ready` runs `gh pr ready`, which notifies the PR's reviewers. Pass `--pr` when the task has more than one draft of yours. In the app the button takes two presses.

## The review loop

The loop needs a task with an open PR you can push to. That is a PR of yours, or a contributor's PR that allows edits from maintainers. Your own PR must be `pr-open`. A contributor's PR nobody has worked yet is `triaged`, and the loop starts from there too. Fixes to a contributor's PR are added as new commits on their branch, and the agent is told never to amend, rebase or force-push it. Each round is one review. `work.reviewRounds` sets how many rounds one reviewer gets. The default is 5, and 0 turns the loop off. The count starts again whenever a different agent takes the review over.

### How it starts

- **Work it** on an issue or a Linear ticket starts a loop, and so does a new task launched from the board. The loop takes its first step when the agent hands back a PR with `skbd finish <id> --pr <url>`.
- For a PR that already exists, pick **review and fix until it passes** from the card menu, or run `skbd loop <id> on`.

```bash
skbd loop <id> on
skbd loop <id> off
```

`skbd loop <id> on` refuses a task with no open PR you can push to, a task that is neither `pr-open` nor `triaged`, and a `work.reviewRounds` of 0.

### What each round does

1. The board starts a review of the PR once the task's agent has stopped working.
2. The reviewer records a verdict.
3. On `changes-needed`, the board sends the task's lead agent a `fix` brief. The brief points at the review draft and tells the agent to check each blocking finding against the code, fix the ones that hold, push, and run `skbd set <id> pr-open`.
4. That `pr-open` starts the next review.

A `passed` verdict ends the loop. So does a `changes-needed` in the last round, and the card then goes to **your move** and says the review found changes needed.

The card shows `review loop 2/5` while a loop runs. The card menu's **stop its review loop** does the same as `skbd loop <id> off`. Stopping a loop leaves the agent and the PR as they are.

Three more rules apply inside a loop:

- A loop's review counts against the three reviews allowed at once. A fix does not, because it goes to the task's lead agent.
- The reviewer is told that nobody is watching. Where the review skill would ask a question, it takes the stricter answer and says so in the draft.
- An agent that sets `needs-input` or `failed` pauses the loop. It picks up again at the next `pr-open`.

A fix goes to the task's lead agent in its tab. The lead is the first agent the task lists, and [Agents](./agents.md#a-tasks-agents) covers the order. When the tab is gone the agent is resumed in its own session, and a task that never had an agent gets a fresh one.

A fix changes code, so it makes the task's worktree when the task has none. Later reviews of the task run in that worktree.

### The second reviewer

After the first `passed`, another agent reviews the PR once more. `work.secondReviewer` decides who.

| Value            | Who reviews                                                                     |
| ---------------- | ------------------------------------------------------------------------------- |
| `auto` (default) | the other installed agent, so `codex` after `claude` and `claude` after `codex` |
| an agent's name  | that agent, unless it is the one that did the work                              |
| `off`            | nobody. The first `passed` ends the loop                                        |

```bash
skbd config set work.secondReviewer codex
```

The second reviewer is added to the end of the task's list of agents, as an extra agent in a tab labelled `<task>-review`. The task's lead agent keeps its place and gets the fixes. The card shows the lead's state chip and one more for the second reviewer. While the second reviewer has the PR the card's chip reads `codex review 1/5`, the task sits in **in motion**, and the first review's verdict chip is hidden until the loop ends.

The round count starts again for the second reviewer, so it gets the same `work.reviewRounds` rounds the first reviewer had. Its `passed` ends the loop. Its `changes-needed` goes back to the task's lead agent as a `fix`, and the second reviewer reviews again. A `changes-needed` in its last round ends the loop and leaves the card in **your move**.

The second reviewer's tab stays open while its review is in progress. Once the review is over and the agent has stopped, its tab is closed and its entry is dropped from the list. A second reviewer of the same kind left from an earlier round is closed before the next one opens.

### When the loop runs

The app drives the loop. It runs only while the board is open and a multiplexer is reachable. With the board closed, a task stays where its last step left it, and the loop continues when you open the board again. Multiplexers are covered in [Agents](./agents.md).

## Merge

```bash
skbd merge <id>
skbd merge <id> --pr owner/repo#123 --dry-run
```

`skbd merge` squash-merges a PR that is approved, green and free of conflicts. The commit message is the PR's title with its number, then the PR's body. It asks GitHub about the PR again before it merges, and it pins the merge to the head commit it checked. `--dry-run` prints the commit message without merging. A PR that somebody already merged counts as a success.

## Feedback from human reviewers

Comments that arrive on your PR after its last push are tracked apart from verdicts.

```bash
skbd feedback <id>
skbd feedback <id> --dismiss
```

`skbd feedback <id>` prints the waiting comments, and `--dismiss` sets them aside as not review feedback. The sweep collects them, so the details are in [The sweep](./scan.md).
