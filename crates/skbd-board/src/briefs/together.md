# Work these together

The person you are working for joined other work to this task. Settle all of it
on this task's branch, in **one** draft PR. Where the brief above speaks of the
issue or the ticket, it means every one of these:

{{items}}

- What the task already holds, below, has the text or the link of each one.
  Read them all before you change anything, because one fix may settle several.
- Reproduce and check each one by itself. Give each its own commit where the
  changes are separate.
- The PR body names every one it settles, in the words given above, each on a
  line of its own.
- When one does not reproduce or cannot be fixed, finish the others. Leave that
  one out of the PR body and say why with `skbd note {{task}} "…"`. The task is
  `not-reproducible` or `failed` only when that is true of all of them.
