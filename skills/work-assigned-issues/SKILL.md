---
name: work-assigned-issues
description: >-
  Post-triage follow-through. Sweeps the open nrwl/nx issues assigned to you, rejects the
  ones nobody should spend an agent on, scores what is left for whether an agent can
  actually land it, and then fans background workers out across herdr tabs — one issue per
  worker, each in its own git worktree and its own Polygraph session, each ending at a
  draft PR. Requires HERDR_ENV=1. Use when the user says "work my assigned issues", "work
  the issue queue", "post-triage", or asks to put agents on issues assigned to them.
allowed-tools: Bash(npx tsx ~/.claude/skills/work-assigned-issues/scripts/*), Bash(work *), Bash(herdr *), Bash(polygraph whoami*), Bash(polygraph session list*), Bash(polygraph session show*), Bash(gh auth status*), Bash(gh issue view *), Bash(gh issue list *), Bash(git status*), Bash(git worktree list*), Bash(cat *), Bash(jq *), Read, Grep, Glob, Agent
argument-hint: '[--task <id>] [--limit N] [--concurrency N] [--min-confidence N] [--dry-run]'
---

# work-assigned-issues

Triage decides whether an issue is workable by a human. This decides whether an agent can
land it, and then puts one on it. The two are different questions, which is why this is a
separate skill rather than a step inside `triage-issues`.

The scheduling model is `review-many-prs`': FIFO slots and a startup floor before a
terminal-looking status is believed. The two primitives live in `scripts/scheduling.ts`, so the
skill depends on nothing outside its own directory and runs from any repo.

## The shape of it

```
select (script)  ->  score (agent)  ->  you approve  ->  launch (script)  ->  draft PRs
   58 candidates      confidence         pick the N        3 at a time        one per issue
```

Three stages, deliberately split by who is good at what. The script does what is decidable
from data, the agent does the judgment, and you hold the gate in between because this stage
is where the money starts being spent.

## Preconditions

```bash
test "${HERDR_ENV:-}" = 1
```

Failing that, stop and say so. The driver creates herdr tabs for its children and there is
no fallback.

The driver's own `preflight()` also refuses to launch when `gh` or `polygraph` is not
authenticated, or when `HERDR_WORKSPACE_ID` is unset. Uncommitted changes in `~/repos/nx` do
**not** block it: every worker runs in its own worktree and never touches that checkout. Run `--dry-run` to see those checks without launching anything.

## 1. Select

```bash
npx tsx ~/.claude/skills/work-assigned-issues/scripts/select.ts /tmp/candidates.json
```

One aliased GraphQL call for the whole queue, then the filters that need no judgment. The
REST path would need three calls per issue, which is ~190 secreq consent prompts on a queue
this size; this is one.

What it rejects, and why each is cheap to decide:

| Rejection | Reason |
| --- | --- |
| An open linked PR | someone is already on it |
| `blocked:` label | waiting on the reporter, not on us |
| `stale` | `schedule-stale.yml` owns that countdown |
| `type: question / discussion` | not a defect |
| every scope is foreign | `nx-cloud` and `console` are fixed in other repos |
| body under 120 chars once the `nx report` is stripped | nothing to act on |

Measured on the live queue 2026-11-18: 100 assigned, 34 with an open PR, 4 scope-foreign,
3 stale, 1 blocked, leaving **58 candidates**. Of those, 9 carry a reproduction link and 6
carry `community`.

The `nx report` block is stripped before anything reads a body. It lists every installed
plugin, so it implicates everything and identifies nothing.

## 2. Score

Read `/tmp/candidates.json` and spawn **one** scoring agent over the whole file. One pass,
not one per issue: the bodies are already capped at 1200 characters each so the file fits
in a single context, and 58 separate agents would cost more than the fixes.

Have it return, for each candidate, a `confidence` in `0.0`-`1.0`, a one-line `rationale`,
and a `fixLocation` guess. The rubric it should apply:

**Raises confidence**

- The title or body names a specific symbol, file, flag, or error string.
- The failure is deterministic. Someone can run one command and see it.
- The expected behavior is unambiguous, so there is a single correct fix.
- The blast radius looks like one file plus a test.
- A runnable reproduction exists, or `create-nx-workspace` steps that stand in for one.
- `community` is on it. Triage applies that when the fix location is obvious.

**Lowers confidence**

- The fix needs a design decision, a new API, or a naming choice someone will argue about.
- It spans packages, or implies a migration.
- It is a performance regression. Those need benchmarks, and a benchmark needs a baseline.
- It is a race or an intermittent failure.
- The reporter's expected behavior is itself debatable.
- The cause is in a third party and the fix here would be a workaround.
- Reproducing it needs a platform or service this machine cannot reach.

Then file one task per scored candidate:

```bash
skbd new https://github.com/nrwl/nx/issues/36629 \
  --title "selectivelyHashTsConfig drops all tsconfig paths when values start with './'" \
  --confidence 0.82 \
  --fixLocation "packages/nx/src/hasher" \
  --rationale "one pure function named in the title; existing fixture covers the path"
```

`new` refuses a ref another task already holds, so re-running a sweep leaves work in flight
alone. If `skbd scan` already filed the issue, use `skbd field <n> --confidence …` instead —
the task exists and only the score is new.

## 3. Show the user the queue, then launch

Print the staged list and let them cut it before anything spends tokens. A worker is
roughly 250k tokens and 25 minutes, so a batch of ten is a real sum of money.

```bash
skbd board
npx tsx ~/.claude/skills/work-assigned-issues/scripts/work-many-issues.ts --dry-run
```

Then run it for real, backgrounded, with its output on disk:

```bash
mkdir -p ~/.nx-work
npx tsx ~/.claude/skills/work-assigned-issues/scripts/work-many-issues.ts \
  > ~/.nx-work/.driver-$(date +%Y%m%d-%H%M%S).log 2>&1
```

Background it through whatever your harness uses (in Claude Code, Bash with
`run_in_background`) so the batch outlives the call that started it. Report the log path,
then get out of the way. **Do not poll it.** The records are the thing worth watching, and
one watcher covers every batch:

```bash
skbd watch
```

Start exactly one and leave it running for the session. It snapshots existing records at
startup and does not replay them, so a previous round cannot be reported as a fresh result.

## What a worker does

The full prompt is `references/worker-prompt.md`, which is the file to edit when you want
every worker to behave differently. In outline:

1. Bind a Polygraph session to its **own** worktree, and verify `localPath` is not the
   shared checkout.
2. Reproduce the bug through `/reproduce-issue`, which runs it inside the sandbox.
3. If it does not reproduce, record `not-reproducible` and stop. No PR.
4. Fix it narrowly, with a regression test proven to fail before the fix.
5. `oxfmt`, then `run-many -t test,build,lint`, then `affected`.
6. Conventional commit with a scope, then push and open a **draft** PR.

Three failed attempts is the worker's stopping point. It records `failed` with what it
tried rather than pushing a half-fix.

## The lifecycle

```
triaged -> queued -> running -> pr-open -> done | dismissed
                      |  |
                      |  +-> needs-input -> running
                      +-> not-reproducible | failed
```

`pr-open` is not terminal. It means a human now owes the PR a read. `done` and
`dismissed` are yours to set once you have.

The worker's record is the authoritative completion signal, not herdr state. herdr
classifies terminal UI, so `blocked` cannot tell a permission dialog from real work, and
secreq's gh consent is out-of-band and never reaches `blocked` at all. A child that settles
without ever recording an outcome is `failed`, but only once the startup floor has elapsed:
a child that has not reached `working` yet is indistinguishable from a dead one by status
alone, and two `review-many-prs` batches were lost to exactly that before the floor existed.

## Hazards that have already cost something

**Every worker gets its own worktree, cut from `origin/master`.** It is created with
`git worktree add`, which reads neither the host checkout's files nor its index, so somebody
else's uncommitted work in `~/repos/nx` is never at risk and never a reason to refuse. A
relaunch finds the worktree from the last attempt and picks it up if it is still on the
issue's branch.

**The session must bind to the worktree, not the host.** A Polygraph session bound to
`~/repos/nx` re-materializes in place and hard-resets whatever branch is checked out; on
2026-09-09 that destroyed 12 commits' reachability in this repo. No agent runs that reset, so
nothing reports it. Each worker checks where its session bound before it does anything else.

**Workers branch from `origin/master`, never from local HEAD.** A worktree created from
whatever HEAD happens to be silently carries the current branch's unmerged commits into the
PR. PR #35945 shipped 6 foreign commits that way.

**Worktrees get symlinked `node_modules`, not an install.** Both the root and
`packages/nx` are needed, the first to resolve `vitest` and the second to resolve nx's own
deps. The worker prompt forbids `pnpm install` in a worktree, because it would rewrite the
shared tree underneath every sibling worker.

**The repro never runs on the host.** It is a stranger's repo with arbitrary postinstall
scripts, so it goes through `tools/review-sandbox/sandbox` via `/reproduce-issue`.

## Afterwards

```bash
skbd board
herdr agent focus issue-36629      # jump into one worker's tab
polygraph session show -s <id>     # its session, PR and CI state
```

Nothing in this pipeline marks a PR ready for review or touches the issue. Both are yours.

**Worktrees clean themselves up when the task is done.** A worktree stays while its PR is
open, because review feedback and rebases need it. Once the task is finished (the PR merged or
closed and the issue closed, or the task marked done, dismissed or not-reproducible), the next
sweep removes the worktree and deletes the branch if git can see it merged or GitHub reports the
PR merged.

Nothing is forced. A worktree with uncommitted or untracked work in it is kept and named in the
sweep's output, since that would be the only copy.

```bash
skbd cleanup --dry-run     # what would go, and what is being kept and why
skbd cleanup               # do it now instead of waiting for the next sweep
```

## Configuration

Environment, all optional: `CONCURRENCY` (3), `BATCH_LIMIT` (10), `MIN_CONFIDENCE` (0.6),
`ISSUE_WORKTREE_ROOT` (`~/repos/worktrees/nx`), `SKBD_DIR` (`~/.nx-work`),
`NX_REPO_PATH` (`~/repos/nx`), `ISSUE_BASE_REF` (`origin/master`), `TICK_SECS` (30),
`SETTLE_TIMEOUT_MS` (90 min), `RESUME_TIMEOUT_MS` (24 h), `MIN_RUN_SECS` (90),
`BODY_BUDGET` (1200), `ISSUE_ASSIGNEE` (`@me`).

The unit tests cover the filters, the body sanitizer, and queue selection:

```bash
npx tsx ~/.claude/skills/work-assigned-issues/scripts/work-assigned-issues.spec.ts
```
