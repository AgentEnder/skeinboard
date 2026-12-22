# Agents

Skeinboard can put a coding agent on a task. The agent runs in a terminal of its own, in a tab or session named after the task, and reads a brief built from what the task's record holds. The task records where each of its agents is, so the board can show an agent's state and take you to it.

You start, reach and resume agents from the board. The commands that agents and scripts use are at [the end of the page](#from-the-command-line).

## Start an agent on a task

![An agent at work in a tab of its task](../docs-site/public/pictures/agent-working.jpg)

Select a card and press `w`, or press the card's job button. The button's label names the job the task calls for.

| Label                | The task has                                            | What the agent does                                                                                  |
| -------------------- | ------------------------------------------------------- | ---------------------------------------------------------------------------------------------------- |
| **work it**          | no open PR, and a GitHub issue                          | a worktree is made for the issue, and the agent starts in it with the issue brief                    |
| **work it**          | no open PR, and only Linear tickets                     | the agent reads the ticket, works out which repo it belongs in, cuts a worktree and opens a draft PR |
| **fix CI**           | an open PR with failing CI                              | the agent finds out why the check is red, starting with whether the base branch fails the same way   |
| **address feedback** | an open PR with changes requested that are not answered | the agent answers the review feedback                                                                |
| **look at PR**       | any other open PR                                       | the agent works out what the PR needs next to land and reports before changing anything              |

The rows are checked in that order. Failing CI on a fork branch that takes no push from you is skipped, because the fix is its author's.

The job button is on cards in **to start** and **your move**. The card menu has the same item for cards in **with others** too. The button shows three pulsing dots while the agent's terminal opens, which takes a few seconds, and the card then moves to **in motion**.

The other jobs have their own buttons and menu items.

| Job                        | On the card                       | In the card menu                   | In the details                |
| -------------------------- | --------------------------------- | ---------------------------------- | ----------------------------- |
| rebase the task's open PRs | **rebase**, and the `b` key       | **rebase**                         | **rebase**                    |
| review a PR                | **review PR** or **review again** | **review PR**                      | **review PR**                 |
| answer waiting comments    | **address feedback**              | **address feedback**               | **address feedback**          |
| start a review loop        |                                   | **review and fix until it passes** |                               |
| something you type         |                                   | **launch agent…**                  | **launch…** beside **agents** |

The board refetches the task before it sends the waiting comments, so the brief quotes the comments on the task's Linear tickets.

A job on an issue or a ticket also starts a review loop on the PR it opens. [Reviews](./reviews.md) covers reviews and the loop.

### What the board starts by itself

The board starts **fix CI** by itself when a sweep finds failing checks on an open PR of yours. It happens once for each commit, so a fix that leaves the checks red is not retried until the PR has a new commit. At most two of these agents work at a time. A task in a review loop, a task with a queued review, and a task whose agent is working or asking are left alone. Set `work.fixCi` to `off` in the settings window to stop it.

The board tells stacked tasks to **restack** when the PR under them moves. When an agent lets go of a task, the board reads the task's PRs again. If a PR has a last commit it did not have when the agent started, each task stacked directly on that task is sent the `restack` job. Its agent moves the task's own branch onto the new tip and pushes, which tells the tasks stacked on it in turn. A task whose agent is working or asking is told once the agent is free. A held task, a finished task and a task whose stacked PR is somebody else's or takes no push are left alone. The board has to be open when the agent finishes, because it is the board that notices. Set `work.restack` to `off` in the settings window to stop it.

The board also opens queued reviews and drives review loops. [Reviews](./reviews.md) covers both.

## Tell an agent something

Right-click a card and pick **launch agent…**. A box opens for what the agent should do. Press `cmd-enter` to start it, or `esc` to cancel.

The agent gets what you typed, then the task's tickets, issues, PRs and notes. With nothing typed, the agent reads the task, says what it needs next and waits. This job leaves the task's status alone. Every other job sets it to `running`.

The menu item changes with the state of the task's agent.

| Item               | Shown when                      | What happens                                                                                   |
| ------------------ | ------------------------------- | ---------------------------------------------------------------------------------------------- |
| **launch agent…**  | the task has no agent           | a new agent starts on what you typed                                                           |
| **message agent…** | the task's agent is alive       | the live agent is told what you typed, and no second one starts                                |
| **message agent…** | the task's agent has stopped    | the agent is resumed in its own session and told what you typed                                |
| **replace agent…** | the task has an agent on record | a new agent starts on what you typed, and the old one keeps its terminal                       |
| **add agent…**     | the task has a live agent       | a second agent of the kind you pick starts beside the live one, named for the role you give it |

The details have **launch…** or **message…** beside **agents**.

## Where the job goes

A job goes to the task's lead agent. Skeinboard closes the task's extra agents that have stopped, and then looks at the lead before it opens anything.

1. **The lead is live.** The job is sent to it as a message, so the agent that fixed CI is the one asked to rebase. An agent that is blocked is refused, because a pasted prompt would answer the question it is asking. Answer it first, or pick **replace agent…**.
2. **The lead is gone and its session is on record.** A new terminal opens on the lead's resume command, in the directory the session ran in, with the job as its first message.
3. **Neither.** A new terminal opens and a fresh agent starts on the brief, in the lead's place.

When the lead's terminal is gone and an extra agent is alive, the first live one gets the job. In practice that is an extra agent that is working or in the middle of a review. One that has stopped is closed first, and the job then reopens the lead.

**replace agent…** beside a live agent starts a fresh agent and adds it to the end of the task's list. The live agent keeps its terminal and stays the lead. The fresh one is an extra agent, so it is closed once it stops. With no agent alive, the fresh agent opens in the lead's place.

Every job that changes code runs in the task's worktree. Skeinboard finds that worktree before any of the three cases, and makes it when the task has none. [Worktrees](./worktrees.md#how-a-task-gets-its-worktree) covers which directory it is.

A review and a typed job run in the task's worktree only when one already exists, and they make none. With no worktree, the agent starts in the repo's main checkout. A review's brief then tells the agent to read the PR through `gh` as its reviewer would see it, and not to check the PR out there. [Worktrees](./worktrees.md#a-review-makes-no-worktree) covers the rule.

Four cases skip the saved session and start a fresh agent. They are a review, **address feedback** on a PR with changes requested, **replace agent…**, and a session whose directory no longer exists.

## Find and focus agents

| To                                     | Do this                                                                     |
| -------------------------------------- | --------------------------------------------------------------------------- |
| go to one task's agent                 | press `f` on the card, its **focus** button, or **focus agent** in the menu |
| go to the agent that is waiting on you | click **● N blocked** in the header                                         |
| go to the agent that most needs a look | press `cmd-j`, or click **terminals** in the footer                         |
| see every agent of one task            | open the card's details, where each agent has a tab                         |
| see which agents are waiting on you    | look in **your move** for the `? agent is asking` chip                      |

A card's chip shows the state of its lead agent, and each extra agent with a terminal has one more chip. In the details, each agent has a tab named by its job and kind, with its state. The **agents** fact counts them, as in `2, in their tabs`.

Focus picks the agent that needs you on a task with several. That is a blocked agent, then an idle one, then a working one. An agent in a built-in terminal opens as a tab of the task's details. An agent in herdr, tmux or Orca comes to the front in that app, and its tab in the details has one button, such as **Open in tmux**, that does the same. Under tmux, focus raises the terminal of whoever is attached, and opens a new terminal attached to the session when nobody is.

When the agent's terminal is gone, focus fails and the board offers **resume agent**.

## Resume an agent

A card whose agent is gone says `its agent's tab is gone` and has a **resume agent** button. The card menu has **resume agent**, and the details have **resume** beside **agents**.

Resume reopens the task's lead agent in its saved session and sends it nothing. The agent comes back with everything it had read and waits. The task's status does not change. With no session on record, a fresh agent picks the task up with the job it last had.

The session is found from the agent's own saved sessions. It is the newest one that began after the agent opened and whose first prompt names the task. It is written to the agent's entry in the record as `session` when the task lets go of the agent's terminal.

Sending a job to a task whose agent is gone resumes the session and gives it the job in one step.

## Let an agent go

Pick **detach agent** in the card menu. The task lets its lead agent go, and the agent's terminal stays open. The lead's entry keeps the session and the name for a later resume. A `running` status goes back to `pr-open` when the task has a PR and to `triaged` when it has none.

## Agent states

An agent's state is read live from the multiplexer each time it is shown. It is never stored on the record.

| State     | Meaning                                |
| --------- | -------------------------------------- |
| `working` | the agent is doing something           |
| `blocked` | the agent stopped to ask you something |
| `idle`    | the agent is quiet                     |
| `gone`    | the tab or session no longer exists    |

An agent that says it is working in a built-in terminal that has shown nothing new for five minutes is marked `idle`. A working agent redraws its terminal every second, so a still one has stopped without saying so. An agent that is `blocked` stays blocked.

A task with several agents reads as one. It is working while any agent is working. With none working, it is blocked while any agent is blocked. Otherwise every agent has stopped.

`idle` does not mean finished. No multiplexer can tell an agent that is done from one that is waiting, so only the task's status says the work ended. Look at an idle agent.

Under `builtin`, Claude Code reports through hooks that run `skbd hook claude-state` inside the terminal. The board passes them to each Claude it starts, so they need no setup and nothing is written to your Claude settings. The daemon names the terminal in `SKBD_TERM`, so a program or a skill can also tell from it that it runs under the board. A Claude that ends its turn while a background command or subagent of its own is still running reads as `working`, because that work wakes it again.

Codex reports the same way once its hook is installed. The hook is installed from a terminal.

```sh
skbd hooks codex            # add the hook to ~/.codex/hooks.json, through the codex plugin
skbd hooks codex --remove   # take it out
```

Codex skips a hook it has not been told to trust, so run `/hooks` in Codex once and trust it. The hook does nothing in a Codex that is not in a built-in terminal. With it, a Codex about to show an approval prompt reads as `blocked`.

Without the hook, a Codex's state comes from its session file under `~/.codex/sessions`. A turn that has started and not ended reads as `working`, and a finished or interrupted turn reads as `idle`. A Codex waiting on an approval prompt then reads as `working`, because the session file does not record the prompt. Any other agent with no hooks reads as `working` while it has written something in the last five seconds and as `idle` otherwise.

Codex in a built-in terminal starts with `--no-daemon` when the installed Codex has that flag, so it does not join Codex's shared background server.

Under tmux, Codex has no hooks, so it reads as `working` for as long as it lives. A tmux session you started by hand reads as `idle`.

[The board](./board.md) describes how each state moves a card.

## Supported agents

Two agent programs are built in.

|                  | Claude Code                               | Codex                                                          |
| ---------------- | ----------------------------------------- | -------------------------------------------------------------- |
| Name             | `claude`                                  | `codex`                                                        |
| Program          | `claude`                                  | `codex`                                                        |
| Resume command   | `claude --resume <id>`                    | `codex resume <id>`                                            |
| Saved sessions   | `~/.claude/projects/<project>/<id>.jsonl` | `~/.codex/sessions/<yyyy>/<mm>/<dd>/rollout-<time>-<id>.jsonl` |
| Session variable | `CLAUDE_CODE_SESSION_ID`                  | `CODEX_THREAD_ID`                                              |

The `agent` setting picks who gets new work, and it defaults to `claude`. Change it in the **Agents** section of the settings window (`cmd-,`). `SKBD_AGENT` overrides the setting for one run.

A task remembers the kind of agent it last had, so a later job on that task goes to the same kind.

The briefs are the same for both agents. Some of them name Claude Code skills by slash command.

## Multiplexers

The agent's terminal is hosted by a driver. Four ship with Skeinboard.

| Driver    | An agent is                                                          | State comes from                                                                         |
| --------- | -------------------------------------------------------------------- | ---------------------------------------------------------------------------------------- |
| `builtin` | a terminal the daemon owns, shown as a tab of the task's details     | hooks that Claude Code runs, and for any other agent how recently it wrote something     |
| `herdr`   | a tab in the `skeinboard` workspace, labelled with the task id       | herdr's own agent detection                                                              |
| `tmux`    | a detached session named after the task, on a tmux server of its own | hooks that Claude Code runs, which write the state to `<store>/mux/tmux/<session>.state` |
| `orca`    | a terminal in the Orca app                                           | `orca agent list`                                                                        |

The footer's **agents** label names the driver in use, such as `agents · builtin`. Click it to switch to the next driver. **Board > Agents Run In** lists every driver, and **Wherever the Board Was Started** forgets the choice. The label turns red when its driver is not reachable.

With nothing chosen, the label ends in `· auto` and the driver follows the terminal the board was started in. Inside a built-in terminal it is `builtin`, inside an Orca terminal it is Orca, inside a tmux pane it is tmux, and inside herdr it is herdr. Anywhere else it is `builtin`. `SKBD_MUX` overrides everything for one run.

A task records the driver that opened its agent. Changing the driver does not strand agents that are already running.

`herdr.space` names the herdr workspace and `tmux.socket` names the tmux server. Both default to `skeinboard`. A tmux session is not on screen until you attach to it.

```bash
tmux -L skeinboard attach -t t-owner-repo-123
```

### A driver of your own

An executable file at `<store>/drivers/<name>`, with no extension, adds a driver. It then appears under **Board > Agents Run In**. Skeinboard runs the file with a verb as its first argument and a JSON object on stdin, and reads JSON from stdout.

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

Under the `builtin` driver an agent's terminal is a PTY that the daemon owns. Closing the board ends no agent. Each agent's terminal is a tab of its task's details in the board, so every agent session on a task is in one place. [The board](./board.md#agent-tabs) lists the tabs' keys.

A terminal that no task owns shows in [the terminal pane](./board.md#the-terminal-pane). **+ shell** in the pane, or `cmd-t`, opens a login shell there.

On macOS and Linux a command runs through your login shell, so it is found on the `PATH` a terminal window has. [On Windows](#on-windows) it is started directly.

## The daemon

The daemon hosts the built-in terminals and runs sweeps one at a time for whoever asks. The board asks on its `ui.rescan` timer and when you press `g`.

The board starts the daemon when it is not running, and so does any `skbd` command except `skbd help`, `skbd scan` and `skbd hook`. `SKBD_NO_DAEMON=1` keeps anything from starting it.

A built-in terminal is in one of five states.

| State       | Meaning                                             |
| ----------- | --------------------------------------------------- |
| `working`   | the agent is busy                                   |
| `blocked`   | the agent has stopped to ask you something          |
| `idle`      | the agent has stopped and its terminal is open      |
| `resumable` | the terminal has ended, and a resume brings it back |
| `ended`     | the terminal has ended and no session was found     |

The daemon leaves after ten minutes with no terminal and no connection.

### What closing a terminal ends

Closing a terminal ends its process and everything that process started. That covers children and grandchildren, jobs a shell put in the background, and anything still running in the terminal's session after its own process ended. Each one is hung up on first and is ended outright if it is still running 1.5 seconds later. Stopping the daemon does the same for every terminal before the daemon exits. A terminal carried over a reload is closed the same way.

A process that left both the terminal's session and its family, as a daemon does on purpose, is not found and keeps running.

Process trees are read from the process table on macOS and from `/proc` on Linux. On Windows each terminal has a job object, and closing the terminal ends everything in the job.

### Load a newer skbd without ending terminals

A daemon that is another build than the `skbd` on disk reloads at the next `skbd` command or the next thing the board asks of it. You do nothing after installing a new build.

- The daemon keeps its socket and every terminal, and each agent keeps running. On macOS and Linux it also keeps its pid. On Windows a new daemon process takes over and the old one exits.
- Each terminal keeps what it has shown, and output written during the reload is read afterwards.
- The daemon keeps the tokens it was handed.
- An open board is disconnected for a moment and attaches to its terminals again.
- A reload waits for a running sweep to finish.

The daemon refuses to reload when the new `skbd` cannot take its terminals over, and carries on unchanged. It does not try that build again, and `daemon.log` says why it refused.

The board has its own button for a newer build of the app. **↻ relaunch** appears in the header, and a click restarts the board in that build.

Each `skbd` command hands the daemon `LINEAR_TOKEN`, `GH_TOKEN`, `GITHUB_TOKEN` and `SSH_AUTH_SOCK` from its own environment, so a token that changed reaches the next sweep without a restart. A command that lacks one leaves the daemon's value alone. Terminals opened afterwards get every value except `LINEAR_TOKEN`, and a terminal that is already open keeps the environment it started with.

| Path                  | What it is                                        |
| --------------------- | ------------------------------------------------- |
| `<store>/daemon.sock` | the socket it listens on, on macOS and Linux      |
| `<store>/daemon.log`  | the log of what it does                           |
| `<store>/run/`        | the copies of `skbd.exe` it runs from, on Windows |

### On Windows

`skbd`, the daemon, sweeps and the built-in terminals run on Windows 10 version 1809 or later. The board is a macOS app and does not run on Windows. `skbd board` prints the same columns in a terminal, and every operation on this page is a command there.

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

- **The first entry is the lead agent.** Follow-up jobs go to it. Those are a fix, a round of feedback, a rebase, a typed job and the fixes a review calls for.
- **Every later entry is an extra agent.** A second reviewer is one. Once an extra agent has stopped, its terminal is closed and its entry is dropped. An extra agent whose terminal is already gone is dropped too.
- **A live extra agent stands in for a lead whose terminal is gone.** The first live one takes the job the lead would have.
- **The lead keeps its place when its terminal ends.** Its entry keeps the session and the name, so the lead can be resumed. A terminal opened for the task while no agent is alive takes the lead's entry. A lead left with no terminal, no session and no name is dropped, and the next entry leads.

Only the first entry can be an agent whose terminal is gone, so the list does not grow.

Extra agents are checked by every sweep, by cleanup, and before a job is sent. Three kinds of extra agent are left alone. They are one that is working, one that is blocked, and a reviewer whose review is still in progress. A review is in progress while the task is `running` and the review loop's last step is a review.

When a sweep folds two tasks together, the folded task's agents join the kept task's list after its own.

## Actions

Each job has an action name. The name is in the tooltip of the agent's chip on the card, in its tab's label and in the record.

| Action    | What the agent is told to do                                                                              | Needs                                                    |
| --------- | --------------------------------------------------------------------------------------------------------- | -------------------------------------------------------- |
| `work`    | the job the task calls for. See [Start an agent on a task](#start-an-agent-on-a-task)                     |                                                          |
| `rebase`  | rebase the task's open PRs with plain git, restack a stack bottom first, and push with a lease            | an open PR whose branch you can push to                  |
| `restack` | move the task's own stacked PRs onto the new tip of the PR under each, and push with a lease              | an open PR you can push to that sits on another open PR  |
| `review`  | review one PR and record a verdict. See [Reviews](./reviews.md)                                           | an open PR                                               |
| `address` | answer the review feedback on the task's own PRs, from GitHub and from its Linear tickets                 | an open PR of yours                                      |
| `fix`     | fix what a review of the PR found                                                                         | a `changes-needed` verdict on an open PR you can push to |
| `ask`     | whatever you typed, followed by everything the task holds                                                 |                                                          |
| `start`   | the first brief of a task made with [**+ new task**](./worktrees.md#start-a-task-with-no-issue-behind-it) | what you typed                                           |

## Briefs

The agent's prompt comes from a fixed template for the action, filled in from the task's record. The brief is written to a file, and the agent is told one line that names the file.

```text
<store>/briefs/<id>.md
<store>/briefs/<id>.review.md
```

A task has one brief file for its own agent, and the next job overwrites it. A review runs beside that agent, so its brief goes in the second file. An issue, ticket or `ask` brief ends with what the task already holds, which is each ticket's saved text, its issues, its PRs and the notes on the record.

Your own instructions for a repo are added to the brief as a section of their own. [Prompts](./prompts.md) covers the `prompts` setting.

## Agents tell each other things

Every brief ends with a section on the other agents the board runs. It tells the agent three things:

- `skbd agents` lists every agent with its task, its open PRs and its state.
- `skbd show <id>` shows what a task holds.
- `skbd tell` sends a message to the agent on another task.

An agent uses `skbd tell` when its work meets another task's work. A rebase onto another task's PR and a change to code another PR also changes are the usual cases.

| The other task                        | What `skbd tell` does                                                                                           |
| ------------------------------------- | --------------------------------------------------------------------------------------------------------------- |
| has an agent that is working or idle  | types the message into that agent's terminal                                                                    |
| has an agent blocked on a question    | types nothing, because a paste would answer the question                                                        |
| has no agent, or its terminal is gone | brings its lead agent back in its session to read the message, or starts a fresh agent when there is no session |
| is finished                           | starts nothing                                                                                                  |

An agent started for a message gets the `ask` brief with the message in it, and is told that no person asked. Where no agent can start, for example with no checkout of the repo, the command says why.

The message is added to the other task's record in every case, so an agent that picks the task up later reads it in its brief.

A message names the task it came from, which is the task whose agent ran the command. It tells the reader how to answer, that another agent wrote it, and that it does not widen the reader's task. A message is at most 4,000 characters. One with several lines, or longer than 400 characters, is written to `<store>/messages/` and the agent is told to read the file.

### An approval you gave goes with the message

An agent does not take another agent's word that you approved something. A message that reports an approval tells its reader that this is the sender's account, and to ask you with `skbd ask-user` when it needs your word. The card then shows the question, where a silent wait would look idle.

The board can carry your word itself. Each answer you give to `skbd ask-user` is kept in `<store>/answers/`, and the agent that asked is told the answer's id. That agent sends the answer on with `--cite`:

```sh
skbd tell owner/repo#123 "The socket path design is approved, so reshape the host API." --cite q-1765792800000-4242
```

The board puts your question and answer at the top of the message, marked as the board's record, with the sender's words below. An agent can cite only an answer given to its own task. The reader still decides whether your answer covers its own change, and asks you where it does not.

Only the board's window records an answer, and no `skbd` command does. The answers are plain files in the store, though, so this guards against an agent that is mistaken or misled, and it does not stop one that edits the store.

## An agent asks you a question

An agent that needs a decision from you asks with `skbd ask-user`, and waits for the answer.

```bash
skbd ask-user "Which base should this go on?" --option "master: the default" --option "release: ships sooner"
```

![A question from an agent, in a form under its terminal](../docs-site/public/pictures/agent-asks.jpg)

The board plays its alert, sends a notification and shows **? 1 question** in the header. The task moves to **your move** with the reason `agent asks`. Press the header button, or open the task's details, to see the form. It sits under the agent's terminal, and under the details on the other tab.

| To                      | Do this                                                                                      |
| ----------------------- | -------------------------------------------------------------------------------------------- |
| pick a choice           | press it. A question marked **pick any** takes several                                       |
| type an answer          | click the box under the choices and type. A typed answer can stand alone or go with a choice |
| send                    | press **send**, or `cmd-enter` in a box. Every question needs a choice or some text          |
| go back to the terminal | press `esc` in a box, or click the terminal                                                  |
| take the question down  | press **dismiss**. The agent is told it was cancelled                                        |

What you picked and typed is kept while the question waits, so you can read the terminal and come back.

| Flag                              | Does                                                                                                              |
| --------------------------------- | ----------------------------------------------------------------------------------------------------------------- |
| `--option "label: what it means"` | adds a choice. Repeat it for each one. With none, the answer is typed                                             |
| `--multi`                         | lets you pick more than one choice                                                                                |
| `--header "Base"`                 | a short label shown before the question                                                                           |
| `--json <file>`                   | asks up to four questions at once, from `{"questions": [...]}` in the shape Claude Code's own question tool takes |
| `--wait 4h`                       | how long the command waits                                                                                        |

The command prints the outcome on its first line and each question with its answer after it.

```text
skbd ask-user: status=answered

Q: Which base should this go on?
A: release
A (typed): but rebase onto master before merging
```

The first line is `status=cancelled` when you dismissed the question and `status=timeout` when nobody answered within `--wait`. The question is one JSON file in `<store>/asks` until it is answered.

A question outlives its command. When the wait runs out, or the agent stops the command, the question stays on the board. A question records the agent that asked it. Answer it then and the board sends the answers to that agent as a message. When its terminal is gone, as after an agent was closed for sitting idle, that agent comes back in its session to read them, and no other agent of the task is told. An agent you detached is not brought back, and its answers stay in the task's notes.

A draft shown with `skbd preview` outlives its command the same way, and a later decision reaches the agent as a message. Only an agent on a task can ask this way.

### Claude's own question tool is turned away

Every brief tells the agent to ask with `skbd ask-user`. In a built-in terminal the board also enforces it for Claude Code. The hook the board gives each Claude refuses the `AskUserQuestion` tool, saves the questions to a file, and tells the agent the `skbd ask-user --json <file>` command to run in its place. The refusal applies only in the terminal of a task's agent, so a Claude you start yourself in a shell tab asks as usual. Codex has no such tool, so it has the brief alone.

## An agent shows you a draft

An agent that has written something for another person to read can put it in front of you first. It runs `skbd preview` on the file and waits for your verdict.

```bash
skbd preview /tmp/pr-body.md --title "PR body for owner/repo#12" --on-accept "post it as you"
```

![A draft PR body on the right, beside the terminal of the agent that wrote it](../docs-site/public/pictures/draft.jpg)

The board plays its alert, sends a notification and shows **✎ 1 draft to read** in the header. Press it to open the draft. The text shows as rendered markdown, with the line number of each block beside it. A block is a paragraph, a heading, a list item, a table or a piece of code. An HTML comment shows as it is written, because markdown would hide it.

Your notes sit under the block they point at, and so does the box you write one in. An edit opens the block's markdown in place. It is a suggestion and does not change the agent's file. A block you changed has a green bar and **× put back**, which returns it to what the agent wrote. A block with a note has an amber bar.

| To                                | Do this                                                                              |
| --------------------------------- | ------------------------------------------------------------------------------------ |
| move between blocks               | press `↑` and `↓`, or `k` and `j`                                                    |
| note on a block                   | press **+** beside it, or `c`                                                        |
| note on some words                | drag across them, then press `c` or **+**. `cmd-k` does the same                     |
| note on the whole draft           | press `shift-cmd-k` or **note on all**                                               |
| suggest an edit                   | press **✎** beside the block, or `e`                                                 |
| take a block out                  | edit it and leave it empty                                                           |
| change a note you kept            | click it                                                                             |
| keep the note or the edit in hand | press `cmd-enter`. `esc` drops it                                                    |
| take a note back                  | press the **×** on it                                                                |
| put the draft away for now        | press `esc` or **later**. The agent keeps waiting, and your notes and edits are kept |
| give your verdict                 | press **approve**, **ask for changes** or **reject**                                 |

With no box open, `cmd-enter` gives the verdict the draft has earned so far. That is **approve** when there are no notes or edits, and **ask for changes** when there are any. When the agent passed `--on-accept`, the draft says what approving lets the agent do, above the text. A note or an edit still open when you press a verdict goes with it. **discard** takes the draft down with no verdict.

The command prints the outcome on its first line, then the notes and the edits. Each note sits under the lines of the draft it points at, with the words you selected quoted. Each edit shows the lines it replaces with `-` and the new lines with `+`. When there are edits, the command also writes the whole draft with every edit made to a file beside the draft, named `<file>.suggested`.

```text
skbd preview: status=changes notes=2 edits=1
the draft with every edit made: /tmp/pr-body.md.suggested

review
    Close. Tighten the ending.

pr-body.md:5
    > the benchmark shows
    Which benchmark? Cite it or drop the claim.

pr-body.md:9 edit
    - This change make the daemon faster.
    + This change makes the daemon start faster.
```

| First line         | What happened                                            |
| ------------------ | -------------------------------------------------------- |
| `status=approved`  | you approved it. Notes may still follow                  |
| `status=changes`   | you asked for changes, and the notes say which           |
| `status=rejected`  | you rejected the draft                                   |
| `status=cancelled` | you discarded it without a verdict                       |
| `status=timeout`   | nobody decided within `--wait`, which is `4h` unless set |

A preview that was read exits with success whatever you decided. A failure exit means the preview itself broke, for example an empty or missing file. The draft is one JSON file in `<store>/previews` until it is answered.

## Idle agents are closed

An agent that the board opened and that has read `idle` for longer than `agents.idleClose` has its terminal closed. The default is two hours. Change it in the **Agents** section of the settings window. A value such as `45m` sets the limit, and `off` means never.

The check runs after every sweep and after every single-task refetch. The first check that sees an agent idle records the time, and a later one closes it once the limit has passed. A working agent, a blocked agent, an adopted agent and a pane shared with another task are never closed for idling.

The agent's session is recorded before the terminal closes, so **resume agent** brings it back.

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

[Tasks and records](./tasks.md#from-the-command-line) describes each command.

## Turn agents off

Open the board with `skbd ui --no-spawn` to turn agents off. The flag is the only switch, and it lasts until that board closes. It sets `SKBD_NO_SPAWN` for the app. Under that variable no agent is opened and none is sent a message. Cards queue their jobs as [requests](./tasks.md#jobs-queued-while-agents-are-off).

## From the command line

Agents and scripts drive agents with `skbd`. The [CLI reference](./cli-reference.md) has every flag.

### Start, resume and tell

```bash
skbd spawn t-owner-repo-123
skbd spawn t-owner-repo-123 --action rebase
skbd spawn t-owner-repo-123 --resume
skbd spawn t-owner-repo-123 --dry-run
```

`spawn` takes a task id and nothing else. A URL or a bare number is refused. `--dry-run` prints the job, the directory the agent would start in and the first line of what it would be told, and starts nothing.

| Flag                    | What it does                                                                                      |
| ----------------------- | ------------------------------------------------------------------------------------------------- |
| `--action <name>`       | the job to give the agent. The default is `work`                                                  |
| `--agent claude\|codex` | the agent program for a new tab, for this launch                                                  |
| `--say=<text>`          | what to tell the agent. `ask` and `start` are only these words, and `work` adds them to its brief |
| `--focus`               | bring the agent to the front once it has the job                                                  |
| `--force`               | open a new agent even when the task has a live one                                                |
| `--role <name>`         | with `--force` beside a live agent, name the new agent and its tab `<id>-<name>`                  |
| `--resume`              | reopen the task's lead agent in the session it had                                                |
| `--dry-run`             | say what would happen and do nothing                                                              |

`--force` is what **replace agent…** does. **add agent…** passes `--force`, `--agent` and `--role` together. `--resume` on a task whose lead agent is still live is refused. `skbd config set agent codex` changes the `agent` setting.

### Find and focus

```bash
skbd agents                            # every agent of every task with its open PRs, blocked first
skbd tell <id> "message"               # send the agent on another task a message
skbd tell owner/repo#123 --file note.md --from <id>
skbd tell <id> "message" --cite <answer id>   # quote an answer the person gave your task
skbd agents --json
skbd focus t-owner-repo-123            # bring the agent that needs you to the front
skbd focus t-owner-repo-123 --agent 2  # bring the second agent in its list to the front
```

`skbd tell` takes a task id, a PR URL or `owner/repo#N`. `--from` names the sending task when the command is not run in an agent's terminal.

`skbd agents` prints one row for each agent, so a task with two agents has two rows. Each JSON row has a `position`, which is the agent's place in its task's list, counted from 1. `focus` takes any way of naming a task, and fails when the agent is gone. On a `builtin` agent it opens the task's details on that agent's tab in every open board.

### Adopt an agent you started yourself

The board has no way to tie a terminal you opened yourself to a task. Run `adopt` inside the terminal the agent is in.

```bash
skbd adopt 123
skbd adopt https://github.com/owner/repo/pull/130
```

Run by an agent in a terminal the board does not know, such as a plain terminal window, `adopt` links the agent's session to the task with no terminal. The board shows that agent as gone, and **resume** brings it back in one of the board's terminals. Beside a lead that has a terminal, the session is listed as one more agent.

`adopt` reads which pane it is in from the environment the multiplexer sets and writes that to the task. It starts nothing. The task is marked `running`, unless its status is terminal. Run by an agent, it also records the agent's session, so the agent can be resumed later.

- A link that no task holds gets a task first, with its title read from GitHub.
- An agent follows one task at a time. Every other task tied to that pane lets go of it.
- A terminal the task already lists has its entry updated in place. Any other terminal becomes the lead's.
- `--force` repoints a task that already has a live agent.
- `--driver <name>` says which multiplexer when the environment does not.
- The board never closes an adopted pane. A finished task forgets it.

`skbd adopt 123 --clear` is what **detach agent** does. `--clear --agent <n>` lets go of the agent at that place in the list, counted from 1. An extra agent is forgotten whole, session included.

### Move agents to another multiplexer

Moving a running agent has no place on the board.

```bash
skbd move                               # every agent, to the chosen multiplexer
skbd move t-owner-repo-123 --to tmux    # every agent the task lists
skbd move t-owner-repo-123 --agent 2    # one agent, by its place in the list
skbd move --dry-run
```

`move` ends each agent where it is and resumes its session under the other driver. An agent that is working or blocked stays where it is unless you pass `--force`. A line about the lead starts with the task id, and a line about an extra agent starts with `<id> agent <n>`. Two agents never resume the same session. The earlier one in the list keeps it.

### Multiplexers, terminals and the daemon

```bash
skbd mux                       # list the drivers and say which answer
skbd mux tmux                  # choose one and save it
skbd mux auto                  # forget the choice
skbd term list                 # every terminal the daemon hosts
skbd term open                 # a login shell in a new terminal
skbd term open npm test        # a command in a new terminal
skbd term attach <term>        # show a terminal here
skbd term close <term>         # end its program and forget it
skbd daemon                    # the daemon's pid and every agent in a built-in terminal
skbd daemon reload             # load the skbd on disk and keep the terminals
skbd daemon stop               # shut it down and end the terminals it hosts
```

In `attach`, `ctrl-\` detaches and leaves the terminal running. `skbd daemon start` and `skbd daemon restart` do what they say, and `skbd daemon --json` prints the status for a script.

A reload asked for by a command, and not by hand, waits its turn when a sweep is running, and the next command asks again. A daemon that started before `reload` existed needs one `skbd daemon restart`, which ends its terminals. A daemon whose program was rebuilt is replaced the next time a command runs, unless it is hosting a terminal.

`skbd launch --no-spawn` makes a task and its worktrees and starts no agent. `skbd cleanup` runs the idle check by hand.
