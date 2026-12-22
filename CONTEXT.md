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

## Relationships

- A **Task** has **pushed changes** once it has a pull request, and **local changes** once it has a worktree. It can have both, either or neither.
- **Local changes** can be ahead of the **pushed changes**, behind them, or both.
