# Prompts per repository

Skeinboard sends each agent a brief, which is a fixed set of instructions for one kind of job. The `prompts` setting adds your own instructions to those briefs, for one repo or for every repo.

Your instructions are added to the brief. They never replace it, because the brief's own steps (`skbd verdict`, `skbd set <id> pr-open`) are how the board hears that the work is done.

The briefs name no repo and no tool beyond `git`, `gh` and `skbd`. What one repo needs on top goes here. Examples are a sandbox to reproduce issues in, a required commit scope, or a service that PRs are opened through.

## Write your instructions

Open the settings with `cmd-,`, or **Skeinboard > Settings…**, and pick **Prompts** in the sidebar.

1. Pick a repo, or **every repo**. The window offers the repos the board holds work for, and it opens on your default repo.
2. Press a brief to open its instructions for typing. The box takes as many lines as you need.
3. Press `cmd-enter`, or **save**, to save. Saving an empty box clears the entry, and so does **clear**.

A brief with nothing set reads `(nothing added)`. A brief of one repo that also takes instructions set for every repo says so under its box.

An entry kept in a file is shown by its path and is edited in that file. Only a command points an entry at a file. See [From the command line](#from-the-command-line).

## The briefs

| Brief           | Sent when                                                               |
| --------------- | ----------------------------------------------------------------------- |
| `all`           | every brief below                                                       |
| `work`          | **work it** on an issue or a ticket, or **look at it** on a PR          |
| `ci`            | **fix CI**                                                              |
| `rebase`        | a rebase                                                                |
| `address`       | review feedback from GitHub or Linear is to be answered                 |
| `review`        | any review                                                              |
| `review-mine`   | a review of your PR, which in a review loop is the agent's own work     |
| `review-theirs` | a review of anybody else's PR                                           |
| `fix`           | a review loop sends the agent to fix what a review found                |
| `start`         | a new task is started from the board, with no issue or ticket behind it |
| `ask`           | you typed what to tell the agent                                        |

A card's job button picks one of three briefs by what the card needs. A PR with a failed check takes `ci`. A PR with unanswered changes requested takes `address`. Everything else takes `work`.

A review takes two briefs. It takes `review`, and then `review-mine` for your PR or `review-theirs` for anybody else's.

## How entries are joined

Several entries can apply to one brief. Skeinboard joins them widest first, with a blank line between each:

1. every repo and `all`
2. every repo and the brief
3. the repo and `all`
4. the repo and the brief

For a review, the brief step is `review` and then `review-mine` or `review-theirs`. Repo names match without regard to case.

The joined text is added at the end of the brief under this heading:

```text
# Your instructions for this repo

These come from the person you are working for. Follow them along with the brief. Where they differ from it, they win, except that you still record the result on the task as the brief says.
```

## Worked example

Suppose `owner/repo` has a `review-pr` skill that reads a PR inside a sandbox. That suits a stranger's code. For your own PR, the branch is already on your machine, and you want the reviewer to run the tests.

In **Prompts**, pick `owner/repo` and write three briefs.

| Brief           | Instructions                                                                               |
| --------------- | ------------------------------------------------------------------------------------------ |
| `review`        | List every changed public API in the draft.                                                |
| `review-mine`   | The branch is checked out in the task's worktree. Run its tests there before you judge it. |
| `review-theirs` | Check that the PR links an issue. Say so in the draft when it does not.                    |

A review of your PR in `owner/repo` now gets the `review` text and then the `review-mine` text. This covers every review a [review loop](./reviews.md#the-review-loop) runs on your own PR.

A review of anybody else's PR in `owner/repo` gets the `review` text and then the `review-theirs` text. It never sees the instruction to run tests.

Reviews in other repos get none of the three. To reach them, pick **every repo** and write the `review` brief there, for example "End the draft with the three riskiest lines of the diff." That text now comes first in every review, ahead of anything `owner/repo` adds.

## Where they are stored

Entries are kept under `prompts` in `config.json`, which is `~/.skeinboard/config.json` unless `SKBD_DIR` names another directory. The setting is keyed by repo and then by brief. `*` is every repo.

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

Clearing the last entry for a repo removes the repo, and clearing the last entry of all removes the setting. Every other setting is listed in [Settings](./settings.md).

## From the command line

`skbd prompt` writes the same setting. It also does two things the settings window cannot. It keeps an entry in a file, and a dry run shows which instructions a brief would take.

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

The first argument is `owner/repo`, or `*` for every repo. Quote the `*` so your shell does not expand it. The second argument is a brief from the table above.

With no arguments, `skbd prompt` prints one line per entry with the repo, the brief and the first 90 characters of the text. An entry kept in a file is shown as `file <path>`.

### File entries

A file is read each time an agent is started, so you can edit it without running `skbd prompt` again. A path that starts with `~/` is under your home directory. Any other relative path is resolved from the directory that holds `config.json`.

`skbd prompt --file` refuses a path that does not exist. If the file is removed later, starting an agent on that brief fails with the path it looked for.

### See what a brief would take

```bash
skbd spawn <id> --action review --dry-run
```

The last line of the output names the briefs and the repo, as in `with your instructions for review and review-mine in owner/repo`.
