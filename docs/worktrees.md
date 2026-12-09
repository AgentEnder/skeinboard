# Worktrees and new tasks

An agent works in its task's git worktree. Skeinboard finds or makes that worktree before every job that changes code, and removes it once the task is finished. A review uses the worktree a task has and never makes one.

## Tell Skeinboard where your repos are

Three settings decide where work happens on disk.

| Setting        | What it is                                                    | Without it                                      |
| -------------- | ------------------------------------------------------------- | ----------------------------------------------- |
| `checkouts`    | a JSON map from `owner/repo` to that repo's entry             | `reposDir` is used                              |
| `reposDir`     | the directory other repos are in, each at `<reposDir>/<repo>` | a repo not named in `checkouts` has no checkout |
| `worktreeRoot` | where worktrees are made, at `<worktreeRoot>/<repo>/<name>`   | `<store>/worktrees`                             |

A repo's entry in `checkouts` holds its `path`, and a `baseRef` when the repo pins one.

```json
{
  "checkouts": {
    "owner/repo": { "path": "/Users/you/code/repo", "baseRef": "origin/next" },
    "owner/other": { "path": "/Users/you/code/other" }
  }
}
```

Two commands write one repo's entry each, so you rarely edit the map by hand.

```bash
skbd config set reposDir ~/repos
skbd config checkout owner/repo ~/code/repo
skbd config set worktreeRoot ~/worktrees
skbd config base owner/repo origin/next
```

`skbd config checkout` sets one repo's `path`. It keeps that repo's `baseRef` and leaves the other repos as they are. The directory must be a git checkout.

A job that finds no checkout of its repo fails and says so. On the board that failure has a **choose checkout…** button, which opens the [checkout picker](#the-checkout-picker). Run the action again afterwards.

`checkouts` wins over `reposDir` for a repo it names. A checkout has to exist and hold a `.git`, or commands that need it stop and print the setting to change. `<repo>` is the repo's name without its owner, in both `reposDir` and `worktreeRoot`.

A task's repo is the repo of its first GitHub ref. A task with no GitHub ref uses the first repo it was launched with, and then `github.defaultRepo`.

## The base new work is cut from

A new branch starts from the repo's base ref. Skeinboard takes the first of these that the checkout has:

1. the `baseRef` in the repo's entry in `checkouts`
2. `origin/HEAD`, the remote's default branch
3. `origin/main`
4. `origin/master`
5. the local `main`
6. the local `master`

Each repo has its own pin. `skbd config base owner/repo <ref>` sets one repo's `baseRef` and leaves the others as they are. A repo that was only found under `reposDir` gets an entry with the path it was found at. `skbd config base owner/repo --unset` takes the pin away.

## Checkouts in the settings window

The **Repos** section of the settings window lists each repo with its main checkout and the ref its new work is cut from. `skbd config checkouts` prints the same list.

- The list holds the repos in `checkouts`, the repos the board has work for, and the repo each checkout on this machine was cloned from.
- A repo's checkouts are found by any of their remotes, so a fork cloned from your account is also offered for the repo it tracks. A directory named after a repo it is no checkout of is not listed for that repo.
- A repo with more than one checkout shows the others under **also found at**. **make main** names one of them as the main checkout.
- **choose…** opens the checkout picker for that repo.
- Press the ref to pin one. Saving nothing takes the pin away.
- **forget** takes the repo out of `checkouts`, with the ref it pins.

## The checkout picker

The picker is a path box with a list under it. It opens on any checkout of the repo that Skeinboard found by itself, so the usual answer is one press of return.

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

Skeinboard fetches the base from `origin` before it makes a worktree. It never branches from the local `HEAD`, which would carry whatever the checkout happens to be on into the pull request.

## How a task gets its worktree

`skbd spawn` resolves the task's worktree before it starts a job. A job that changes code makes the worktree when there is none. Those jobs are `work`, `fix`, `address`, `rebase` and `start`. Issue work and a CI fix are both `work`. The agent starts in the worktree, on the right commit, and its brief says so. A task has one worktree in a repo, and every agent on the task shares it.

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

A fetch that fails stops the command, and the command prints what git said. No worktree is made and no agent starts. A directory at the planned path that git does not list as a worktree stops the command too.

Skeinboard writes `worktree` and `branch` on the task when it makes a worktree or takes over one that has the branch checked out. A detached worktree has no branch to record. The record is what lets cleanup find the worktree later.

Some jobs differ.

- A task that holds only Linear tickets names no repo. Its agent starts in a main checkout, works out which repo the ticket belongs in and cuts a worktree there, as its brief tells it. The agent records that worktree with `skbd start <id> --worktree <path> --branch <branch>`.
- A task from `skbd launch` with no repo has no worktree. Its agent starts in your home directory.
- `review` and `ask` use the worktree the task has and make none. With none, the agent starts in the main checkout.

### A review makes no worktree

A review runs in the task's worktree only when one already exists. One exists when the task's recorded `worktree` directory exists, or when a standing worktree of the repo has the task's branch checked out. The review's brief then says the agent is already in the task's worktree, at the PR's head.

When neither holds, the review fetches nothing, runs no `git worktree add` and records nothing on the task. The agent starts in the repo's main checkout. Its brief tells it to read the PR through `gh` as its reviewer would see it, and not to check the PR out there.

A fix that follows a review changes code, so it makes the worktree at that point, and later reviews of the task run in it. **Work it** on a PR with changes requested answers the review, so it makes the worktree too.

With no worktree, a dry run names the main checkout and prints no `would make worktree` line.

```bash
skbd spawn t-owner-repo-123 --action review --dry-run
skbd review https://github.com/owner/repo/pull/123 --dry-run
```

### See or make a task's worktree

```bash
skbd worktree 123             # print the task's worktree, and make it when there is none
skbd worktree 123 --dry-run   # say what it would make, and make nothing
skbd worktree list            # every task's worktree, with its branch
skbd worktree list --json
skbd checkout 123             # the directory the task's agent starts in
```

`skbd worktree <id>` follows the rule above, so it prints a worktree the task has before it makes one. `skbd worktree list` reads the branch from the directory. It shows `(detached)` for a worktree on no branch and `(gone)` for a directory that is no longer there. The JSON has `task`, `repo`, `path`, `branch` and `exists` for each worktree.

`skbd checkout` makes nothing. It prints the worktree the next job would start in, or the main checkout for a job that gets no worktree.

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

`skbd launch` writes `worktrees` when you name repos. Every worktree is on the same branch name, and `worktree` is the first one, which is where the agent's tab opens. Tasks made by a sweep have `worktree` only, in the repo their refs name. A job that makes a worktree for a task with a `worktrees` list adds an entry to the list.

## Start a task with no issue behind it

`skbd launch` makes a task from a sentence, gives it a worktree in each repo you name, and puts an agent on it.

```bash
skbd launch "Tidy the widget" --repos owner/api,owner/web
```

```text
t-tidy-the-widget created  /Users/you/worktrees/api/skbd-tidy-the-widget  /Users/you/worktrees/web/skbd-tidy-the-widget
```

What you ask can run to several lines. The first line becomes the title, and all of it goes to the agent.

| Flag                      | What it does                                                               |
| ------------------------- | -------------------------------------------------------------------------- |
| `--repos owner/a,owner/b` | the repos that get a worktree. Leave it out for none                       |
| `--title "..."`           | the task's title. Without it the title is the first line of what you asked |
| `--no-spawn`              | make the task and its worktrees, and start no agent                        |
| `--dry-run`               | print the id and each worktree it would make, and make nothing             |

The task it makes is called an ad hoc task.

- Its id is `t-<slug>`. The slug is the title in lower case, with every run of characters other than letters and digits turned into a hyphen, cut to 40 characters. A second task with the same slug gets `-2` on the end.
- Every worktree is on the new branch `skbd/<slug>`, cut from that repo's base, at `<worktreeRoot>/<repo>/skbd-<slug>`.
- Its record has `adhoc: true`, the repos you named, status `triaged` and no refs. Everything you asked is kept in the body under `## Asked`.
- Its agent gets the `start` brief, which holds what you asked and lists each worktree. The agent's tab opens in the first worktree, or in your home directory when you named no repo.

Every checkout is found before anything is made, so a mistyped repo leaves no worktree behind. When the multiplexer is not reachable, the task and its worktrees are still made, and the command prints the `skbd spawn` line that starts the agent later.

### From the app

The header's **+ new task** button opens the same thing as a dialog. `n` and **New Task…** in the menu open it too. The dialog asks what the agent should do and which repos it needs a worktree in. The repos it offers are `github.defaultRepo`, every repo named in `checkouts`, and every repo with work on the board, as long as each has a checkout on this machine.

### How its pull request joins the task

The `start` brief tells the agent to open a draft PR and tie it to the task.

```bash
skbd finish t-tidy-the-widget --pr https://github.com/owner/api/pull/88
```

`finish --pr` attaches the PR and sets the status to `pr-open`. Run it once for each PR when the work spans repos. `skbd adopt <pr-url>`, run from the agent's own pane, does the same for an ad hoc task.

A sweep can see the new PR before the agent reports it, and it makes a task of its own for that PR. When that happens, the ad hoc task absorbs the sweep's task:

- the sweep's task hands its refs to the ad hoc task
- the sweep's task is set to `dismissed`, with the note `merged into <id>`
- the command prints `<sweep task> folded into <ad hoc task>`

The sweep's task is absorbed only when it has no agent, is not finished and is not an ad hoc task itself. Otherwise `finish` stops and says which task holds the PR.

A sweep leaves a task with no refs alone, so an ad hoc task is safe before its PR exists. Once it holds a PR, sweeps keep it up to date like any other task.

## Clean up finished tasks

`skbd cleanup` closes the agent tabs of finished tasks and removes their worktrees.

```bash
skbd cleanup --dry-run     # list what it would do
skbd cleanup
skbd cleanup --json
```

```text
t-owner-repo-123  herdr tab 4  closed
t-owner-repo-123  /Users/you/worktrees/repo/fix-issue-123  removed, branch deleted
t-owner-repo-140  /Users/you/worktrees/repo/fix-issue-140  kept: 2 uncommitted change(s) left in it
```

A task is finished when it sits in the `done` lane. [The board](./board.md) says what puts it there.

### Agent tabs

Tabs go first, so no agent is left sitting in a removed worktree.

- The tab of a finished task is closed and forgotten on the record.
- A tab whose agent is still `working` is left for a later run.
- An adopted pane, and a pane that an unfinished task still uses, is forgotten and stays open.
- Agents that have idled past `agents.idleClose` and extra agents that have stopped are closed in the same pass. [Agents](./agents.md#idle-agents-are-closed) covers both.

### Worktrees

Every worktree on a finished task's record is removed, each from its own repo. That covers `worktree` and every entry under `worktrees`.

Nothing is forced.

- A worktree with uncommitted or untracked changes is kept. It is reported with the number of changes, because the only copy of that work is in it. Commit or discard the changes and run `skbd cleanup` again.
- The repo's main checkout is never removed, and neither is its branch. A task that worked there stops naming it.
- A worktree that an unfinished task also records is kept for that task. The finished task stops naming it.
- A path that git does not list as a linked worktree of the repo's checkout is left alone. A hand-edited record cannot point cleanup at an arbitrary directory.
- A worktree whose directory is already gone is pruned from git and dropped from the record.
- One worktree that cannot be removed does not stop the others.

After a worktree is removed, its branch is deleted when git can see it is merged. A branch whose PR GitHub reports as merged is deleted outright, because a squash merge is not visible to git. Any other branch is kept.

Each removed path is taken off the record. When `worktree` itself is removed, it becomes the first path still standing.

### Cleanup runs after every sweep

`skbd scan` runs the same cleanup once it has written the records. Its notes report `removed N finished worktree(s)` and one `worktree kept for <id>` line for each one it left. Pass `--no-cleanup` to skip it:

```bash
skbd scan --no-cleanup
```

A single-task refetch (`skbd scan --task <id>`) closes finished and idle tabs and leaves worktrees alone. Setting a terminal status with `skbd set` closes that task's tab too.
