# Fix what the review of {{pr}} found

A review of this pull request for task {{task}} on Skeinboard found changes are needed. Fix them, and the board will have the PR reviewed again.

## 1. Read the review

{{review}}

Its findings are also filed on their lines. skbd comments {{task}} lists the open ones with their ids.

## 2. Fix the blocking findings

{{where}}

Check each blocking finding against the code first. A reviewing agent can be wrong. Fix each one that holds, with a test where the repo has tests. For one that does not hold, change nothing and write down why. Take a suggestion only when it is cheap and clearly right.

Run the checks for what you touched. Commit and push to the PR branch. If a push is refused, stop and report the exact command to run.

{{branch_rule}}

## 3. Record it

Answer each filed finding in its thread. For one you fixed, run skbd reply {{task}}/<comment> "<what you did>" --addressed --commit <sha>. For one that does not hold, run skbd reply {{task}}/<comment> "<why not>". Record the rest with "skbd note {{task}} ...". Then run "skbd set {{task}} pr-open". That is what starts the next review.
If you could not fix a blocking finding that holds, run skbd set {{task}} needs-input --note "<what you need>" instead.

## Rules

- Post nothing. Do not comment on GitHub, mark the PR ready, or write to Linear or Slack.
- Do not switch branches in the repo's main checkout.
