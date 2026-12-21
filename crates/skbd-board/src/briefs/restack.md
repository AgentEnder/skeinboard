Task {{task}}: the pull request under each of these has new commits. Move each onto the new tip of its base and push.

{{prs}}

Use plain git and gh for all of it. Do not run brain, /rebase-pr, /rebase-conflicting-prs, a babysit scan or a workflow. Do the work yourself in this session.
Move only the branches of the pull requests listed. The branch under each belongs to another task and its agent. Do not rebase it, push it or move it onto the default branch.

## 1. Find the base and its old tip

For each PR run "gh pr view <number> --repo {{repo}} --json number,headRefName,baseRefName,headRefOid". Its base is the head branch of the PR under it. The headRefOid is the old head used below.
Run "git fetch origin <base> <head>".
A PR has nothing to move when "git merge-base --is-ancestor origin/<base> origin/<head>" exits 0.
The old tip of the base is the commit this branch was cut from. "git merge-base --fork-point origin/<base> origin/<head>" finds it when the base was rewritten. If that prints nothing, use "git merge-base origin/<base> origin/<head>".
Check it with "git log --oneline <old tip>..origin/<head>", which must list the commits this PR adds and no others. If it lists commits of the PR underneath, the base was rewritten, and the old tip is the last of those commits.

## 2. Rebase

You are already in the task's worktree, on the branch of its pull request. Never switch branches in it. Any other listed branch gets a worktree of its own at {{worktree}}, made with "git worktree add". Reuse one that exists and is clean. If a worktree holds uncommitted changes, stop and report it.

    git rebase --onto origin/<base> <old tip>

The old tip matters. Without it git replays the base commits a second time.

Resolve each conflict by reading both sides and keeping what both meant. Never take one side whole without reading the other. If a hunk cannot be resolved with confidence, run "git rebase --abort", leave the branch as it was, and report the hunk.

## 3. Check each branch before pushing

- "git range-diff <old tip>..<old head> origin/<base>..HEAD" shows every commit carried over. A missing commit means stop.
- Build and run the tests for the files a resolution touched.

## 4. Push

    git push --force-with-lease=<branch>:<old head> origin <branch>

Run the pushes yourself. A push that sits with no output is waiting for an SSH signing approval, so give it time. If a push is refused, list the exact commands left to run and stop. Push nothing but the listed branches.

## 5. Record it

Record what moved and what you resolved with "skbd note {{task}} ...", then run "skbd set {{task}} pr-open". With nothing to move on any of them, say so in the note and stop there.
