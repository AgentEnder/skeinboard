---
name: work-assigned-issues
description: >-
  For maintainers of nrwl/nx. Works through the open nrwl/nx issues assigned to you. It filters out
  the ones an agent should not take, scores the rest for whether an agent can land a fix, and after
  you approve the list starts background workers in herdr tabs. Each worker takes one issue in its
  own git worktree and ends at a draft PR. Its filters, prompt and paths are specific to nrwl/nx, so
  use it as an example when you write one for another repo. Requires HERDR_ENV=1. Use when an nx
  maintainer says "work my assigned issues" or "work the issue queue", or asks to put agents on the
  nx issues assigned to them.
allowed-tools: Bash(npx tsx ~/.claude/skills/work-assigned-issues/scripts/*), Bash(skbd *), Bash(herdr *), Bash(gh auth status*), Bash(gh issue view *), Bash(gh issue list *), Bash(git status*), Bash(git worktree list*), Bash(cat *), Bash(jq *), Read, Grep, Glob, Agent
argument-hint: '[--task <id>] [--limit N] [--concurrency N] [--min-confidence N] [--dry-run]'
---

# work-assigned-issues

This skill is for maintainers of [nrwl/nx](https://github.com/nrwl/nx). It takes the open issues
assigned to you, picks the ones an agent can probably fix, and starts a worker on each one you
approve. The filters, the worker's prompt and the default paths all assume the nx repo. For another
repo, copy it as an example and change those parts.

The work runs in three stages.

```
select (script)  ->  score (agent)  ->  you approve  ->  launch (script)  ->  draft PRs
  fixed filters       confidence         pick the N        3 at a time        one per issue
```

The user approves the list before any worker starts, because each worker is a full agent session and
costs real money.

## Preconditions

```bash
test "${HERDR_ENV:-}" = 1
```

If that fails, stop and say so. The driver opens herdr tabs for its workers and has no fallback.

- `HERDR_WORKSPACE_ID` is set, which herdr does in its own panes.
- `gh` is signed in.
- `skbd` is on `PATH`.
- `skbd config` shows `github.defaultRepo` as `nrwl/nx`. The driver and the workers name tasks by
  bare issue number, and `skbd` refuses one without that setting.
- The nx checkout is at `~/repos/nx`, or `NX_REPO_PATH` names it.

The driver checks the herdr variables, `gh` and `skbd` itself and refuses to launch without them.
Check the other two yourself. `--dry-run` runs the driver's checks and launches nothing.

Uncommitted changes in the nx checkout do not block a launch, because every worker runs in its own
worktree.

## 1. Select

```bash
npx tsx ~/.claude/skills/work-assigned-issues/scripts/select.ts /tmp/candidates.json
```

The script reads the whole queue in one GraphQL call and rejects these issues.

| Rejected | Reason |
| --- | --- |
| it has an open linked PR | someone is already on it |
| it has a `blocked:` label | it waits on someone else |
| it is labelled `stale` | the repo's stale workflow handles it |
| it is labelled `type: question / discussion` | it is not a defect |
| every scope on it is `nx-cloud` or `console` | the fix belongs in another repo |
| its body is under 120 characters without the `nx report` | there is nothing to act on |

The `nx report` block is stripped before anything reads a body. It lists every installed plugin, so
it says nothing about which one is at fault.

## 2. Score

Read `/tmp/candidates.json` and spawn **one** scoring agent over the whole file. Do not spawn one
per issue. Each body is capped at 1200 characters, so the file fits in one context.

Have it return a `confidence` from `0.0` to `1.0`, a one-line `rationale` and a `fixLocation` guess
for each candidate. Give it this rubric.

**Raises confidence**

- The title or body names a specific symbol, file, flag or error string.
- The failure is deterministic. Someone can run one command and see it.
- The expected behavior is clear, so there is a single correct fix.
- The fix looks like one file plus a test.
- A runnable reproduction exists, or `create-nx-workspace` steps that stand in for one.
- It is labelled `community`. Triage adds that label when the fix location is obvious.

**Lowers confidence**

- The fix needs a design decision, a new API or a name people will argue about.
- It spans packages or implies a migration.
- It is a performance regression, which needs benchmarks and a baseline.
- It is a race or an intermittent failure.
- The reporter's expected behavior is itself debatable.
- The cause is in a third party, and the fix here would be a workaround.
- Reproducing it needs a platform or service this machine cannot reach.

Then file one task for each scored candidate.

```bash
skbd new https://github.com/nrwl/nx/issues/12345 \
  --title "the issue's title" \
  --confidence 0.82 \
  --fixLocation "packages/nx/src/hasher" \
  --rationale "one pure function named in the title, and a fixture covers the path"
```

`new` changes nothing when a task already holds the issue, so a second run leaves work in flight
alone. If a sweep already filed the issue, set the score with
`skbd field <number> --confidence 0.82`.

## 3. Show the user the queue, then launch

Print the staged list and let the user cut it before anything starts.

```bash
skbd board
npx tsx ~/.claude/skills/work-assigned-issues/scripts/work-many-issues.ts --dry-run
```

Once they approve, run it in the background with its output in a file. In Claude Code, use Bash with
`run_in_background`, so the batch outlives the call that started it.

```bash
mkdir -p ~/.skeinboard
npx tsx ~/.claude/skills/work-assigned-issues/scripts/work-many-issues.ts \
  > ~/.skeinboard/.driver-$(date +%Y%m%d-%H%M%S).log 2>&1
```

Tell the user the log's path. **Do not poll it.** The workers report through the task records, and
one watcher covers every batch.

```bash
skbd watch
```

Start exactly one watcher and leave it running for the session. It prints changes made after it
starts, so results from an earlier batch are not reported again.

## What a worker does

The full prompt is `references/worker-prompt.md`. Edit that file to change what every worker does.

1. Claim the task with `skbd start`, recording its branch and worktree.
2. Reproduce the bug through `/reproduce-issue`, a skill in the nx repo that runs it in a sandbox.
3. If it does not reproduce, record `not-reproducible` and stop with no PR.
4. Fix it narrowly, with a regression test shown to fail before the fix.
5. Run `oxfmt`, then `run-many -t test,build,lint`, then `affected`.
6. Commit with a scope, push and open a **draft** PR.

After three failed attempts a worker stops. It records `failed` with what it tried and pushes
nothing.

## The lifecycle

```
triaged -> queued -> running -> pr-open -> done | dismissed
                      |  |
                      |  +-> needs-input -> running
                      +-> not-reproducible | failed
```

`pr-open` means a person still has to read the PR. Setting `done` or `dismissed` is the user's call.

The task's record says when a worker is finished, and herdr's state does not. herdr reads the
terminal, so `blocked` can miss a prompt shown outside it. A worker that settles without recording
an outcome counts as `failed`, but only after a startup floor (`MIN_RUN_SECS`). Before that, a
worker that is still starting looks the same as a dead one.

## Safety rules

- **Every worker gets its own worktree, cut from `origin/master`.** Never cut one from the local
  `HEAD`, because that carries the current branch's unmerged commits into the PR. A relaunch reuses
  the worktree from the last attempt when it is still on the issue's branch.
- **Worktrees get symlinked `node_modules`, for the root and for `packages/nx`.** The worker prompt
  forbids `pnpm install`, because an install would rewrite the tree every other worker shares.
- **The reproduction never runs on the host.** It is a stranger's repo with its own postinstall
  scripts, so it runs in `tools/review-sandbox/sandbox` through `/reproduce-issue`.
- **Nothing here marks a PR ready for review or touches the issue.** The user does both.

## Afterwards

```bash
skbd board
herdr agent focus issue-12345      # jump to one worker's tab
gh pr checks <pr-url>              # its PR's CI state
```

A worktree stays while its PR is open, because review feedback and rebases need it. The first sweep
after the task moves to the done lane removes the worktree, and deletes the branch when git or
GitHub says it is merged. A worktree with uncommitted or untracked work is kept and named in the
sweep's output.

```bash
skbd cleanup --dry-run     # what would go, and what is kept and why
skbd cleanup               # do it now
```

## Configuration

Every variable is optional.

| Variable | Default | What it sets |
| --- | --- | --- |
| `CONCURRENCY` | `3` | workers at a time |
| `BATCH_LIMIT` | `10` | issues in one batch |
| `MIN_CONFIDENCE` | `0.6` | the lowest score that is launched |
| `NX_REPO_PATH` | `~/repos/nx` | the nx checkout |
| `ISSUE_WORKTREE_ROOT` | `~/repos/worktrees/nx` | where worktrees go |
| `ISSUE_BASE_REF` | `origin/master` | what branches are cut from |
| `ISSUE_ASSIGNEE` | `@me` | whose issues are selected |
| `ISSUE_REPO_OWNER`, `ISSUE_REPO_NAME` | `nrwl`, `nx` | the repo `select.ts` reads |
| `BODY_BUDGET` | `1200` | characters of each body kept for scoring |
| `TICK_SECS` | `30` | seconds between checks on a worker |
| `MIN_RUN_SECS` | `90` | the startup floor |
| `SETTLE_TIMEOUT_MS` | 90 minutes | how long one wait for a worker to settle lasts |
| `RESUME_TIMEOUT_MS` | 24 hours | how long a blocked worker is waited on |
| `SKBD_CLI` | `skbd` | the `skbd` program to run |
| `SKBD_DIR` | `~/.skeinboard` | the settings and store directory, read by `skbd` itself |

`--limit`, `--concurrency` and `--min-confidence` override the first three for one run.
`--task <id>` launches a named task whatever its status or score, and can be repeated.

The tests cover the filters, the body sanitizer and queue selection.

```bash
npx tsx ~/.claude/skills/work-assigned-issues/scripts/work-assigned-issues.spec.ts
```
