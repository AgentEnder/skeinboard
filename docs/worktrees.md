# Worktrees and new tasks

An agent that changes code works in its task's git worktree, so several tasks can be in progress in one repo at once. Skeinboard makes the worktree when a job needs one and removes it once the task is finished. You tell it once where your repos are.

## Tell Skeinboard where your repos are

Open the settings window with `cmd-,` and pick **Repos**. If your clones sit side by side in one directory, set `reposDir` to that directory and you are done.

| Setting        | What it is                                                   | Without it                                      |
| -------------- | ------------------------------------------------------------ | ----------------------------------------------- |
| `reposDir`     | the directory your repos are in, each at `<reposDir>/<repo>` | a repo not named in `checkouts` has no checkout |
| `checkouts`    | a map from `owner/repo` to that repo's main checkout         | `reposDir` is used                              |
| `worktreeRoot` | where worktrees are made, at `<worktreeRoot>/<repo>/<name>`  | `<store>/worktrees`                             |

Press `reposDir` or `worktreeRoot` to type a path, and press `enter` to save. `<repo>` is the repo's name without its owner. `checkouts` wins over `reposDir` for a repo it names, and you edit it through the list below those settings.

### The checkouts list

The **Checkouts** list shows each repo with its main checkout and its base, which is the ref new work is cut from. It holds the repos you have set, the repos the board has work for, and the checkouts Skeinboard found on this machine.

![The Repos section of the settings, with three checkouts that were found](../docs-site/public/pictures/checkouts.jpg)

- **use** makes a checkout that was found the repo's main one.
- **choose…** opens a picker, where you name any other directory.
- Press the ref beside **base** to pin another one. Save it empty to take the pin away.
- **forget** takes the repo out of `checkouts`, with the ref it pins.

A path marked `(found)` is a suggestion and is not in use until you press **use**.

### When a job finds no checkout

A job that finds no checkout of its repo fails and says so. Press **choose checkout…** on the failure to open the picker, and run the action again afterwards. The picker opens on a checkout of the repo when Skeinboard found one, so the usual answer is one press of `enter`.

Skeinboard finds a checkout by its git remotes. It looks one and two levels under `reposDir`, beside the checkouts you have named, and in `~/repos`, `~/code`, `~/src`, `~/dev`, `~/Developer`, `~/projects`, `~/work` and `~/git`. For a clone anywhere else, type its path in the picker. `tab` opens the selected directory, and `option-backspace` goes up one.

## Start a task with no issue behind it

Press **+ new task** in the header. `n`, `cmd-n` and **Board > New Task…** open the same dialog.

![The new task dialog, with two of three repos picked](../docs-site/public/pictures/new-task.jpg)

1. Type what the agent should do. It can run to several lines. The first line becomes the task's title, and all of it goes to the agent.
2. Press `tab` and type to find the repos the agent needs a worktree in. A repo with no checkout on this machine is taken when you type `owner/repo` in full. The repo in `github.defaultRepo` starts picked. With no repo picked, the agent gets no worktree and starts in your home folder.
3. Press `cmd-enter`, or **start**. `esc` cancels.

A repo is offered when it has a checkout on this machine and is your default repo, is named in `checkouts` or has work on the board.

The task's id is `t-` and a slug of its title, as in `t-tidy-the-widget`. Each repo you picked gets a worktree on a new branch, `skbd/tidy-the-widget`, and the agent's terminal opens in the first one. With agents off, the dialog makes the task and its worktrees and starts nothing.

### How its pull request joins the task

The agent is told to open a draft PR and tie it to the task with `skbd finish <id> --pr <url>`. From then on, sweeps keep the task up to date like any other.

A sweep can see the new PR before the agent reports it, and it makes a second task for that PR. The task you started then takes the PR over, and the second one is dismissed with the note `merged into <id>`. When the second task already has an agent or is finished, `finish` stops and says which task holds the PR.

## Pick the repos when work starts

**start work** on an issue or a ticket asks which repos the work needs before it starts the first agent. Type part of a repo's name and press `enter` to add it. A repo that is not listed can be typed in full, as `owner/repo`.

| Task                 | Picked to begin with                         | What you can change                   |
| -------------------- | -------------------------------------------- | ------------------------------------- |
| a GitHub issue       | the issue's repo, which is always first      | add other repos, never remove it      |
| a Linear ticket only | `github.defaultRepo`, when it has a checkout | pick any repos, in any order, or none |

The next box picks [related tasks](./agents.md#work-several-tasks-in-one-pr) to settle in the same PR. The last one takes instructions for the agent, for anything the issue does not say. Both are optional. Press `tab` to move between the boxes, and `cmd-enter` in any of them to start.

Every repo picked gets a worktree on the same branch, and the agent starts in the first. For a ticket with no repo picked, the agent starts in the main checkout of your default repo, works out where the ticket belongs and cuts a worktree there. It records that worktree on the task with `skbd start`.

The dialog does not open for a task that already has a worktree or an agent.

## How a task gets its worktree

A job that changes code runs in the task's worktree. That covers issue work, a CI fix, review feedback and a rebase. A task has one worktree in a repo, and every agent on the task shares it.

Skeinboard picks the directory in this order.

1. A worktree of the repo that already has the branch checked out. This can be your main checkout, because git refuses to check a branch out twice. The branch is the open PR's when the task has one, so a PR stacked on the task's own branch is worked in the worktree that holds the PR.
2. The worktree the task records, when it still exists.
3. A new worktree at `<worktreeRoot>/<repo>/<name>`.

What the task holds decides the name and what is checked out.

| The task holds                         | Name                             | Checked out                                   |
| -------------------------------------- | -------------------------------- | --------------------------------------------- |
| an open PR of yours                    | the PR's branch, with `/` as `-` | the PR's branch, tracking the remote it is on |
| an open PR you cannot push to          | `pr-<number>`                    | the PR's head, on no branch                   |
| no open PR, and a branch on its record | the branch, with `/` as `-`      | that branch, cut from the base when it is new |
| no open PR, and a GitHub issue         | `fix-issue-<number>`             | `fix/issue-<number>`, cut from the base       |

Skeinboard fetches what the new worktree needs before it makes one. If the fetch fails, the job stops, no agent starts, and the card shows what git said. A directory already at the new path that is not the task's worktree stops the job too.

The main checkout's `node_modules` is linked into the new worktree, so nothing is installed twice. A PR you cannot push to gets no link, because its code could then write into your checkout.

### The base new work is cut from

A new branch starts from the repo's base and never from what your checkout happens to be on. The base is the ref you pinned in the **Checkouts** list. With none pinned, it is the first of these the checkout has:

1. `origin/HEAD`, the remote's default branch
2. `origin/main`
3. `origin/master`
4. the local `main`
5. the local `master`

### A review makes no worktree

A review runs in the task's worktree when there is one and it is on the PR's branch. Otherwise the agent starts in the repo's main checkout and is told to read the PR through `gh`, and not to check it out there. A job you typed yourself makes no worktree either.

A fix that follows a review changes code, so it makes the worktree, and later reviews of the task run in it.

## Tasks that span several repos

A task can have a worktree in each of several repos. You get that by picking several repos when you start it. An agent that finds out later that it needs another repo runs `skbd worktree <id> --repo <owner>/<repo>`, which makes the worktree, records it on the task and prints its path.

The task's record lists them under `worktrees`. `worktree` is the one the agent's terminal opens in.

```yaml
branch: skbd/tidy-the-widget
worktree: /Users/you/worktrees/api/skbd-tidy-the-widget
worktrees:
  - repo: owner/api
    path: /Users/you/worktrees/api/skbd-tidy-the-widget
  - repo: owner/web
    path: /Users/you/worktrees/web/skbd-tidy-the-widget
```

## Clean up finished tasks

You do nothing. Every sweep closes the agent terminals of finished tasks and then removes their worktrees. A task is finished when it sits in the done drawer, and [the board](./board.md) says what puts it there.

### Agent terminals

A terminal whose agent is still working is left for a later sweep. A terminal you adopted, or one an unfinished task still uses, stays open. The same pass closes agents that have sat idle too long, as [Agents](./agents.md#idle-agents-are-closed) describes.

### Worktrees

Skeinboard forces nothing, so work you have not committed is safe.

- A worktree with uncommitted or untracked changes is kept. Commit or discard them, and the next sweep removes it.
- The repo's main checkout is never removed.
- A worktree that an unfinished task also uses is kept for that task.
- A directory that git does not list as a worktree of the repo is left alone.

Once the worktree is gone, its branch is deleted if git sees it as merged or GitHub reports the task's PR as merged. Any other branch is kept.

To see which worktrees were kept and why, run `skbd cleanup --dry-run`.

## From the command line

The [CLI reference](./cli-reference.md) has every flag.

### Settings

```bash
skbd config set reposDir ~/repos
skbd config set worktreeRoot ~/worktrees
skbd config checkout owner/repo ~/code/repo    # name one repo's main checkout
skbd config base owner/repo origin/next        # pin its base. --unset takes the pin away
skbd config checkouts                          # print the Checkouts list
```

In `config.json`, a repo's entry in `checkouts` holds its `path`, and a `baseRef` when the repo pins one.

```json
{
  "checkouts": {
    "owner/repo": { "path": "/Users/you/code/repo", "baseRef": "origin/next" },
    "owner/other": { "path": "/Users/you/code/other" }
  }
}
```

### See or make a task's worktree

```bash
skbd worktree 123                    # print the task's worktree, and make it when there is none
skbd worktree 123 --dry-run          # say what it would make, and make nothing
skbd worktree 123 --repo owner/web   # do the same in another repo
skbd worktree 123 --set ~/work/fix   # use a worktree that exists in place of the task's
skbd worktree list                   # every task's worktree, with its branch
skbd checkout 123                    # the directory the task's agent starts in
```

`--set` takes the path of a worktree of the task's repo, or of the repo `--repo` names. The task records it with the branch it is on. The old worktree stays on disk and an agent that is running stays where it is. The command refuses a worktree when the task's PR is on a branch that is checked out somewhere else, because the task's jobs would run there.

`skbd worktree list` shows `(detached)` for a worktree on no branch and `(gone)` for a directory that is no longer there.

### Start a task

```bash
skbd launch "Tidy the widget" --repos owner/api,owner/web
```

| Flag                      | What it does                                                               |
| ------------------------- | -------------------------------------------------------------------------- |
| `--repos owner/a,owner/b` | the repos that get a worktree. Leave it out for none                       |
| `--title "..."`           | the task's title. Without it the title is the first line of what you asked |
| `--no-spawn`              | make the task and its worktrees, and start no agent                        |
| `--dry-run`               | print the id and each worktree it would make, and make nothing             |

If agents cannot be started because the multiplexer is not reachable, the task and its worktrees are still made. The command prints the `skbd spawn` line that starts the agent later.

For a task that already exists, `skbd spawn <id> --repos owner/a,owner/b` picks repos as the dialog does, and `--say=<text>` adds the instructions.

### Clean up by hand

```bash
skbd cleanup --dry-run     # list what it would do
skbd cleanup
skbd scan --no-cleanup     # a sweep that skips cleanup
```

```text
t-owner-repo-123  herdr tab 4  closed
t-owner-repo-123  /Users/you/worktrees/repo/fix-issue-123  removed, branch deleted
t-owner-repo-140  /Users/you/worktrees/repo/fix-issue-140  kept: 2 uncommitted change(s) left in it
```
