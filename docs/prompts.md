# Prompts per repository

Skeinboard sends each agent a brief, which is a set of instructions for one kind of job. Each brief is written from a template. The `prompts` setting changes those templates for every repo, and adds to a brief or replaces it for one repo.

The board's own templates name no repo and no tool beyond `git`, `gh` and `skbd`. What one repo needs on top goes in that repo's entries. Examples are a sandbox to reproduce issues in, a required commit scope, or a service that PRs are opened through.

A brief's own steps (`skbd verdict`, `skbd set <id> pr-open`, `skbd finish`) are how the board hears that the work is done. A template or a replacement that drops them leaves the task looking unfinished, so keep them when you rewrite one.

## Write your instructions

Open the settings with `cmd-,`, or **Skeinboard > Settings…**, and press **Prompts** in the sidebar. The sidebar unfolds in two steps.

1. **Prompts** lists **every repo** and then each repo the board holds work for. A number beside a repo counts its entries.
2. A repo lists its briefs. A brief with an entry carries a dot.
3. A brief opens in a code editor, with the path of its file above the text.

What the editor holds depends on where the brief is.

- Under **every repo**, a brief opens on its template. It starts as the board's own. Change it and save, and every repo's brief is written from yours. **reset** goes back to the board's own. The briefs `all`, `work` and `review` have no template. They hold instructions that are added to several briefs.
- Under a repo, the editor holds that repo's instructions, and the brief they apply to is shown above it. **extend** adds your text after the brief, and it is what a new entry does. **replace** uses your text in place of the brief. Press **hide** to give the editor the whole pane.

The line under the editor lists the brief's fields. See [Fields](#fields).

Press `cmd-s`, or **save**, to save. Leaving the editor saves too, whether you press another brief, another section or `esc`. **revert** puts back what was read from the file. Saving an empty editor clears the entry, and so does **clear**.

Pressing a repo shows all its briefs in one list, each with the file it is kept in when it has one. Each entry in the list has its own **clear**. A brief of one repo that also takes instructions set for every repo says so above its editor.

An entry whose file is gone is marked in red, in the sidebar, in the list and above the editor. Open it and save to make the file again, or press **clear** to take the entry out.

## The briefs

| Brief           | Sent when                                     | Template |
| --------------- | --------------------------------------------- | -------- |
| `all`           | added to every brief below                    | no       |
| `work`          | added to `issue`, `ticket` and `pr`           | no       |
| `issue`         | **start work** on an issue                    | yes      |
| `ticket`        | **start work** on a ticket                    | yes      |
| `pr`            | **look at PR** on a PR                        | yes      |
| `ci`            | **fix CI**                                    | yes      |
| `rebase`        | a rebase                                      | yes      |
| `restack`       | the PR under a stacked one has new commits    | yes      |
| `address`       | review feedback is to be answered             | yes      |
| `review`        | added to `review-mine` and `review-theirs`    | no       |
| `review-mine`   | a review of your PR                           | yes      |
| `review-theirs` | a review of anybody else's PR                 | yes      |
| `fix`           | a review loop sends the agent to fix findings | yes      |
| `start`         | a new task is started from the board          | yes      |
| `ask`           | you typed what to tell the agent              | yes      |

A card's job button picks its brief by what the card needs. A PR with a failed check takes `ci`. A PR with unanswered changes requested takes `address`. Everything else takes `work` and then `issue`, `ticket` or `pr`.

A review takes `review`, and then `review-mine` for your PR or `review-theirs` for anybody else's.

## How a brief is put together

Skeinboard starts from the brief's template. That is the entry under every repo named for the brief, or the board's own when there is none.

It then goes through the other entries that apply, widest first:

1. every repo and `all`
2. every repo and the wide brief, which is `work` or `review`
3. the repo and `all`
4. the repo and the wide brief
5. the repo and the brief

An entry set to **extend** is added. An entry set to **replace** is used in place of the brief, and it drops everything before it in the list. Entries after it are still added. Repo names match without regard to case.

What was added goes at the end of the brief under this heading:

```text
# Your instructions for this repo

These come from the person you are working for. Follow them along with the brief. Where they differ from it, they win, except that you still record the result on the task as the brief says.
```

## Fields

A template names the values the board fills in as `{{name}}`. Every entry may use the fields of the brief it applies to, so a repo's replacement can name `{{task}}` too. A name the brief has no value for is left as it is written.

Every brief has `{{task}}`, the task's id. The others differ by brief, and the settings window lists them under the editor. Some hold a whole passage that the board writes from the task, such as `{{where}}` for where the agent works, `{{prs}}` for the list of pull requests, and `{{new_feedback}}` and `{{sources}}` for the feedback to address.

A field with nothing in it leaves no gap: three or more line breaks in a row are written as one blank line.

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

Reviews in other repos get none of the three. To reach them, pick **every repo** and write the `review` brief there, for example "End the draft with the three riskiest lines of the diff." That text is now added to every review, ahead of anything `owner/repo` adds.

## Where they are stored

Every entry is a file. The `prompts` setting in `config.json` names the file for each repo and brief, and `*` is every repo. `config.json` is `~/.skeinboard/config.json` unless `SKBD_DIR` names another directory.

```json
{
  "prompts": {
    "*": {
      "all": { "file": "prompts/every-repo/all.md" },
      "rebase": { "file": "prompts/every-repo/rebase.md" }
    },
    "owner/repo": {
      "review": { "file": "prompts/owner/repo/review.md" },
      "rebase": { "file": "~/prompts/rebase.md", "replace": true }
    }
  }
}
```

Here `*` and `rebase` is the template every repo's rebase is written from, and `owner/repo` uses its own text in place of it.

A new entry is kept in `prompts/<owner>/<repo>/<brief>.md` beside `config.json`, or in `prompts/every-repo/<brief>.md` for every repo. An entry that already names a file keeps it, so saving writes to that file.

A file is read each time an agent is started, so you can edit it in any editor. A path that starts with `~/` is under your home directory. Any other relative path is resolved from the directory that holds `config.json`. If a file is removed, starting an agent on that brief fails with the path it looked for.

Clearing an entry deletes its file when the board made it, and leaves a file you named yourself. Clearing the last entry for a repo removes the repo, and clearing the last entry of all removes the setting. Every other setting is listed in [Settings](./settings.md).

## From the command line

`skbd prompt` writes the same setting and the same files. It also points an entry at a file of your own, and a dry run shows which instructions a brief would take.

```text
skbd prompt [<owner/repo|*> <brief> ["text" | --file <path> | --replace | --extend | --clear]]
```

```bash
skbd prompt                                         # list what is set
skbd prompt owner/repo review "Check the changelog entry."
skbd prompt owner/repo rebase --file ~/prompts/rebase.md
skbd prompt owner/repo rebase --replace             # use it in place of the brief
skbd prompt owner/repo rebase --extend              # add it to the brief again
skbd prompt '*' all "Write commit messages in the imperative."
skbd prompt '*' rebase --file ~/prompts/rebase-template.md
skbd prompt owner/repo review --clear
skbd prompt --json                                  # the whole setting as JSON
```

The first argument is `owner/repo`, or `*` for every repo. Quote the `*` so your shell does not expand it. The second argument is a brief from the table above.

With no arguments, `skbd prompt` prints one line per entry with the repo, the brief and `file <path>`, or `replaces <path>` for an entry used in place of the brief.

`--replace` and `--extend` go with the text or change an entry that is already there. `--replace` is refused for `*`, because an entry there is the template already.

Text given on the command line is written into the entry's file. `--file` points the entry at another file, and refuses a path that does not exist.

### See what a brief would take

```bash
skbd spawn <id> --action review --dry-run
```

The last line of the output names the briefs and the repo, as in `with your instructions for review and review-mine in owner/repo`.
