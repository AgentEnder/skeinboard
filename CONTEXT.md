# Skeinboard

Skeinboard folds issues, pull requests and tickets into tasks, shows them by who each one waits on, and puts coding agents to work on them. This file fixes the words the project uses for that.

## Language

### Boards

**Main board**:
The board whose columns say who each task waits on.

**Review board**:
The board of tasks whose changes wait to be read, by an agent or by you.
_Avoid_: Review queue

**Review pane**:
Where you read one task's changes, comment on them and talk to its agent.
_Avoid_: Diff viewer, workbench

### Reviewing changes

**Pushed changes**:
What a task's pull request holds on GitHub, compared with the PR's base.
_Avoid_: remote changes, PR version

**Local changes**:
What a task's worktree holds, compared with the same base, with unpushed commits and uncommitted edits included.
_Avoid_: working copy, dirty changes

**Comment**:
A remark on a line range, a file or a folder of a task's changes, written by you or by an agent.
_Avoid_: Note (a line an agent records on the task), annotation

**Finding**:
A **comment** that a reviewing agent wrote.
_Avoid_: Issue (a GitHub issue), claim

**Addressed**:
The state of a **comment** that an agent says it has dealt with, and that you have not checked yet.
_Avoid_: Fixed, done

**Resolved**:
The state of a **comment** that you have closed.
_Avoid_: Dismissed, addressed

**Verdict**:
A reviewing agent's judgement of one pull request, which is either passed or changes needed.
_Avoid_: Review, approval

**Pending review**:
The **comments** and **findings** you have added for a pull request and not posted yet.
_Avoid_: Draft, draft review

## Relationships

- A **Task** has **pushed changes** once it has a pull request, and **local changes** once it has a worktree. It can have both, either or neither.
- **Local changes** can be ahead of the **pushed changes**, behind them, or both.
- A **finding** follows every rule a **comment** does.
- A **comment** belongs to one task, and is the same comment on its **pushed changes** and its **local changes**.
- An agent can mark a **comment** **addressed**. Only you can make it **resolved**.
- A **finding** joins the **pending review** only when you add it.
- Posting sends the whole **pending review** to GitHub as one review.
- A **verdict** stays on the board. It is never posted.
- Somebody else's pull request is on the **review board** alone while its review is yours to do, and on the **main board** otherwise.
- A task of your own is always on the **main board**. It is also on the **review board** while its PR is a draft or in the review loop.

## Flagged ambiguities

- "draft" was used for a GitHub draft PR, a review not posted yet and prose an agent shows you. A review not posted yet is a **pending review**. "Draft" alone is one of the other two, so say **draft PR** or **draft text**.
- "review" was used for what an agent concludes and for what you post. The first is a **verdict**.
- "in review" is a **main board** column for your PRs that wait on a human reviewer. It has nothing to do with the **review board**.
