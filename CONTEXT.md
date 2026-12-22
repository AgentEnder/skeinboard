# Skeinboard

Skeinboard folds issues, pull requests and tickets into tasks, shows them by who each one waits on, and puts coding agents to work on them. This file fixes the words the project uses for that.

## Language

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

## Relationships

- A **Task** has **pushed changes** once it has a pull request, and **local changes** once it has a worktree. It can have both, either or neither.
- **Local changes** can be ahead of the **pushed changes**, behind them, or both.
- A **finding** follows every rule a **comment** does.
- A **comment** belongs to one task, and is the same comment on its **pushed changes** and its **local changes**.
- An agent can mark a **comment** **addressed**. Only you can make it **resolved**.
