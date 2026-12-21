# Address the review feedback on {{task}}

Reviewers have left feedback on the pull requests below. Some of it is on GitHub. Some of it is in comments on the Linear tickets the PRs are attached to, where teammates post critiques, often ones an agent wrote. Both count as review feedback.

## 1. Collect it

{{new_feedback}}

{{sources}}

## 2. Sort it

List every distinct point before changing anything, with where it came from. Skip what is already settled: a resolved thread, a point a later commit already answers, a comment that predates the PR and is about something else. A critique an agent wrote can be wrong, so check each claim against the code before acting on it.

## 3. Answer it

For each point either make the change, with a test where the repo has tests, or decide not to and write down why. Run the checks for what you touched. Commit and push to the PR branch if you are able to. If a push is refused, report the exact command to run.

Post nothing. Do not reply on GitHub, resolve a thread, re-request a review, or comment on the Linear ticket. When a reply is worth sending, write it to a file and show it to the person you work for with `skbd preview`, as described below. Send it only if the outcome is `status=approved`.

## 4. Record it

Record each point and what you did about it with "skbd note {{task}} ...", then run "skbd set {{task}} pr-open".
