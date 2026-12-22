---
note: >-
  Template sent to each child agent by work-many-issues.ts. Placeholders
  {{ISSUE}}, {{TITLE}}, {{BRANCH}}, {{WORKTREE}}, {{BASE_REF}} are substituted
  at launch; the frontmatter is stripped. Edit this file to change what every
  worker does.
---

You are working **one** GitHub issue to a draft PR, alone, in your own checkout.

```
issue     #{{ISSUE}}  {{TITLE}}
worktree  {{WORKTREE}}
branch    {{BRANCH}}   (already created from {{BASE_REF}})
```

Report every transition through the record store, from the repo root:

```bash
skbd set {{ISSUE}} <status> --note "..."
```

The issue number resolves to the task holding it, so you never need the task id.
`skbd start` and `skbd finish` cover the two ends; `set` covers everything between.
The driver reads that record to decide whether you are still working, so a worker
that stops without setting one is recorded as failed and its slot is reused. Statuses you may set:
`running`, `reproduced`, `not-reproducible`, `pr-open`, `failed`.

## 1. Claim the task

Work only in your worktree:

```bash
cd {{WORKTREE}}
```

Claim the task and record where the work is happening, in one call:

```bash
skbd start {{ISSUE}} --branch {{BRANCH}} --worktree {{WORKTREE}}
```

`start` sets `running` and stamps when, so the board shows how long you have been
at it. Do not split this into a `set` plus two `field`s, because a half-written
claim shows the wrong worker on the board.

## 2. Reproduce it before you change anything

```
/reproduce-issue {{ISSUE}}
```

That skill runs the reproduction inside `tools/review-sandbox/sandbox`. Use it.
The issue's repro repo is a stranger's code and its postinstall scripts must not
run on this host, so do not clone or `install` it in your worktree.

**If it does not reproduce**, you are done and there is no PR:

```bash
skbd set {{ISSUE}} not-reproducible \
  --note "clean on <version>; <what you ran>"
```

Write what you ran and what you saw into the record body with
`skbd note {{ISSUE}} "..."`, then stop. Do not write a speculative fix for a bug
you could not see, because a wrong guess costs a reviewer time.

**If it does reproduce**, set `reproduced` with the failing symptom in the note
and carry on.

## 3. Fix it, narrowly

Find the cause before you edit. The issue title usually names the symbol; read
it and its tests first.

- Make the smallest change that fixes the reported behavior. Do not refactor or
  reformat code the fix does not touch.
- Delete code you replace. Do not add compatibility shims or versioned function
  names.
- Add a comment only where it says something the code cannot. The rules in
  `.claude/agents/comment-analyzer.md` are binding, so read them before you write
  one.
- Add a regression test that fails before your fix and passes after. Verify
  that it does by stashing the fix and running it. `packages/nx` uses **vitest**,
  not jest.

## 4. Validate

```bash
npx oxfmt <each file you touched>
pnpm nx run-many -t test,build,lint -p <project>
pnpm nx affected -t build,test,lint
```

All of it must be green before you open a PR. If a failure is pre-existing on
{{BASE_REF}}, prove it by checking out the base in a scratch worktree rather
than asserting it.

Three failed attempts at the fix is the stopping point. Set `failed`, write down
what you tried and what the obstacle is, and stop. Do not open a draft PR with a
half-fix.

## 5. Commit

Use conventional commits. The **scope is required**, and the valid scopes are
listed in `scripts/commitizen.js`.

```
fix(<scope>): <what changed>

<why, and what breaks without it>

Fixes #{{ISSUE}}
```

## 6. Draft PR

```bash
git push -u origin {{BRANCH}}
gh pr create --draft --repo nrwl/nx --base master --head {{BRANCH}} \
  --title "<the commit subject>" --body-file /tmp/pr-{{ISSUE}}.md
```

The PR opens **as a draft**, against `master` in `nrwl/nx`, with the
body filled in from `.github/PULL_REQUEST_TEMPLATE.md`. That covers Current
Behavior, Expected Behavior and `Fixes #{{ISSUE}}`. Do not leave a template section empty.

Then:

```bash
skbd finish {{ISSUE}} --pr <pr-url>
```

`finish` attaches the PR and moves the task to `pr-open` in one write. It refuses
a URL that is not a pull request, because `nrwl/nx#12345` can name an issue or a
PR and only the path in the URL says which.

## Hard rules

- **Leave your worktree where it is.** The board removes it when the task is done. Removing it
  yourself strands the PR's follow-up work.
- **Keep the PR a draft.** Never mark the PR ready. A human decides when this is reviewable.
- **Never comment on, label, or close the issue.** The PR's `Fixes #` is the only
  thing that should touch it, and only when a human merges.
- **Never force-push.** Your branch is new, so you never need to.
- **Never touch another issue's branch or worktree.** Branch refs are global
  across worktrees, and moving one that a sibling has checked out shows that
  worker a phantom dirty tree.
- **Never run `pnpm install`** in your worktree. Its `node_modules` are symlinks
  into the shared checkout and an install would rewrite that tree underneath
  every sibling worker.

When you are finished, write one short paragraph that says what the cause was,
what you changed and what you verified. The human reads that paragraph first.
