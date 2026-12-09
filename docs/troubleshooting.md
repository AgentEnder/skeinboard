# Troubleshooting

Each section names a symptom, then its cause and the fix. Paths written as `<store>` are under the store, which is `~/.skeinboard` unless the `store` setting moves it. `skbd config` prints where it is.

## Where to look first

| File                   | What it holds                                                                                                                                                         |
| ---------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `<store>/board.log`    | one line for every sweep and every action taken from the board, with the time and whether it worked. A failed scan writes the step that failed and what `gh` returned |
| `<store>/daemon.log`   | what the daemon does: the terminals it opens and closes, the sweeps it runs, and why it could not start                                                               |
| `<store>/events.jsonl` | the journal. One JSON line each time a task record changes, with the time, the task, its status and its refs. A removed task gets a line too                          |

`skbd` with no arguments opens the board and stays attached to the terminal. It prints the log's lines as they are written, with failures in red. `skbd ui --detach` opens the board without following the log.

In the app, a failed action stays on its task until you dismiss it or act on the task again. The foot of the window shows it with `details` and `dismiss`, and the task's detail page has the whole error text.

## The sweep says it covered GitHub only

The sweep prints this note, and the app's header shows `⚠ no Linear`.

```text
  ! linear skipped: LINEAR_TOKEN not set, so tickets are missing
```

`skbd scan` reads Linear only when `LINEAR_TOKEN` is in its environment. The token is never stored in `config.json`.

Set `LINEAR_TOKEN` in the environment you start the board from. The app passes the token to the sweeps it runs. A `skbd scan` you run in a terminal needs the variable in that terminal.

`linear skipped (--no-linear)` means the flag was passed. `linear skipped: <reason>` with any other reason means the Linear request failed, and the reason is Linear's own.

More on sweeps is in [The sweep](./scan.md).

## A multiplexer "is not reachable"

`skbd spawn`, `skbd review` and `skbd spawn --resume` stop with a message that starts with the driver's name, such as `herdr is not reachable`. The chosen multiplexer did not answer. In the app, the footer's agents label turns red.

List the drivers to see which one is chosen and which answer.

```bash
skbd mux
```

```text
  builtin  reachable
* herdr    not reachable  (chosen)
  tmux     reachable
  orca     not reachable
```

Start the chosen multiplexer, or choose one that is reachable.

```bash
skbd mux tmux
skbd mux auto
```

`skbd mux auto` forgets the choice and goes by where the board was started. `SKBD_MUX` overrides the saved choice for one run, so check that it is not set to a driver you do not run. How the driver is picked is in [Agents](./agents.md).

While no multiplexer is reachable, queued reviews wait and review loops do not advance.

## The daemon does not start

A command stops with `the daemon did not start; see <store>/daemon.log`. Built-in terminals do not open, and the board's sweeps do not run.

Read the log. Whatever the daemon printed as it failed is at the end.

```bash
tail ~/.skeinboard/daemon.log
```

`SKBD_NO_DAEMON` in the environment keeps every command from starting the daemon. Clear it, then run a command such as `skbd mux`.

```bash
unset SKBD_NO_DAEMON
skbd mux
```

## The daemon is an old build

A daemon keeps running the program it started from. After a rebuild, the next `skbd` command replaces it, unless it is hosting a terminal.

List what it hosts.

```bash
skbd term list
```

Close the terminals you are done with, or let their agents finish. Once the daemon hosts nothing, the next command replaces it.

```bash
skbd term close <term>
```

## "orca could not send to <terminal> (...)"

The Orca driver could not deliver a job to the agent's terminal. The text in parentheses is the reason, and it is the first of these that Orca gave:

| The parentheses hold                           | Meaning                                                                                          |
| ---------------------------------------------- | ------------------------------------------------------------------------------------------------ |
| an error message or an error code              | Orca's own error for the command                                                                 |
| `the terminal did not accept the input: {...}` | Orca ran the command, and the terminal refused the text. The JSON is Orca's receipt for the send |
| a code such as `ETIMEDOUT`, or a signal name   | the `orca` program did not finish. The driver waits up to two minutes for a send                 |
| a line of plain text                           | the first line `orca` printed                                                                    |
| `exit <n>`                                     | `orca` exited with that status and printed nothing                                               |

A terminal that no longer exists is the usual cause. Orca hands out new terminal handles when its runtime restarts, and it restores terminals without the agents that ran in them. Bring the agent back in its own session.

```bash
skbd spawn <id> --resume
```

`orca agent launch failed (...)` and `orca terminal create failed (...)` use the same reasons. The driver has already tried `orca repo add` for the checkout before it reports either one.

## A card is stuck `running` after a review

A reviewer in a review loop ended without recording a verdict. The task stays `running`, the card stays in **in motion**, and the loop waits for a verdict that never comes.

Stop the loop, then set the status back.

```bash
skbd loop <id> off
skbd set <id> pr-open
```

To put the PR through the loop again, run `skbd loop <id> on`. The loop is described in [Reviews and the review loop](./reviews.md#the-review-loop).

## The second reviewer never runs

The first `passed` ends the loop and no `<task>-review` tab opens.

With `work.secondReviewer` at `auto`, Skeinboard looks for the other agent's program (`codex` or `claude`) on `PATH` at the moment the verdict is recorded. The reviewing agent records the verdict from its own terminal. That terminal can have a shorter `PATH` than your shell, and then the program is not found.

Name the agent, which skips the `PATH` check.

```bash
skbd config set work.secondReviewer codex
```

Three other causes give the same result:

- `work.secondReviewer` is `off`.
- The setting names the same agent that did the work. A second opinion from the same agent is not counted as one.
- The task has no review loop. A second review only follows a `passed` inside a loop.

## A command says agents are off here

The message is `agents are off here (SKBD_NO_SPAWN is set)`. `SKBD_NO_SPAWN` is in the environment, so Skeinboard opens no agent and sends nothing to one. `skbd ui --no-spawn` sets it for the board it opens, and every command that board runs inherits it.

Close the board and open it without `--no-spawn`. In a terminal, clear the variable.

```bash
unset SKBD_NO_SPAWN
```

With agents off, a card's buttons queue their jobs. `skbd requests` lists what is queued.

## Cleanup kept a worktree

`skbd cleanup` prints a line like this and leaves the directory in place.

```text
t-1234  <worktreeRoot>/repo/1234  kept: 2 uncommitted change(s) left in it
```

Cleanup never removes a worktree that holds uncommitted or untracked files, because the only copy of that work is in it. Commit or discard the changes in that worktree, then run cleanup again.

```bash
skbd cleanup --dry-run
skbd cleanup
```

A sweep runs the same cleanup when it ends, unless you pass `skbd scan --no-cleanup`.

`kept: not a linked worktree of its checkout` means git does not list the recorded path as a worktree of the repo's main checkout, so Skeinboard will not touch it. `kept: it is the repo's main checkout` means the task worked in the main checkout, which cleanup never removes. Any other reason after `kept:` is what `git worktree remove` said.

A removed worktree's branch is deleted when git sees it as merged, or when GitHub reports the task's PR as merged. Otherwise the branch is kept. Worktrees are covered in [Worktrees](./worktrees.md).

## A task's agent tab is gone

The card is badged `its agent's tab is gone` and has a **resume agent** button.

The tab was closed, the multiplexer restarted, or the sweep closed an agent that sat idle longer than `agents.idleClose` (2h by default, `off` for never).

```bash
skbd spawn <id> --resume
```

This reopens the agent in the session it had, in the directory that session ran in. It sends nothing, so the agent waits to be told what is next. With no session on record, a fresh agent picks the task up and the command says so.

Sending a job does both steps at once. `skbd spawn <id> --action rebase`, for example, resumes the session and gives it the rebase. A review always starts a fresh agent.

## API quota is running low

The app's footer shows the share of GitHub's allowance that is left, such as `github 12%`. It changes colour under 20%. At zero it reads `github limit hit · back <time>` and scans fail with this line in the log.

```text
GitHub refused the query: the GraphQL allowance is spent
```

Every scan and refetch writes a `quota` entry to `board.log`. It gives what the run cost, how much is left and until when, and how much other tools on the same account spent since the last reading.

To spend less:

- Sweep less often. `skbd config set ui.rescan 15m` changes the interval, and `off` stops timed sweeps.
- Narrow the sweep to one org with `skbd config set github.org <org>`.
- Refetch one task with `skbd scan --task <id>` when one card is all you need.

The allowance resets on GitHub's clock, and the footer's tooltip gives the time. Quota is covered in [The sweep](./scan.md).
