# Troubleshooting

Each section names a symptom, then its cause and the fix. Paths written as `<store>` are under the store, which is `~/.skeinboard` unless the `store` setting moves it. The **Board** section of the settings window (`cmd-,`) shows where it is.

## Where to look first

On the board, a failed action stays on its task until you dismiss it or act on the task again. A bar at the foot of the window shows it with **details**, **copy** and **dismiss**. The card has a **✕ failed** button, and the task's details have the whole error text.

`skbd` with no arguments opens the board and stays attached to the terminal. It prints the log's lines as they are written, with failures in red.

| File                   | What it holds                                                                                                                                                         |
| ---------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `<store>/board.log`    | one line for every sweep and every action taken from the board, with the time and whether it worked. A failed scan writes the step that failed and what `gh` returned |
| `<store>/daemon.log`   | what the daemon does. It lists the terminals it opens and closes, the sweeps it runs, and why it could not start                                                      |
| `<store>/events.jsonl` | the journal. One JSON line each time a task record changes, with the time, the task, its status and its refs. A removed task gets a line too                          |

## The header shows `⚠ no Linear`

The last sweep covered GitHub only. The badge's tooltip gives the reason.

```text
linear skipped: LINEAR_TOKEN not set, so tickets are missing
```

A sweep reads Linear only when `LINEAR_TOKEN` is in the environment the board was opened from. The token is never stored in `config.json`. Close the board, set `LINEAR_TOKEN` in that terminal and open the board again.

```bash
LINEAR_TOKEN=<token> skbd
```

`linear skipped: <reason>` with any other reason means the Linear request failed, and the reason is Linear's own. `linear skipped (--no-linear)` comes only from a `skbd scan` that was passed the flag.

More on sweeps is in [The sweep](./scan.md).

## A multiplexer "is not reachable"

The chosen multiplexer did not answer. The footer's **agents** label turns red, and the card buttons queue their jobs and open no agent. A `skbd spawn` or `skbd review` run in a terminal stops with a message that starts with the driver's name, such as `herdr is not reachable`.

Start the chosen multiplexer, or choose one that is reachable. Click the **agents** label to switch to the next driver, or pick one under **Board > Agents Run In**. **Wherever the Board Was Started** forgets the choice and goes by where the board was started.

`SKBD_MUX` overrides the saved choice for one run, so check that it is not set to a driver you do not run. How the driver is picked is in [Agents](./agents.md#multiplexers).

`skbd mux` in a terminal lists every driver and says which ones answer.

```text
  builtin  reachable
* herdr    not reachable  (chosen)
  tmux     reachable
  orca     not reachable
```

While no multiplexer is reachable, queued reviews wait and review loops do not advance.

## The daemon does not start

A sweep or an action stops with `the daemon did not start; see <store>/daemon.log`. Built-in terminals do not open, and the board's sweeps do not run.

Read the log. Whatever the daemon printed as it failed is at the end.

```bash
tail ~/.skeinboard/daemon.log
```

`SKBD_NO_DAEMON` in the environment keeps the daemon from starting. Clear it, then open the board again.

```bash
unset SKBD_NO_DAEMON
skbd
```

## The daemon is an old build

A daemon keeps running the program it started from. After a rebuild it reloads by itself and keeps its terminals. A daemon that cannot reload is replaced the next time a command runs, unless it is hosting a terminal.

The board has no button that ends a live terminal, so list what the daemon hosts from a terminal.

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

A terminal that no longer exists is the usual cause. Orca hands out new terminal handles when its runtime restarts, and it restores terminals without the agents that ran in them. Press **resume agent** on the card to bring the agent back in its own session.

`orca agent launch failed (...)` and `orca terminal create failed (...)` use the same reasons. The driver has already tried `orca repo add` for the checkout before it reports either one.

## A card says `✕ review gave no verdict`

A reviewer in a review loop ended without recording a verdict, so the loop cannot go on. The card moves to **your move**.

Right-click the card and pick **review again** to start the loop over. To leave the loop instead, pick **stop review loop**. Then set the status back to `pr-open`. The board sets only `done`, `dismissed` and `triaged`, so this takes a command.

```bash
skbd set <id> pr-open
```

To put the PR through the loop again, pick **review and fix until it passes** in the card menu. The loop is described in [Reviews and the review loop](./reviews.md#the-review-loop).

## The second reviewer never runs

The first `passed` ends the loop and no `<task>-review` terminal opens.

With `work.secondReviewer` at `auto`, Skeinboard looks for the other agent's program (`codex` or `claude`) on `PATH` at the moment the verdict is recorded. The reviewing agent records the verdict from its own terminal. That terminal can have a shorter `PATH` than your shell, and then the program is not found.

Name the agent, which skips the `PATH` check. Open the settings window (`cmd-,`), pick **Agents**, and set `work.secondReviewer` to `codex` or `claude`.

Three other causes give the same result:

- `work.secondReviewer` is `off`.
- The setting names the same agent that did the work. A second opinion from the same agent is not counted as one.
- The task has no review loop. A second review only follows a `passed` inside a loop.

## A message says agents are off here

The message is `agents are off here (SKBD_NO_SPAWN is set)`. `SKBD_NO_SPAWN` is in the environment, so Skeinboard opens no agent and sends nothing to one. `skbd ui --no-spawn` sets it for the board it opens.

Close the board and open it without `--no-spawn`. In a terminal, clear the variable.

```bash
unset SKBD_NO_SPAWN
```

With agents off, a card's buttons queue their jobs, and each card shows a chip such as `queued: work`.

## A finished task's worktree is still on disk

Cleanup never removes a worktree that holds uncommitted or untracked files, because the only copy of that work is in it. Commit or discard the changes in that worktree. The next sweep removes it.

The board does not say which worktrees a sweep kept. A dry run of cleanup prints each one with the reason.

```bash
skbd cleanup --dry-run
```

```text
t-1234  <worktreeRoot>/repo/1234  kept: 2 uncommitted change(s) left in it
```

`kept: not a linked worktree of its checkout` means git does not list the recorded path as a worktree of the repo's main checkout, so Skeinboard will not touch it. `kept: it is the repo's main checkout` means the task worked in the main checkout, which cleanup never removes. Any other reason after `kept:` is what `git worktree remove` said.

A removed worktree's branch is deleted when git sees it as merged, or when GitHub reports the task's PR as merged. Otherwise the branch is kept. Worktrees are covered in [Worktrees](./worktrees.md).

## A task's agent tab is gone

The card says `its agent's tab is gone` and has a **resume agent** button.

The terminal was closed, the multiplexer restarted, or the sweep closed an agent that sat idle longer than `agents.idleClose` (2h by default, `off` for never).

Press **resume agent**. This reopens the agent in the session it had, in the directory that session ran in. It sends nothing, so the agent waits to be told what is next. With no session on record, a fresh agent picks the task up.

Sending a job does both steps at once. The card's **rebase** button, for example, resumes the session and gives it the rebase. A review always starts a fresh agent.

## API quota is running low

The footer shows the share of GitHub's allowance that is left, such as `github 12%`. It changes colour under 20%. At zero it reads `github limit hit · back <time>` and sweeps fail with this line in the log.

```text
GitHub refused the query: the GraphQL allowance is spent
```

Every sweep and refetch writes a `quota` entry to `board.log`. It gives what the run cost, how much is left and until when, and how much other tools on the same account spent since the last reading.

To spend less:

- Sweep less often. In the **Sweeps** section of the settings window, set `ui.rescan` to a longer interval such as `15m`, or to `off` to stop timed sweeps.
- Narrow the sweep to one org with `github.org`, under the GitHub plugin in the **Plugins** section.
- Pick **refetch** in a card's menu when one card is all you need.

The allowance resets on GitHub's clock, and the footer's tooltip gives the time. Quota is covered in [The sweep](./scan.md#api-quota).
