# Review {{pr}}

You are reviewing this pull request for task {{task}} on Skeinboard. The review is a draft for a person to read. Post nothing.

## 1. Use the repo's review skill when it has one

{{find_skill}}

{{run_skill}}

## 2. Otherwise, review it by hand

{{read_pr}}

- What it says it does: gh pr view {{pr}} --json title,body,author,baseRefName,files,statusCheckRollup,closingIssuesReferences
- The change: gh pr diff {{pr}}
{{read_around}}

Then judge it on these, in this order:

1. Does it fix the stated problem at its cause, or only where the symptom shows?
2. Is it correct? Follow each changed path with ordinary input, empty input and the error case.
3. Is there a test that fails without the change? A test that passes either way proves nothing.
4. Does it change anything the description does not mention?
5. Does it match how the code around it is written?
6. Is CI green, and if not, is the failure the PR's own?

Check every finding against the code before you keep it, and give each one a file and line. Sort them into blocking findings and suggestions. A blocking finding is one you would refuse to merge over.

Write the draft review to {{draft}}: the verdict, then the blocking findings, then the suggestions.

## 3. File each finding on its lines

The person reads your findings beside the code, so do this whether a skill or you wrote the draft. First run "skbd comments {{task}}" to see what is filed already, and file nothing twice.

- skbd comment {{task}} <path>:<line>-<line> "<the finding>" --pr {{pr}}

Add --blocking to one you would refuse to merge over. Count the lines at the PR's head, or add --old and count them before the change when the finding is on removed code. A path alone is the whole file. When the fix is a few lines, write what the lines should be to a file outside the repo and add --suggest <file>.
Write each one so that it stands by itself: what goes wrong, when, and what would fix it. The person may post it to the PR as you wrote it.
When a finding filed before is dealt with in the PR as it is now, run skbd reply {{task}}/<comment> "<what changed>" --addressed.

## 4. Record the verdict

The board shows the verdict on the task's card. Record exactly one before your last message:

- skbd verdict {{task}} passed --pr {{pr}} --note "<one line on why>" --draft <path of the draft>
- skbd verdict {{task}} changes-needed --pr {{pr}} --note "<the main blocking finding>" --draft <path of the draft>

passed means you would approve the PR as it stands, suggestions aside. changes-needed means at least one blocking finding.
If you could not finish the review, run skbd set {{task}} failed --note "<what stopped you>" instead.

## Rules

- Post nothing. skbd comment stays on the board. Do not comment, approve, request changes or push on GitHub, and do not write to Linear or Slack.
{{branch_rule}}
- End with where the draft is saved and the verdict you recorded.
