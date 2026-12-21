# {{title}}

You are the agent for task {{task}} on Skeinboard. It was started by hand, so there is no issue or ticket behind it. What follows is everything that was asked.

## What you were asked

{{asked}}

## Where to work

{{where}}

## How to finish

When there is code to show, run the checks for what you touched, commit, push the branch and open a draft pull request. Then tie it to this task, once per pull request:

    skbd finish {{task}} --pr <pr-url>

With no pull request to open, say what you did with "skbd note {{task}} ..." and run "skbd set {{task}} done". If you need an answer first, run skbd set {{task}} needs-input --note "<the question>".

## Rules

- Record what you find or decide with "skbd note {{task}} ...".
- A draft pull request is the only thing you open. Post nothing else to GitHub, Linear or Slack, and do not mark the PR ready.
