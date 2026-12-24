# The review pane

The review pane shows a task's changes in a tab of the board. You read the diff there, comment on it, talk to the task's agent about it, and post the review to GitHub.

![A pull request in the review pane. The changed files are on the left, a comment thread is under a line of the diff, and the chat is on the right.](../docs-site/public/pictures/pane.jpg)

Open it with **open review** in a [card's menu](./board.md#the-card-menu), in the task's details, on a card of the [review board](./reviews.md#the-review-board), or in the [inbox](./inbox.md). A task needs an open PR or a worktree. Each task has one tab, and opening it again brings that tab to the front.

The pane has three parts. The files are on the left, the source is in the middle, and the chat is on the right. Drag the lines between them to resize them. Close a tab with its close button, a middle click or `cmd-w`. A pane you close comes back to the same file and line, with what you had typed. Tabs left open are still there when the board starts again.

## Two versions of the changes

**pushed changes** is the PR as GitHub has it. **local changes** is the task's worktree, with commits that are not pushed and edits that are not committed. The pane opens on local changes when they are ahead of the PR or there is no PR, and on pushed changes otherwise. Both are compared with the PR's base branch. With no PR, that is the branch the work was cut from.

Reading a PR makes no worktree. The board fetches the PR's commits into the repo's checkout and reads the files from there.

Beside the switch, the pane says how the worktree stands.

| Mark             | Meaning                                |
| ---------------- | -------------------------------------- |
| `↑2`             | two commits are not pushed             |
| `↓1`             | the PR has a commit the worktree lacks |
| a pencil and `3` | three files have uncommitted edits     |

**push** sends the commits that are not pushed. **mark ready** takes your draft PR out of draft.

Press the PR's name in the header to open it on GitHub, copy its link or its branch name, see its task's details, or refresh it from GitHub.

## Walk a stack

A PR whose base is another open PR's branch is stacked on it. The pane then shows where the PR is in its stack, such as **2 of 4**, counted from the bottom.

- `↓` and `↑` beside the count go to the PR below and the PR above.
- Press the count for the whole stack, with the top first. Press a PR to go to it.

The tab goes with you, so a walk through a stack stays in one tab. Hold `cmd` as you press to open the PR in a tab of its own. A PR whose task already has a tab opens there.

The stack holds the PRs that have a task on your board. To add one that is missing, [review it from its link](./board.md#keyboard) or make a task for it.

## Read the source

- Click a file to show it. Click a folder to close or open it. A number on a file counts its open comments, and a check means an agent has addressed all of them.
- **with comments** above the files leaves only the files with an open comment, and the count of files beside it brings the rest back. `j` and `k` keep to the files that are left.
- `cmd`-click a name to look for it in the whole repository, at the version on screen. Likely definitions come first. A file outside the changes opens read-only.
- A file named in a comment or in the chat is a link. Press it to open the file, at its line when one is given, and `cmd-[` to come back. A short name such as `limits.rs:12` works when it can only mean one file, or only one the PR changes.
- The columns icon shows the two sides next to each other. The wrap icon folds long lines instead of running them off the side.
- The commit you are reading is beside the file name. Press it to copy the whole SHA.
- A renamed file has its old and new paths above it, with the part that differs marked. One that was only renamed shows its whole text.
- `‹` and `›` beside the file's name go back and forward through where you have been.

### Mark what you have read

The box in the bar over the source marks the file as read, and so does `r`. A box appears on a row of the file list under the pointer, and the one on a folder marks every changed file in it. Point at a change and press the tick at the right of its top line to mark only that change. One that is read keeps its tick. A new or deleted file is all one change, so it has only the box. Press a box or a tick again to take the mark off.

A file is read when all its changes are. It fades in the list, and a folder closes once everything in it is read. You can still open one.

A commit that alters a change makes that change unread again, and its file with it. A rebase that leaves your changes as they were leaves the marks.

### Find text

`cmd-f` searches the file on screen. `enter` goes to the next match and `shift-enter` to the last one, and a match inside folded lines opens them. In the changes, removed lines are searched too.

`cmd-shift-f` searches every file in the repository, at the version on screen. The files the PR changes come first. The arrow keys move through the list and `enter` opens the line, with the list still there for the next one.

What you have selected is filled in. Upper and lower case count as the same until you type a capital. `esc` closes the box.

The pane colors TypeScript, JavaScript, JSON, Rust, Markdown, YAML, TOML, HTML, CSS, Bash, Kotlin, Java, C#, Go and Python. Other files show as plain text. It starts no language server.

When an agent edits a file, only that file is read again. The source stays on the same code, and a comment you are typing keeps its text and the cursor.

## Comment

Press the **+** beside a line to comment on it, or hold it and drag up or down to take in more lines. You can also drag over the text, or over the line numbers, and press `c`. Use the comment icon above the source for the whole file. Right-click a file or a folder in the tree to comment on it.

Type `@` in a comment, a reply or a message to name a file. The list has the files whose path has what you type in it, with the ones the PR changes first. `@src/lim` looks from the root of the repository, and `@./lim` or `@../lim` looks from the folder of the open file. Choose with the arrows and press `enter` or `tab`, or `escape` to shut the list. The path goes in from the root of the repository either way, and becomes a link.

Every open thread has a box under it for your reply. `escape` leaves the box and keeps what you typed.

A new comment has two buttons, and so does a reply to a thread on GitHub. `cmd-enter` presses the first one.

| The changes                   | First             | Second            |
| ----------------------------- | ----------------- | ----------------- |
| your PR, or a task with no PR | **ask agent**     | **add to review** |
| somebody else's PR            | **add to review** | **ask agent**     |

**ask agent** sends the comment to the task's agent now. **add to review** keeps it for GitHub and tells the agent nothing. You can change either one later from the comment, and one comment can do both. What an agent answers is never posted.

A comment stays with its code. When lines move, it moves with them. When its file is renamed, it goes to the new name. When its own lines change it is marked **changed since**, and **show original** shows the code it was written on beside the code that is there now. When its lines are deleted it moves to the top of the file with the old code.

### Suggest an edit

Select lines and press `e`. The box starts from the code as it is now. Change it, and pick what to do with it.

![A suggested edit under a line of the diff, with its buttons](../docs-site/public/pictures/pane-suggest.jpg)

- **apply** writes it to the worktree as one commit. It waits while an agent is working there, and makes the worktree when there is none.
- **ask agent** sends it to the agent as the change you want.
- **add to review** posts it as a GitHub suggestion.

A PR that takes no push from you has no **apply**.

## Talk to the agent

The chat lists every thread and every message to the task's agent, with the newest at the bottom. Press a thread to go to its code, and `cmd-[` to go back. The box at the bottom replies to the open thread. With no thread open it sends the agent a message.

The agent answers in the thread. It can also change the code, as one commit for each comment. The thread links to the commit, and **undo** takes back that commit alone. Nothing is pushed until you press **push**. The [review loop](./reviews.md#the-review-loop) and **fix CI** still push by themselves.

An agent marks a comment **addressed** when it has dealt with it. Only you resolve one. If you reply instead, it is no longer addressed until the agent says so again.

**agent** over the chat opens the agent's terminal over the pane, where you can watch it work and type to it. It has a tab for each of the task's agents. `esc` closes it, and `shift-esc` sends the agent an escape. An agent in another multiplexer is brought up there.

A comment waits while the agent has a question for you, because typed text would answer the question.

On a PR that takes no push from you, the agent answers and suggests, and edits nothing.

## Findings and GitHub threads

An agent that reviews the PR files each finding on its lines. A finding is not part of your review until you press **add to review**, which opens its text so that you can edit it first. You can also ask the agent about it, or resolve it.

Threads from other people on the PR show on their lines, and are read again on each [sweep](./scan.md). A reply you write joins your review. **resolve** on such a thread resolves it on GitHub at once. Resolved and outdated threads start folded. An agent can draft a reply, and only you can add it to the review.

The first message in such a thread is marked **GitHub**, and the replies after it are on GitHub too unless a mark says otherwise. A reply that only you and the agent can see also has a colored edge.

| Mark              | Who can see it                                 |
| ----------------- | ---------------------------------------------- |
| **GitHub**        | everyone on the PR                             |
| **in review**     | you, until you post the review                 |
| **sent to agent** | you and the agent                              |
| **not on GitHub** | you and the agent. This is the agent's answer. |

## Post the review

**post review** shows everything before it goes out.

![The post review window, with one comment in the review and two findings that are not included](../docs-site/public/pictures/pane-look.jpg)

- The comments and replies that will be posted. One whose lines are not in the PR's diff goes into the summary with its file and line. One on lines that are not pushed yet is held back.
- The findings that are not included. Add one from here, or leave it out.
- The findings you resolved.
- The summary, which starts empty.
- **approve**, **request changes** or **comment**. It starts from the agent's verdict. GitHub takes only a comment on your own PR.

**post** sends it as one review, so the author gets one notification.

## Create the PR

A task with a worktree and no PR has **create PR**. The task's agent writes the title and the description from the repo's template, and you edit them. With no agent, they start from the commit messages and the template. **draft** is ticked at first. **create** pushes the branch, opens the PR and ties it to the task.

## Keys

| Key                   | Does                                     |
| --------------------- | ---------------------------------------- |
| `cmd-[` `cmd-]`       | go back, go forward                      |
| `alt-up` `alt-down`   | go up or down the stack                  |
| `j` `k`               | next file, last file                     |
| `n` `p`               | next change, last change                 |
| `cmd-f` or `/`        | find in this file                        |
| `cmd-g` `shift-cmd-g` | next match, last match                   |
| `cmd-shift-f`         | find in every file                       |
| `r`                   | mark the file as read, or as unread      |
| `w`                   | wrap long lines, or stop                 |
| `c`                   | comment on what is selected              |
| `e`                   | suggest an edit of the selected lines    |
| `cmd-enter`           | send what is typed                       |
| `esc`                 | clear the selection, or close the thread |
| `cmd-w`               | close the review                         |

## From the command line

Agents use these commands, and a script can too. The [CLI reference](./cli-reference.md) has every flag.

```bash
skbd comments <id>                                              # the open comments, with their ids
skbd comment <id> src/a.rs:10-14 "this can fail" --blocking     # file a finding
skbd reply <id>/<comment> "it returns early now" --addressed    # answer in a thread
```

Comments are kept in the store, one file for each task, under `comments`.
