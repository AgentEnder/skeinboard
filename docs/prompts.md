# Prompts per repository

Skeinboard sends each agent a brief, which is a fixed set of instructions for one kind of job. The `prompts` setting adds your own instructions to those briefs, for one repo or for every repo.

Your instructions are added to the brief. They never replace it, because the brief's own steps (`skbd verdict`, `skbd set <id> pr-open`) are how the board hears that the work is done.

## The command

```text
skbd prompt [<owner/repo|*> <brief> ["text" | --file <path> | --clear]]
```

```bash
skbd prompt                                         # list what is set
skbd prompt owner/repo review "Check the changelog entry."
skbd prompt owner/repo rebase --file ~/prompts/rebase.md
skbd prompt '*' all "Write commit messages in the imperative."
skbd prompt owner/repo review --clear
skbd prompt --json                                  # the whole setting as JSON
```

The first argument is `owner/repo`, or `*` for every repo. Quote the `*` so your shell does not expand it. The second argument is a brief from the table below.

With no arguments, `skbd prompt` prints one line per entry with the repo, the brief and the first 90 characters of the text. An entry kept in a file is shown as `file <path>`.

## The briefs

| Brief           | Sent when                                                               |
| --------------- | ----------------------------------------------------------------------- |
| `all`           | every brief below                                                       |
| `work`          | "work it" on an issue, a ticket or a PR that needs a look               |
| `ci`            | "fix CI"                                                                |
| `rebase`        | a rebase                                                                |
| `address`       | review feedback from GitHub or Linear is to be answered                 |
| `review`        | any review                                                              |
| `review-mine`   | a review of your PR, which in a review loop is the agent's own work     |
| `review-theirs` | a review of anybody else's PR                                           |
| `fix`           | a review loop sends the agent to fix what a review found                |
| `start`         | a new task is started from the board, with no issue or ticket behind it |
| `ask`           | you typed what to tell the agent                                        |

"Work it" picks one of three briefs by what the card needs. A PR with a failed check takes `ci`. A PR with unanswered changes requested takes `address`. Everything else takes `work`.

A review takes two briefs. It takes `review`, and then `review-mine` for your PR or `review-theirs` for anybody else's.

## How entries are joined

Several entries can apply to one brief. Skeinboard joins them widest first, with a blank line between each:

1. `*` and `all`
2. `*` and the brief
3. the repo and `all`
4. the repo and the brief

For a review, the brief step is `review` and then `review-mine` or `review-theirs`. Repo names match without regard to case.

The joined text is added at the end of the brief under this heading:

```text
# Your instructions for this repo

These come from the person you are working for. Follow them along with the brief. Where they differ from it, they win, except that you still record the result on the task as the brief says.
```

To see which instructions a brief would take, run a dry run.

```bash
skbd spawn <id> --action review --dry-run
```

The last line of the output names the briefs and the repo, as in `with your instructions for review and review-mine in owner/repo`.

## Text and file entries

An entry is either the text itself or a file.

```bash
skbd prompt owner/repo fix "Run the unit tests for every package you touch."
skbd prompt owner/repo fix --file ~/prompts/fix.md
```

A file is read each time an agent is started, so you can edit it without running `skbd prompt` again. A path that starts with `~/` is under your home directory. Any other relative path is resolved from the directory that holds `config.json`.

`skbd prompt --file` refuses a path that does not exist. If the file is removed later, starting an agent on that brief fails with the path it looked for.

## Where they are stored

Entries are kept under `prompts` in `config.json`, which is `~/.skeinboard/config.json` unless `SKBD_DIR` names another directory. The setting is keyed by repo and then by brief.

```json
{
  "prompts": {
    "*": {
      "all": "Write commit messages in the imperative."
    },
    "owner/repo": {
      "review": "Check the changelog entry.",
      "rebase": { "file": "~/prompts/rebase.md" }
    }
  }
}
```

`skbd prompt --json` prints the same object. Clearing the last entry for a repo removes the repo, and clearing the last entry of all removes the setting. Every other setting is listed in [Settings](./settings.md).

## Worked example

Suppose `owner/repo` has a `review-pr` skill that reads a PR inside a sandbox. That suits a stranger's code. For your own PR, the branch is already on your machine, and you want the reviewer to run the tests.

```bash
skbd prompt owner/repo review "List every changed public API in the draft."
skbd prompt owner/repo review-mine "The branch is checked out in the task's worktree. Run its tests there before you judge it."
skbd prompt owner/repo review-theirs "Check that the PR links an issue. Say so in the draft when it does not."
```

A review of your PR in `owner/repo` now gets the `review` text and then the `review-mine` text. This covers every review a [review loop](./reviews.md#the-review-loop) runs, because a loop only reviews your own PR.

A review of anybody else's PR in `owner/repo` gets the `review` text and then the `review-theirs` text. It never sees the instruction to run tests.

Reviews in other repos get none of the three. To reach them, set the entry on `*`.

```bash
skbd prompt '*' review "End the draft with the three riskiest lines of the diff."
```

That text now comes first in every review, ahead of anything `owner/repo` adds.

## In the settings window

Open the settings with `cmd-,`, or **Settings…** in the Skeinboard menu, and pick **Prompts** in the sidebar.

1. Pick a repo, or every repo.
2. Press a brief to open its instructions for typing. The box takes as many lines as you need.
3. Press `cmd-enter` to save. Saving an empty box clears the entry.

The window saves through `skbd prompt`, so it writes the same `config.json`. An entry kept in a file is shown by its path and is edited in that file.
