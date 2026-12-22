# Worktrees and new tasks

An agent works in its task's git worktree. Skeinboard finds or makes that worktree before every job that changes code, and removes it once the task is finished. A review uses the worktree a task has and never makes one.

A task's details show its **branch** and its **worktree**.

## Tell Skeinboard where your repos are

Open the settings window with `cmd-,`, or **Skeinboard > Settings…**, and pick **Repos** in the sidebar. Three settings decide where work happens on disk.

| Setting        | What it is                                                    | Without it                                      |
| -------------- | ------------------------------------------------------------- | ----------------------------------------------- |
| `checkouts`    | a map from `owner/repo` to that repo's main checkout          | `reposDir` is used                              |
| `reposDir`     | the directory other repos are in, each at `<reposDir>/<repo>` | a repo not named in `checkouts` has no checkout |
| `worktreeRoot` | where worktrees are made, at `<worktreeRoot>/<repo>/<name>`   | `<store>/worktrees`                             |

Press `reposDir` or `worktreeRoot` to type a path, and press `enter` to save. The `checkouts` map is edited through the **Checkouts** list under those settings.

`checkouts` wins over `reposDir` for a repo it names. A checkout has to exist and hold a `.git`, or a job that needs it stops and names the setting to change. `<repo>` is the repo's name without its owner, in both `reposDir` and `worktreeRoot`.

A task's repo is the repo of its first GitHub ref. A task with no GitHub ref uses the first repo it was launched with, and then `github.defaultRepo`.

### The checkouts list

The **Checkouts** list shows each repo with its main checkout and the ref its new work is cut from.

![The Repos section of the settings, with three checkouts that were found](../docs-site/public/pictures/checkouts.jpg)

- The list holds the repos in `checkouts`, the repos the board has work for, and the repo each checkout on this machine was cloned from.
- A repo's checkouts are found by any of their remotes, so a fork cloned from your account is also offered for the repo it tracks. A directory named after a repo it is no checkout of is not listed for that repo.
- A repo with more than one checkout shows the others under **also at**. **use** names one of them as the main checkout.
- **choose…** opens the checkout picker for that repo.
- Press the ref beside **new work is cut from** to pin one. Saving nothing takes the pin away.
- **forget** takes the repo out of `checkouts`, with the ref it pins.

A path reads `(from reposDir)` when the repo was found there and is not named in `checkouts`. It reads `(found)` when the only checkout is one found by its remote, and **use** makes that one the main checkout. A repo with no checkout at all reads `not chosen`.

### When a job finds no checkout

A job that finds no checkout of its repo fails and says so. The failure has a **choose checkout…** button, which opens the checkout picker. Run the action again afterwards.

### The checkout picker

The picker is a path box with a list under it, headed `checkout of owner/repo`. It opens on any checkout of the repo that Skeinboard found by itself, so the usual answer is one press of return.

- A path that ends in `/` lists that directory. Text after the last `/` narrows the list.
- A checkout whose remote is the repo comes first. A checkout with the repo's name and another remote comes next, then other checkouts, then plain directories.
- Skeinboard looks one and two levels under `reposDir`, beside the checkouts you have named, and in `~/repos`, `~/code`, `~/src`, `~/dev`, `~/Developer`, `~/projects`, `~/work` and `~/git`.

| Key              | What it does                            |
| ---------------- | --------------------------------------- |
| return           | uses a checkout, or opens a directory   |
| tab              | opens the selected row, checkout or not |
| up, down         | move the selection                      |
| option-backspace | goes up one directory                   |
| command-V        | replaces the path with what is copied   |
| escape           | closes the picker and changes nothing   |

## The base new work is cut from

A new branch starts from the repo's base ref. Skeinboard takes the first of these that the checkout has:

1. the ref pinned for the repo in the **Checkouts** list, kept as `baseRef` in the repo's entry in `checkouts`
2. `origin/HEAD`, the remote's default branch
3. `origin/main`
4. `origin/master`
5. the local `main`
6. the local `master`

Each repo has its own pin. The list shows a pinned ref as `(pinned)` and one that Skeinboard worked out as `(detected)`.

Skeinboard fetches the base from `origin` before it makes a worktree. It never branches from the local `HEAD`, which would carry whatever the checkout happens to be on into the pull request.

## How a task gets its worktree

Skeinboard resolves the task's worktree before it starts a job. A job that changes code makes the worktree when there is none. Those jobs are issue work, a CI fix, a review fix, a round of feedback, a rebase and the first brief of a new task. The agent starts in the worktree, on the right commit, and its brief says so. A task has one worktree in a repo, and every agent on the task shares it.

Skeinboard picks the directory in this order.

1. **The task records a worktree that exists.** That directory is used for every job, whatever branch it is on.
2. **A worktree of the repo has the task's branch checked out.** That directory is used as it is, and it can be the main checkout. Git refuses a second checkout of a branch, and Skeinboard never moves a branch out from under a checkout.
3. **Neither.** A worktree is made at `<worktreeRoot>/<repo>/<name>`.

What the task holds decides the name and what is checked out.

| The task holds                         | Name                             | Checked out                                   | Fetched first               |
| -------------------------------------- | -------------------------------- | --------------------------------------------- | --------------------------- |
| an open PR of yours                    | the PR's branch, with `/` as `-` | the PR's branch, tracking `origin/<branch>`   | `origin <branch>`           |
| an open PR you cannot push to          | `pr-<number>`                    | the PR's head, detached                       | `origin pull/<number>/head` |
| no open PR, and a branch on its record | the branch, with `/` as `-`      | that branch, cut from the base when it is new | the base                    |
| no open PR, and a GitHub issue         | `fix-issue-<number>`             | `fix/issue-<number>`, cut from the base       | the base                    |

A PR you cannot push to is one somebody else wrote, or one whose branch is read-only. An open PR of yours comes before anybody else's. A task with several GitHub issues uses the lowest issue number.

A detached worktree is made by a job that changes code, such as a fix on a contributor's PR. A review never makes it, and making the task does not make it.

When Skeinboard makes a worktree, it does three things:

1. It fetches from `origin` in the main checkout, as the table says.
2. It runs `git worktree add`. A branch that already exists in the checkout is checked out as it is.
3. It links the main checkout's `node_modules` into the worktree, so nothing is installed twice. A detached worktree gets no link, so nothing a stranger's code runs can write into the checkout's `node_modules`.

A fetch that fails stops the job, and the failure on the card holds what git said. No worktree is made and no agent starts. A directory at the planned path that git does not list as a worktree stops the job too.

Skeinboard writes `worktree` and `branch` on the task when it makes a worktree or takes over one that has the branch checked out. A detached worktree has no branch to record. The record is what lets cleanup find the worktree later.

Some jobs differ.

- A task that holds only Linear tickets names no repo. With repos [picked when its work starts](#pick-the-repos-when-work-starts), its agent starts in a worktree of the first. With none, its agent starts in a main checkout, works out which repo the ticket belongs in and cuts a worktree there, as its brief tells it. The agent records that worktree on the task with `skbd start`.
- A new task with no repo picked has no worktree. Its agent starts in your home directory.
- A review and a job you typed use the worktree the task has and make none. With none, the agent starts in the main checkout.

### A review makes no worktree

A review runs in the task's worktree only when one already exists. One exists when the task's recorded `worktree` directory exists, or when a standing worktree of the repo has the task's branch checked out. The review's brief then says the agent is already in the task's worktree, at the PR's head.

When neither holds, the review fetches nothing, runs no `git worktree add` and records nothing on the task. The agent starts in the repo's main checkout. Its brief tells it to read the PR through `gh` as its reviewer would see it, and not to check the PR out there.

A fix that follows a review changes code, so it makes the worktree at that point, and later reviews of the task run in it. **address feedback** on a PR with changes requested answers the review, so it makes the worktree too.

## Tasks that span several repos

A record has two fields for this. `worktree` is one path. `worktrees` is a list, and each entry names a repo and a path.

```yaml
branch: skbd/tidy-the-widget
worktree: /Users/you/worktrees/api/skbd-tidy-the-widget
worktrees:
  - repo: owner/api
    path: /Users/you/worktrees/api/skbd-tidy-the-widget
  - repo: owner/web
    path: /Users/you/worktrees/web/skbd-tidy-the-widget
```

A new task writes `worktrees` when you pick repos. Every worktree is on the same branch name, and `worktree` is the first one, which is where the agent's terminal opens. Tasks made by a sweep have `worktree` only, in the repo their refs name. A job that makes a worktree for a task with a `worktrees` list adds an entry to the list.

A fix can turn out to need a second repo after the job has started. The agent's instructions name the command for that, `skbd worktree <id> --repo <owner>/<repo>`. It makes a worktree of that repo, records it in the task's `worktrees` list beside the first one, and prints its path. The new worktree is on the branch of the task's open pull request in that repo when it has one. Otherwise it is on the branch the task has in its own repo, or on `skbd/<task>` when the task's own worktree is on no branch.

## Pick the repos when work starts

**work it** on an issue or a Linear ticket asks two things before it starts an agent: which repos the work needs, and whether you have instructions to add. Type part of a repo's name to find it among the repos in your settings, and each one picked gets a worktree. An `owner/repo` typed in full is offered even when it is not listed.

| Task                 | Picked to begin with                             | What you can change                   |
| -------------------- | ------------------------------------------------ | ------------------------------------- |
| a GitHub issue       | the issue's repo, which is always first          | add other repos, never remove it      |
| a Linear ticket only | `default_repo`, when it is one of your checkouts | pick any repos, in any order, or none |

The agent starts in the first repo's worktree. Every other repo picked gets a worktree on the same branch, recorded in the task's `worktrees` list, and the brief names each one. A ticket with no repo picked starts as before, in a main checkout. A ticket's branch is `skbd/<task>`.

| Key             | What it does                                                         |
| --------------- | -------------------------------------------------------------------- |
| typing          | lists the repos that match                                           |
| `up` and `down` | move through the matches                                             |
| `enter`         | adds the highlighted match, or starts when nothing is typed          |
| `tab`           | adds the highlighted match. With no match, moves to the instructions |
| `backspace`     | in the empty box, takes the last repo picked back                    |
| `cmd-enter`     | starts the work                                                      |
| `esc`           | cancels                                                              |

The box under the repos takes instructions for the agent. It is optional, and what you write is added to the brief under **Instructions for this task**, so use it for anything the issue or ticket does not say. In that box `enter` is a new line, `tab` goes back to the repos, and `cmd-enter` starts the work. A click on either box moves the keyboard to it.

A click on a match adds it, and a click on a picked repo takes it back. The dialog opens only for the first start: a task that has a worktree or an agent already goes straight to its agent. It does not open when no multiplexer is reachable, because the work is queued then.

From a terminal, `skbd spawn <id> --repos owner/a,owner/b` picks the same way, and `--say=<text>` adds the instructions.

## Start a task with no issue behind it

Press **+ new task** in the header. `n`, `cmd-n` and **Board > New Task…** open the same dialog.

![The new task dialog, with two of three repos picked](../docs-site/public/pictures/new-task.jpg)

1. Type what the agent should do. It can run to several lines. The first line becomes the task's title, and all of it goes to the agent.
2. Pick the repos the agent needs a worktree in. Your default repo starts picked. With no repo picked, the agent gets no worktree and starts in your home folder.
3. Press `cmd-enter`, or **start**, to make the task. `esc` cancels.

The repos the dialog offers are `github.defaultRepo`, every repo named in `checkouts`, and every repo with work on the board, as long as each has a checkout on this machine.

The task it makes is called an ad hoc task.

- Its id is `t-<slug>`. The slug is the title in lower case, with every run of characters other than letters and digits turned into a hyphen, cut to 40 characters. A second task with the same slug gets `-2` on the end.
- Every worktree is on the new branch `skbd/<slug>`, cut from that repo's base, at `<worktreeRoot>/<repo>/skbd-<slug>`.
- Its record has `adhoc: true`, the repos you picked, status `triaged` and no refs. Everything you asked is kept in the body under `## Asked`.
- Its agent gets the `start` brief, which holds what you asked and lists each worktree. The agent's terminal opens in the first worktree, or in your home directory when you picked no repo.

Every checkout is found before anything is made, so a repo with no checkout leaves no worktree behind. With agents off, the dialog makes the task and its worktrees and starts nothing.

### How its pull request joins the task

The `start` brief tells the agent to open a draft PR and tie it to the task with `skbd finish <id> --pr <url>`. That attaches the PR and sets the status to `pr-open`. The agent runs it once for each PR when the work spans repos.

A sweep can see the new PR before the agent reports it, and it makes a task of its own for that PR. When that happens, the ad hoc task absorbs the sweep's task:

- the sweep's task hands its refs to the ad hoc task
- the sweep's task is set to `dismissed`, with the note `merged into <id>`
- the agent's command prints `<sweep task> folded into <ad hoc task>`

The sweep's task is absorbed only when it has no agent, is not finished and is not an ad hoc task itself. Otherwise `finish` stops and says which task holds the PR.

A sweep leaves a task with no refs alone, so an ad hoc task is safe before its PR exists. Once it holds a PR, sweeps keep it up to date like any other task.

## Clean up finished tasks

Cleanup runs after every sweep. It closes the agent terminals of finished tasks and removes their worktrees. You do nothing. Press `g` to sweep now when you want it sooner.

A task is finished when it sits in the done drawer. [The board](./board.md) says what puts it there. A single-task refetch closes finished and idle terminals and leaves worktrees alone. Marking a task done or dismissed closes that task's terminal too.

### Agent terminals

Terminals go first, so no agent is left sitting in a removed worktree.

- The terminal of a finished task is closed and forgotten on the record.
- A terminal whose agent is still `working` is left for a later run.
- An adopted pane, and a pane that an unfinished task still uses, is forgotten and stays open.
- Agents that have idled past `agents.idleClose` and extra agents that have stopped are closed in the same pass. [Agents](./agents.md#idle-agents-are-closed) covers both.

### Worktrees

Every worktree on a finished task's record is removed, each from its own repo. That covers `worktree` and every entry under `worktrees`.

Nothing is forced.

- A worktree with uncommitted or untracked changes is kept. The only copy of that work is in it. Commit or discard the changes, and the next sweep removes it.
- The repo's main checkout is never removed, and neither is its branch. A task that worked there stops naming it.
- A worktree that an unfinished task also records is kept for that task. The finished task stops naming it.
- A path that git does not list as a linked worktree of the repo's checkout is left alone. A hand-edited record cannot point cleanup at an arbitrary directory.
- A worktree whose directory is already gone is pruned from git and dropped from the record.
- One worktree that cannot be removed does not stop the others.

After a worktree is removed, its branch is deleted when git can see it is merged. A branch whose PR GitHub reports as merged is deleted outright, because a squash merge is not visible to git. Any other branch is kept.

Each removed path is taken off the record. When `worktree` itself is removed, it becomes the first path still standing.

The board does not list the worktrees a sweep kept. `skbd cleanup --dry-run` prints each one with the reason.

## From the command line

The [CLI reference](./cli-reference.md) has every flag.

### Settings

```bash
skbd config set reposDir ~/repos
skbd config checkout owner/repo ~/code/repo
skbd config set worktreeRoot ~/worktrees
skbd config base owner/repo origin/next
skbd config checkouts
```

`skbd config checkout` sets one repo's `path`. It keeps that repo's `baseRef` and leaves the other repos as they are. The directory must be a git checkout. `skbd config base owner/repo <ref>` pins one repo's base, and `--unset` takes the pin away. `skbd config checkouts` prints the **Checkouts** list.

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

Only a command prints or makes a worktree without starting a job.

```bash
skbd worktree 123             # print the task's worktree, and make it when there is none
skbd worktree 123 --dry-run   # say what it would make, and make nothing
skbd worktree 123 --repo owner/web   # make and record a worktree in another repo the fix needs
skbd worktree list            # every task's worktree, with its branch
skbd worktree list --json
skbd checkout 123             # the directory the task's agent starts in
```

`skbd worktree <id>` follows the rule above, so it prints a worktree the task has before it makes one. `skbd worktree list` reads the branch from the directory. It shows `(detached)` for a worktree on no branch and `(gone)` for a directory that is no longer there. The JSON has `task`, `repo`, `path`, `branch` and `exists` for each worktree.

`skbd checkout` makes nothing. It prints the worktree the next job would start in, or the main checkout for a job that gets no worktree.

A dry run of a review names the main checkout and prints no `would make worktree` line when the task has no worktree.

```bash
skbd spawn t-owner-repo-123 --action review --dry-run
skbd review https://github.com/owner/repo/pull/123 --dry-run
```

### Start a task

```bash
skbd launch "Tidy the widget" --repos owner/api,owner/web
```

```text
t-tidy-the-widget created  /Users/you/worktrees/api/skbd-tidy-the-widget  /Users/you/worktrees/web/skbd-tidy-the-widget
```

| Flag                      | What it does                                                               |
| ------------------------- | -------------------------------------------------------------------------- |
| `--repos owner/a,owner/b` | the repos that get a worktree. Leave it out for none                       |
| `--title "..."`           | the task's title. Without it the title is the first line of what you asked |
| `--no-spawn`              | make the task and its worktrees, and start no agent                        |
| `--dry-run`               | print the id and each worktree it would make, and make nothing             |

When the multiplexer is not reachable, the task and its worktrees are still made, and the command prints the `skbd spawn` line that starts the agent later. `skbd adopt <pr-url>`, run from the agent's own pane, ties a PR to an ad hoc task as `finish --pr` does.

### Clean up by hand

```bash
skbd cleanup --dry-run     # list what it would do
skbd cleanup
skbd cleanup --json
skbd scan --no-cleanup     # a sweep that skips cleanup
```

```text
t-owner-repo-123  herdr tab 4  closed
t-owner-repo-123  /Users/you/worktrees/repo/fix-issue-123  removed, branch deleted
t-owner-repo-140  /Users/you/worktrees/repo/fix-issue-140  kept: 2 uncommitted change(s) left in it
```

`skbd scan` runs the same cleanup once it has written the records. Its notes report `removed N finished worktree(s)` and one `worktree kept for <id>` line for each one it left.
