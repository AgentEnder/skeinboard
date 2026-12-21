Task {{task}}: get these pull requests rebased and pushed.

{{prs}}

Use plain git and gh for all of it. Do not run brain, /rebase-pr, /rebase-conflicting-prs, a babysit scan or a workflow. Do the work yourself in this session.

## 1. Map the stack

For each PR run "gh pr view <number> --repo {{repo}} --json number,author,headRefName,baseRefName,headRefOid,mergeable,mergeStateStatus".
A PR whose base is not the default branch is stacked. Find the PR under it with "gh pr list --repo {{repo}} --state open --head <its base> --json number,author,headRefName,baseRefName,headRefOid", and keep going down until a base is the default branch.
Find the PRs above with "gh pr list --repo {{repo}} --state open --base <a head in the stack> --json ...", and keep going up.
Write the stack down bottom first, with each branch and its current tip. Those tips are the old tips used below.

## 2. Find where the conflict is

Run "git fetch origin <default branch> <every branch in the stack>". Then trial-merge, which changes nothing:

    git merge-tree --write-tree --name-only origin/<base> origin/<head>

Run it for every PR in the stack twice, once against its own base and once against the default branch. A conflict lists files and exits 1.
GitHub reports a stacked PR as conflicting when it conflicts with the default branch, even if it sits cleanly on its own base. A PR that is clean against its base and conflicts with the default branch needs the whole stack moved onto the default branch.

The trial merges tell you where to expect conflicts. They do not decide whether to rebase. You were asked to rebase, so rebase even when every trial merge is clean.
The one exception is a stack with nothing to move: the lowest branch already contains the tip of origin/<default branch>, and every branch above contains the tip of its base. Then say so, record it with "skbd note {{task}} ...", run "skbd set {{task}} pr-open" and stop.

## 3. Restack, bottom first

Start at the lowest branch that does not contain the tip of its base, and move every branch above it too. The stack ends up on the current tip of the default branch.
You are already in the task's worktree, on the branch of its pull request. Never switch branches in it. Any other branch in the stack gets a worktree of its own at {{worktree}}, made with "git worktree add". Reuse one that exists and is clean. If a worktree holds uncommitted changes, stop and report it.
Rebase the listed PRs whoever authored them. Somebody else's PR on this list was put there on purpose.
A PR from a fork has its branch in the author's repository. "gh pr view <number> --repo {{repo}} --json isCrossRepository,headRepositoryOwner,headRepository" names it. Add that repository as a remote if it is not one, then fetch from it and push to it wherever these steps say origin for that branch.

The lowest branch rebases with "git rebase origin/<default branch>". Each branch above it rebases with:

    git rebase --onto <new tip of its base> <old tip of its base>

The old tip matters. Without it git replays the base commits a second time.

Resolve each conflict by reading both sides and keeping what both meant. Never take one side whole without reading the other. If a hunk cannot be resolved with confidence, run "git rebase --abort", leave every branch as it was, and report the hunk.

## 4. Check each branch before pushing

- "git range-diff <old base>..<old tip> <new base>..<new tip>" shows every commit carried over. A missing commit means stop.
- Build and run the tests for the files a resolution touched.

## 5. Push, bottom first

    git push --force-with-lease=<branch>:<old tip> origin <branch>

Run the pushes yourself. A push that sits with no output is waiting for an SSH signing approval, so give it time. If a push is refused, list the exact commands left to run and stop. Push nothing but the branches in this stack.

## 6. Record it

Record what moved and what you resolved with "skbd note {{task}} ...", then run "skbd set {{task}} pr-open".
