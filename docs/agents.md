# Agents

Skeinboard can put a coding agent on a task. The agent runs in a terminal of its own, in a tab or session named after the task, and reads a brief built from what the task's record holds. The task records where each of its agents is, so the board can show an agent's state and take you to it.

Every button in the app that starts an agent runs `skbd spawn`. That command and the ones around it are below.

## Supported agents

Two agent programs are built in.

|                  | Claude Code                               | Codex                                                          |
| ---------------- | ----------------------------------------- | -------------------------------------------------------------- |
| Name             | `claude`                                  | `codex`                                                        |
| Program          | `claude`                                  | `codex`                                                        |
| Resume command   | `claude --resume <id>`                    | `codex resume <id>`                                            |
| Saved sessions   | `~/.claude/projects/<project>/<id>.jsonl` | `~/.codex/sessions/<yyyy>/<mm>/<dd>/rollout-<time>-<id>.jsonl` |
| Session variable | `CLAUDE_CODE_SESSION_ID`                  | `CODEX_THREAD_ID`                                              |

The `agent` setting picks who gets new work, and it defaults to `claude`.

```bash
skbd config set agent codex
skbd spawn t-owner-repo-123 --agent codex    # this launch only
```

`SKBD_AGENT` overrides the setting for one run. A task remembers the kind of agent it last had, so a later job on that task goes to the same kind unless you pass `--agent`.

The briefs are the same for both agents. Some of them name Claude Code skills by slash command.

## Multiplexers

The agent's terminal is hosted by a driver. Four ship with Skeinboard.

| Driver    | An agent is                                                          | State comes from                                                                         |
| --------- | -------------------------------------------------------------------- | ---------------------------------------------------------------------------------------- |
| `builtin` | a terminal the daemon owns, shown as a tab of the task's details     | hooks that Claude Code runs, and for any other agent how recently it wrote something     |
| `herdr`   | a tab in the `skeinboard` workspace, labelled with the task id       | herdr's own agent detection                                                              |
| `tmux`    | a detached session named after the task, on a tmux server of its own | hooks that Claude Code runs, which write the state to `<store>/mux/tmux/<session>.state` |
| `orca`    | a terminal in the Orca app                                           | `orca agent list`                                                                        |

`skbd mux` lists the drivers, marks the one in use and says whether each is reachable.

```bash
skbd mux            # show them
skbd mux tmux       # choose one and save it
skbd mux auto       # forget the choice
```

With nothing chosen, the driver follows the terminal the command or the board was started in. Inside a built-in terminal it is `builtin`, inside an Orca terminal it is Orca, inside a tmux pane it is tmux, and inside herdr it is herdr. Anywhere else it is `builtin`. `SKBD_MUX` overrides everything for one run.

A task records the driver that opened its agent. Changing the setting does not strand agents that are already running.

`herdr.space` names the herdr workspace and `tmux.socket` names the tmux server. Both default to `skeinboard`. A tmux session is not on screen until you attach to it:

```bash
tmux -L skeinboard attach -t t-owner-repo-123
```

### A driver of your own

An executable file at `<store>/drivers/<name>`, with no extension, adds a driver, and `skbd mux <name>` chooses it. Skeinboard runs the file with a verb as its first argument and a JSON object on stdin, and reads JSON from stdout.

| Verb        | Stdin                                             | Stdout                                              |
| ----------- | ------------------------------------------------- | --------------------------------------------------- |
| `available` | `{}`                                              | `true` or `false`                                   |
| `list`      | `{}`                                              | an array with one row for each live agent           |
| `status`    | `{block, rows}`                                   | `working`, `blocked` or `idle`, or `null` for gone  |
| `open`      | `{label, cwd, prompt, name, agent, resume, argv}` | the fields that find the agent again                |
| `send`      | `{block, prompt}`                                 | ignored                                             |
| `rename`    | `{block, label}`                                  | ignored                                             |
| `focus`     | `{block}`                                         | ignored                                             |
| `close`     | `{block}`                                         | ignored                                             |
| `where`     | `{block}`                                         | a few words that say where the agent is             |
| `here`      | `{}`                                              | the block for the terminal the run is in, or `null` |

A block is what `open` answered, as the task's record keeps it. In `status`, `rows` is what `list` returned. In `open`, `agent` is `{name, bin, takesSettings}` and `argv` is the command line that starts the agent on the prompt or resumes its session. A run that exits with anything but 0 is an error, and its message is what the run wrote to stderr.

The table is kept at the top of [`crates/skbd-agents/src/mux/mod.rs`](../crates/skbd-agents/src/mux/mod.rs).

## The built-in terminals

Under the `builtin` driver an agent's terminal is a PTY that the daemon owns. Closing the board ends no agent. Each agent's terminal is a tab of its task's details in the board, so every agent session on a task is in one place. [The board](./board.md#terminal-tabs) lists the tabs' keys. A terminal that no task owns shows in [the terminal pane](./board.md#the-terminal-pane).

`skbd focus <id>` on a `builtin` agent opens the task's details on that agent's tab in every open board.

`skbd term` reaches the same terminals from an ordinary terminal.

```bash
skbd term list                 # every terminal the daemon hosts
skbd term open                 # a login shell in a new terminal
skbd term open npm test        # a command in a new terminal
skbd term attach <term>        # show a terminal here
skbd term close <term>         # end its program and forget it
```

In `attach`, `ctrl-\` detaches and leaves the terminal running.

On macOS and Linux a command runs through your login shell, so it is found on the `PATH` a terminal window has. [On Windows](#on-windows) it is started directly.

## The daemon

The daemon hosts the built-in terminals and runs sweeps one at a time for whoever asks. The board asks on its `ui.rescan` timer and when you press `g`.

Any `skbd` command starts the daemon when it is not running. `skbd help`, `skbd scan` and `skbd hook` do not. `SKBD_NO_DAEMON=1` keeps every command from starting it.

`skbd daemon` prints the daemon's pid and every agent of every task that is in a built-in terminal, each with its state.

| State       | Meaning                                                                      |
| ----------- | ---------------------------------------------------------------------------- |
| `working`   | the agent is busy                                                            |
| `blocked`   | the agent has stopped to ask you something                                   |
| `idle`      | the agent has stopped and its terminal is open                               |
| `resumable` | the terminal has ended, and `skbd spawn <id> --resume` brings the agent back |
| `ended`     | the terminal has ended and no session was found                              |

`skbd daemon stop` shuts the daemon down and ends the terminals it hosts. `skbd daemon start` and `skbd daemon restart` do what they say. `skbd daemon --json` prints the same status for a script.

### What closing a terminal ends

Closing a terminal ends its process and everything that process started. That covers children and grandchildren, jobs a shell put in the background, and anything still running in the terminal's session after its own process ended. Each one is hung up on first and is ended outright if it is still running 1.5 seconds later. `skbd daemon stop` does the same for every terminal before the daemon exits. A terminal carried over a reload is closed the same way.

A process that left both the terminal's session and its family, as a daemon does on purpose, is not found and keeps running.

Process trees are read from the process table on macOS and from `/proc` on Linux. On Windows each terminal has a job object, and closing the terminal ends everything in the job.

### Load a newer skbd without ending terminals

A daemon that is another build than the `skbd` on disk reloads at the next `skbd` command or the next thing the board asks of it. You do nothing after installing a new build. `skbd daemon reload` asks for the same thing by hand.

```bash
skbd daemon reload
```

- The daemon keeps its socket and every terminal, and each agent keeps running. On macOS and Linux it also keeps its pid. On Windows a new daemon process takes over and the old one exits.
- Each terminal keeps what it has shown, and output written during the reload is read afterwards.
- The daemon keeps the tokens it was handed.
- An open board is disconnected for a moment and attaches to its terminals again.
- A reload waits for a running sweep to finish.

The daemon refuses to reload when the new `skbd` cannot take its terminals over, and carries on unchanged. It does not try that build again, and `daemon.log` says why it refused. A reload asked for by a command, and not by hand, also waits its turn when a sweep is running, and the next command asks again. A daemon that started before `reload` existed needs one `skbd daemon restart`, which ends its terminals.

Each `skbd` command hands the daemon `LINEAR_TOKEN`, `GH_TOKEN`, `GITHUB_TOKEN` and `SSH_AUTH_SOCK` from its own environment, so a token that changed reaches the next sweep without a restart. A command that lacks one leaves the daemon's value alone. Terminals opened afterwards get every value except `LINEAR_TOKEN`, and a terminal that is already open keeps the environment it started with.

| Path                  | What it is                                        |
| --------------------- | ------------------------------------------------- |
| `<store>/daemon.sock` | the socket it listens on, on macOS and Linux      |
| `<store>/daemon.log`  | the log of what it does                           |
| `<store>/run/`        | the copies of `skbd.exe` it runs from, on Windows |

The daemon leaves after ten minutes with no terminal and no connection. A daemon whose program was rebuilt is replaced the next time a command runs, unless it is hosting a terminal.

### On Windows

`skbd`, the daemon, sweeps and the built-in terminals run on Windows 10 version 1809 or later. The board is a macOS app and does not run on Windows. `skbd board` prints the same columns in a terminal.

The daemon listens on a named pipe that only your user can open. It runs from a copy of `skbd.exe` in `<store>/run/`, so a new build can replace `skbd.exe` while the daemon runs.

**The terminal host.** A Windows console ends with the process that made it. A second process, the terminal host, makes every console and owns each terminal's process and job. The daemon starts the host when the first terminal opens, and the host exits when the daemon has closed its last terminal and disconnected. A host that nobody has been connected to for 30 seconds ends its terminals and exits, so a daemon that crashes takes its terminals with it.

**Reload.** The daemon starts the new build as a second daemon and hands it the terminals. The new daemon attaches to each terminal at the host and reads on from where the old one stopped, and then the old daemon exits. The pid changes and the terminals stay. If the new daemon does not take over within ten seconds, the old one ends it and carries on. A build whose host protocol differs is refused in the same way as one that reads another handoff.

**Starting a program.** There is no login shell in between. The daemon finds the program on its own `PATH` with the extensions in `PATHEXT` and starts it with the arguments as given. `skbd term open` with no command starts `pwsh.exe`, then `powershell.exe` when that is missing, then the interpreter named by `ComSpec`.

**Batch files.** A `.cmd` or `.bat` file is run by `cmd.exe`, which reads the command line a second time. The daemon refuses to start one when an argument holds any of the characters `& | < > ^ % ! "` or a line break. A prompt often does, so an agent installed as a `.cmd` shim fails to start with a message that names the shim. Install the agent's native `.exe` and put it first on `PATH`.

**Closing a terminal.** The host closes the console, which is the hangup. It ends whatever is still in the terminal's job 1.5 seconds later. A process cannot leave the job, so a program that opened a console of its own with `start` is ended too. The daemon forgets an ended terminal after ten minutes, and that also ends anything the terminal left running.

**Attaching.** `skbd term attach` takes the request to send keys as Win32 input records out of what it shows. The terminal you attach from keeps sending plain keys, and `ctrl-\` detaches.

## A task's agents

A task lists any number of agents. Its record keeps them in one ordered list, `agents:`.

```yaml
agents:
  - name: t-owner-repo-123
    mux:
      driver: herdr
      kind: claude
      tabId: w1:t4
      paneId: w1:p4
      agent: t-owner-repo-123
      action: work
      startedAt: 2026-12-08T18:00:00.000Z
    session:
      kind: claude
      id: 11111111-2222-4333-8444-555555555555
      cwd: /Users/you/.skeinboard/worktrees/repo/fix-issue-123
  - mux:
      driver: herdr
      kind: codex
      tabId: w1:t7
      paneId: w1:p7
      agent: t-owner-repo-123-review
      action: review
```

Each entry has up to three parts.

- `name` is what the agent is called on the card.
- `mux` is the agent's terminal. It holds the driver, the kind of agent, the fields the driver finds the terminal by, and the action the agent was given.
- `session` is the session to resume, with its `kind`, its `id` and the directory it ran in.

An agent has no role. Its place in the list decides what it gets.

- **The first entry is the lead agent.** Follow-up jobs go to it. Those are a fix, a round of feedback, a rebase, an `ask` and the fixes a review calls for.
- **Every later entry is an extra agent.** A second reviewer is one. Once an extra agent has stopped, its terminal is closed and its entry is dropped. An extra agent whose terminal is already gone is dropped too.
- **A live extra agent stands in for a lead whose terminal is gone.** The first live one takes the job the lead would have.
- **The lead keeps its place when its terminal ends.** Its entry keeps the session and the name, so the lead can be resumed. A terminal opened for the task while no agent is alive takes the lead's entry. A lead left with no terminal, no session and no name is dropped, and the next entry leads.

Only the first entry can be an agent whose terminal is gone, so the list does not grow.

Extra agents are checked by every sweep, by `skbd cleanup`, and by `skbd spawn` before it sends a job. Three kinds of extra agent are left alone. They are one that is working, one that is blocked, and a reviewer whose review is still in progress. A review is in progress while the task is `running` and the review loop's last step is a review.

When a sweep folds two tasks together, the folded task's agents join the kept task's list after its own.

## Start an agent on a task

```bash
skbd spawn t-owner-repo-123
skbd spawn t-owner-repo-123 --action rebase
skbd spawn t-owner-repo-123 --dry-run
```

`spawn` takes a task id and nothing else. A URL or a bare number is refused. `--dry-run` prints the job, the directory the agent would start in and the first line of what it would be told, and starts nothing.

| Flag                    | What it does                                       |
| ----------------------- | -------------------------------------------------- |
| `--action <name>`       | the job to give the agent. The default is `work`   |
| `--agent claude\|codex` | the agent program for a new tab                    |
| `--say=<text>`          | what to tell the agent, for `ask` and `start`      |
| `--focus`               | bring the agent to the front once it has the job   |
| `--force`               | open a new agent even when the task has a live one |
| `--resume`              | reopen the task's lead agent in the session it had |
| `--dry-run`             | say what would happen and do nothing               |

### Actions

| Action    | What the agent is told to do                                                                           | Needs                                                    |
| --------- | ------------------------------------------------------------------------------------------------------ | -------------------------------------------------------- |
| `work`    | the job the task calls for. See the next section                                                       |                                                          |
| `rebase`  | rebase the task's open PRs with plain git, restack a stack bottom first, and push with a lease         | an open PR whose branch you can push to                  |
| `review`  | review one PR and record a verdict. See [Reviews](./reviews.md)                                        | an open PR                                               |
| `address` | answer the review feedback on the task's own PRs, from GitHub and from its Linear tickets              | an open PR of yours                                      |
| `fix`     | fix what a review of the PR found                                                                      | a `changes-needed` verdict on an open PR you can push to |
| `ask`     | whatever `--say` holds, followed by everything the task holds                                          |                                                          |
| `start`   | the first brief of a task made by [`skbd launch`](./worktrees.md#start-a-task-with-no-issue-behind-it) | `--say`                                                  |

`ask` with no text tells the agent to read the task, say what it needs next and wait. `ask` leaves the task's status alone. Every other action sets it to `running`.

The `address` brief quotes the comments on the task's Linear tickets when a refetch has saved them. Run `skbd scan --task <id>` first, or the agent is told to read the tickets itself.

### How "work" picks the job

`work` reads the task's refs and picks one of five jobs.

| The task has                                                          | Job      | What happens                                                                                         |
| --------------------------------------------------------------------- | -------- | ---------------------------------------------------------------------------------------------------- |
| no open PR, and a GitHub issue                                        | issue    | a worktree is made for the issue and the agent starts in it with the issue brief                     |
| no open PR, and only Linear tickets                                   | ticket   | the agent reads the ticket, works out which repo it belongs in, cuts a worktree and opens a draft PR |
| an open PR with failing CI                                            | CI       | the agent finds out why the check is red, starting with whether the base branch fails the same way   |
| an open PR with changes requested that the author still has to answer | feedback | the agent gets the `address` brief                                                                   |
| any other open PR                                                     | PR       | the agent works out what the PR needs next to land and reports before changing anything              |

The rows are checked in that order. Failing CI on a fork branch that takes no push from you is skipped, because the fix is its author's.

The board also starts `work` by itself when a sweep finds failing checks on an open PR of yours. The agent gets the same "fix CI" brief as the card menu's item. It happens once for each commit, so a fix that leaves the checks red is not retried until the PR has a new commit. At most two of these agents work at a time. A task in a review loop, a task with a queued review, and a task whose agent is working or asking are left alone. Set `work.fixCi` to `off` to stop it.

`work` on an issue or a ticket also starts a review loop on the PR it opens. [Reviews](./reviews.md) covers the loop.

## Briefs

The agent's prompt comes from a fixed template for the action, filled in from the task's record. Longer briefs are written to a file, and the agent is told one line that names the file.

```text
<store>/briefs/<id>.md
```

A task has one brief file, and the next job overwrites it. An issue, ticket or `ask` brief ends with what the task already holds, which is each ticket's saved text, its issues, its PRs and the notes on the record.

Your own instructions for a repo are added to the brief as a section of their own. [Prompts](./prompts.md) covers the `prompts` setting.

## Where the job goes

A job goes to the task's lead agent. `spawn` closes the task's extra agents that have stopped, and then looks at the lead before it opens anything.

1. **The lead is live.** The job is sent to it as a message, so the agent that fixed CI is the one asked to rebase. An agent that is blocked is refused, because a pasted prompt would answer the question it is asking. Answer it first, or pass `--force`.
2. **The lead is gone and its session is on record.** A new tab opens on the lead's resume command, in the directory the session ran in, with the job as its first message.
3. **Neither.** A new tab opens and a fresh agent starts on the brief, in the lead's place.

When the lead's terminal is gone and an extra agent is alive, the first live one gets the job. In practice that is an extra agent that is working or in the middle of a review. One that has stopped is closed first, and the job then reopens the lead.

`--force` with a live agent starts a fresh agent and adds it to the end of the task's list. The live agent keeps its terminal and stays the lead. The fresh one is an extra agent, so it is closed once it stops. With no agent alive, `--force` opens a fresh agent in the lead's place.

Every job that changes code runs in the task's worktree. `spawn` finds that worktree before any of the three cases, and makes it when the task has none. [Worktrees](./worktrees.md#how-a-task-gets-its-worktree) covers which directory it is.

A `review` and an `ask` run in the task's worktree only when one already exists, and they make none. With no worktree, the agent starts in the repo's main checkout. A review's brief then tells the agent to read the PR through `gh` as its reviewer would see it, and not to check the PR out there. [Worktrees](./worktrees.md#a-review-makes-no-worktree) covers the rule.

Four cases skip the saved session and start a fresh agent. They are a `review`, `work` on a PR with changes requested, `--force`, and a session whose directory no longer exists.

## Resume an agent

```bash
skbd spawn t-owner-repo-123 --resume
```

`--resume` reopens the task's lead agent in its saved session and sends it nothing. The agent comes back with everything it had read and waits. The task's status does not change. With no session on record, the command says so and a fresh agent picks the task up with the action it last had. A task whose lead agent is still live is refused.

The session is found from the agent's own saved sessions. It is the newest one that began after the agent opened and whose first prompt names the task. It is written to the agent's entry in the record as `session` when the task lets go of the agent's terminal.

## Find and focus agents

```bash
skbd agents                            # every agent of every task, blocked first
skbd agents --json
skbd focus t-owner-repo-123            # bring the agent that needs you to the front
skbd focus t-owner-repo-123 --agent 2  # bring the second agent in its list to the front
```

`skbd agents` prints one row for each agent, so a task with two agents has two rows. Each JSON row has a `position`, which is the agent's place in its task's list, counted from 1.

`focus` switches to the agent and raises the app it runs in. On a task with several agents it picks the one that needs you. That is a blocked agent, then an idle one, then a working one. `--agent <n>` picks an agent by its place in the list, counted from 1. Under `builtin` it opens the task's details in the board on the agent's tab. Under tmux it raises the terminal of whoever is attached, and opens a new terminal attached to the session when nobody is. `focus` takes any way of naming a task, and fails when the agent is gone.

## Move agents to another multiplexer

```bash
skbd move                               # every agent, to the chosen multiplexer
skbd move t-owner-repo-123 --to tmux    # every agent the task lists
skbd move t-owner-repo-123 --agent 2    # one agent, by its place in the list
skbd move --dry-run
```

`move` ends each agent where it is and resumes its session under the other driver. An agent that is working or blocked stays where it is unless you pass `--force`. A line about the lead starts with the task id, and a line about an extra agent starts with `<id> agent <n>`. Two agents never resume the same session. The earlier one in the list keeps it.

## Agent states

An agent's state is read live from the multiplexer each time it is shown. It is never stored on the record.

| State     | Meaning                                |
| --------- | -------------------------------------- |
| `working` | the agent is doing something           |
| `blocked` | the agent stopped to ask you something |
| `idle`    | the agent is quiet                     |
| `gone`    | the tab or session no longer exists    |

A task with several agents reads as one. It is working while any agent is working. With none working, it is blocked while any agent is blocked. Otherwise every agent has stopped.

`idle` does not mean finished. No multiplexer can tell an agent that is done from one that is waiting, so only the task's status says the work ended. `skbd agents` lists blocked and idle agents first because both need a look.

Under `builtin`, Claude Code reports through hooks that run `skbd hook claude-state` inside the terminal. The board passes them to each Claude it starts, so they need no setup and nothing is written to your Claude settings. The daemon names the terminal in `SKBD_TERM`. A Claude that ends its turn while a background command or subagent of its own is still running reads as `working`, because that work wakes it again.

Codex reports the same way once its hook is installed:

```sh
skbd hooks codex            # add the hook to ~/.codex/hooks.json
skbd hooks codex --remove   # take it out
```

Codex skips a hook it has not been told to trust, so run `/hooks` in Codex once and trust it. The hook does nothing in a Codex that is not in a built-in terminal. With it, a Codex about to show an approval prompt reads as `blocked`.

Without the hook, a Codex's state comes from its session file under `~/.codex/sessions`. A turn that has started and not ended reads as `working`, and a finished or interrupted turn reads as `idle`. A Codex waiting on an approval prompt then reads as `working`, because the session file does not record the prompt. Any other agent with no hooks reads as `working` while it has written something in the last five seconds and as `idle` otherwise.

Codex in a built-in terminal starts with `--no-daemon` when the installed Codex has that flag, so it does not join Codex's shared background server.

Under tmux, Codex has no hooks, so it reads as `working` for as long as it lives. A tmux session you started by hand reads as `idle`.

[The board](./board.md) describes how each state moves a card.

## Adopt an agent you started yourself

Run `adopt` inside the terminal the agent is in.

```bash
skbd adopt 123
skbd adopt https://github.com/owner/repo/pull/130
```

`adopt` reads which pane it is in from the environment the multiplexer sets and writes that to the task. It starts nothing. The task is marked `running`, unless its status is terminal. Run by an agent, it also records the agent's session, so the agent can be resumed later.

- A link that no task holds gets a task first, with its title read from GitHub.
- An agent follows one task at a time. Every other task tied to that pane lets go of it.
- A terminal the task already lists has its entry updated in place. Any other terminal becomes the lead's.
- `--force` repoints a task that already has a live agent.
- `--driver <name>` says which multiplexer when the environment does not.
- The board never closes an adopted pane. A finished task forgets it.

`--clear` does the opposite.

```bash
skbd adopt 123 --clear
```

The task lets its lead agent go. The lead's entry keeps the session and the name for a later resume. A `running` status goes back to `pr-open` when the task has a PR and to `triaged` when it has none. The agent's tab stays open.

`--clear --agent <n>` lets go of the agent at that place in the list, counted from 1. An extra agent is forgotten whole, session included.

## Idle agents are closed

An agent that the board opened and that has read `idle` for longer than `agents.idleClose` has its tab closed. The default is two hours.

```bash
skbd config set agents.idleClose 45m
skbd config set agents.idleClose off
```

The check runs after every sweep, after every single-task refetch and in `skbd cleanup`. The first check that sees an agent idle records the time, and a later one closes it once the limit has passed. A working agent, a blocked agent, an adopted agent and a pane shared with another task are never closed for idling.

The agent's session is recorded before the tab closes, so `skbd spawn <id> --resume` brings it back.

An extra agent does not wait for the limit. It is closed once it has stopped, and the note reads `its extra agent has stopped, so closed`. One whose terminal went away first is dropped with `its extra agent was already gone`. [A task's agents](#a-tasks-agents) covers which extra agents are left alone.

## How an agent reports back

Each brief ends with the command that tells the board the job is over. An agent you start by hand can run the same commands.

| Command                                             | When                                                                          |
| --------------------------------------------------- | ----------------------------------------------------------------------------- |
| `skbd note <id> "..."`                              | to record what it found or did                                                |
| `skbd finish <id> --pr <url>`                       | it opened a pull request. The PR is attached and the status becomes `pr-open` |
| `skbd set <id> pr-open`                             | a CI fix, a rebase, a round of feedback or a review fix is pushed             |
| `skbd set <id> needs-input --note "..."`            | it needs an answer from you                                                   |
| `skbd set <id> failed --note "..."`                 | it could not finish                                                           |
| `skbd set <id> done`                                | the work ended with no PR to open                                             |
| `skbd start <id> --worktree <path> --branch <name>` | it cut a worktree for a Linear ticket                                         |
| `skbd verdict <id> passed\|changes-needed`          | a review is over. See [Reviews](./reviews.md)                                 |

[Tasks and records](./tasks.md) describes each command.

## Turn agents off

`skbd ui --no-spawn` opens the board with agents off. It sets `SKBD_NO_SPAWN` for the app and every command the app runs. Under that variable no agent is opened and none is sent a message, and `skbd spawn` fails with a message that says so. Cards queue their jobs as [requests](./tasks.md#queue-work-for-a-drainer).

`skbd launch --no-spawn` makes the task and its worktrees and starts no agent.
