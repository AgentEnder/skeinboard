# Agents

Skeinboard can put a coding agent on a task. The agent runs in a terminal of its own and starts from a brief built from the task's record. The board shows what each agent is doing and takes you to it.

Agents run in the board's built-in terminals unless you pick another place. [Terminals and multiplexers](./terminals.md) covers the choices.

## Start an agent on a task

Select a card and press `w`, or press the card's job button. The button names the job the task calls for. The first row that matches wins.

| Label                | The task has                               | What the agent does                                                     |
| -------------------- | ------------------------------------------ | ----------------------------------------------------------------------- |
| **start work**       | an issue and no open PR                    | works on the issue in a new worktree                                    |
| **fix CI**           | an open PR with failing checks             | finds out why the check is red, and fixes what is yours to fix          |
| **address feedback** | an open PR with unanswered change requests | answers the review                                                      |
| **look at PR**       | any other open PR                          | works out what the PR needs to land, and reports before it changes code |

![An agent at work in a tab of its task](../docs-site/public/pictures/agent-working.jpg)

**start work** also starts work on a Linear ticket, if you [use Linear](./linear.md). The first time you press it, a dialog asks which repos the work needs and takes instructions for the agent. [Worktrees](./worktrees.md#pick-the-repos-when-work-starts) covers the dialog.

The job button is on cards in **to start** and **your move**. **fix CI** is also in the card menu and the details of a card in any column but **in motion** and **done**, such as somebody else's PR you review, if its branch takes your pushes. It pulses while the terminal opens, and then the card moves to **in motion**.

Other jobs have their own buttons and menu items. Right-click a card for the menu.

| Job                     | On the card                                               | In the card menu                           |
| ----------------------- | --------------------------------------------------------- | ------------------------------------------ |
| rebase the open PRs     | **rebase** when a PR is behind or conflicts, or press `b` | **rebase**                                 |
| review a PR             | **review PR** on somebody else's PR                       | **review PR** on any open PR               |
| answer waiting comments | **address feedback**                                      | **address feedback**                       |
| start a review loop     |                                                           | **review and fix until it passes**         |
| something you type      |                                                           | **launch agent…**, or **agent > message…** |

Work on an issue also starts a review loop on the PR it opens. [Reviews](./reviews.md) covers reviews and the loop.

### Work several tasks in one PR

Pick the others under **related tasks** in the **start work** dialog. Type words from a title, or a number such as `#123`, and press `enter` to add the match. Issues and tickets that nobody has started are offered, and those in the same repo or project come first.

You can also [choose the cards on the board](./board.md#act-on-several-cards) and press **merge `N` issues and work on them**.

When the work starts, the tasks you picked merge into the one you started. It takes over their links and notes, and their cards leave the board. One agent gets a brief that covers all of them and opens one draft PR that names each. The branch and the repo come from the task you started.

From a terminal, name them with `--with`.

```bash
skbd spawn t-owner-repo-123 --with t-owner-repo-130,t-eng-42
```

Sweeps keep the merged work together, although nothing on GitHub or Linear links it. To take one out again, [split it off](./tasks.md#create-a-task-and-change-its-refs).

### What the board starts by itself

The board starts three kinds of job without being asked. It has to be open to do it.

- **fix CI** starts when a sweep finds failing checks on an open PR of yours. The board tries once for each commit and keeps at most two of these agents working. A task in a review loop gets none. Set `work.fixCi` to `off` to stop it.
- **restack** goes to a task when an agent pushes to the PR its own PR is stacked on. The agent moves the branch onto the new commits and pushes. Set `work.restack` to `off` to stop it.
- Queued reviews and the steps of a review loop start as described in [Reviews](./reviews.md).

A task whose agent is busy or asking is left alone until the agent is free. Both settings are in the settings window (`cmd-,`).

## Tell an agent something

Right-click the card and pick **message agent…**, or **launch agent…** when the task has no agent. Type what the agent should do and press `cmd-enter`. `esc` cancels. The task's details have the same action beside **agents**.

A new agent gets what you typed and everything the task holds. If you type nothing, it reads the task, says what it needs next and waits.

| Item               | What happens                                                                         |
| ------------------ | ------------------------------------------------------------------------------------ |
| **launch agent…**  | a new agent starts on what you typed                                                 |
| **message agent…** | the task's agent is told what you typed. One that has stopped is resumed first       |
| **replace agent…** | a fresh agent starts on what you typed. A live agent keeps its terminal              |
| **add agent…**     | a second agent starts beside the live one. You pick its kind and give it a role name |

### Where the job goes

Every job, typed or from a button, goes to the task's [lead agent](#a-tasks-agents).

1. If the lead is live, it gets the job as a message. The agent that fixed CI is the one you ask to rebase.
2. If its terminal is gone, it comes back in its saved session with the job as its next message.
3. If there is no session to go back to, a fresh agent starts on the brief.

A blocked agent refuses a job, because the pasted text would answer the question it is asking. Answer it first, or pick **replace agent…**.

A review never reopens a saved session. Neither does the **address feedback** job on a PR with changes requested. With no live agent, both start a fresh one.

Jobs that change code run in the task's worktree, which is made when it is missing. [Worktrees](./worktrees.md#how-a-task-gets-its-worktree) covers which directory that is. [A review makes no worktree](./worktrees.md#a-review-makes-no-worktree).

## An agent asks you a question

An agent that needs a decision asks in the board and waits. The board plays its alert, sends a notification and shows **1 question** in the header. The task moves to **your move**.

![A question from an agent, in a form under its terminal](../docs-site/public/pictures/agent-asks.jpg)

Press the header button, or open the task's details, to see the form.

| To                      | Do this                                                                             |
| ----------------------- | ----------------------------------------------------------------------------------- |
| pick a choice           | press it. A question marked **pick any** takes several                              |
| type an answer          | click the box under the choices. Text can stand alone or go with a choice           |
| send                    | press **send**, or `cmd-enter` in a box. Every question needs a choice or some text |
| go back to the terminal | press `esc` in a box, or click the terminal                                         |
| take the question down  | press **dismiss**. The agent is told it was cancelled                               |

What you picked and typed is kept while the question waits, so you can read the terminal and come back.

You can answer late. A question stays on the board after the agent's command stops waiting, and your answer then reaches that agent as a message. If its terminal has closed, the agent comes back in its session to read it. An agent you detached is not brought back.

The agent asks with `skbd ask-user`. Every brief tells it to, and you can use the command from an agent you started yourself once it is [tied to a task](#adopt-an-agent-you-started-yourself).

```bash
skbd ask-user "Which base should this go on?" --option "master: the default" --option "release: ships sooner"
```

| Flag                              | Does                                                                  |
| --------------------------------- | --------------------------------------------------------------------- |
| `--option "label: what it means"` | adds a choice. Repeat it for each one. With none, the answer is typed |
| `--multi`                         | allows more than one choice                                           |
| `--header "Base"`                 | puts a short label before the question                                |
| `--json <file>`                   | asks up to four questions at once, from `{"questions": [...]}`        |
| `--wait 4h`                       | sets how long the command waits. Four hours is the default            |

The first line of output is `status=answered`, `status=cancelled` or `status=timeout`, and the answers follow.

```text
skbd ask-user: status=answered

Q: Which base should this go on?
A: release
A (typed): but rebase onto master before merging
```

### Claude's own question tool is turned away

Claude Code has a question tool of its own, `AskUserQuestion`. In a task's built-in terminal the board refuses that tool and tells Claude to run `skbd ask-user`, so the question shows in the board. A Claude you start in a shell tab asks as usual.

## An agent shows you a draft

An agent can show you a PR body, a reply or a message before it goes out. The board plays its alert, sends a notification and shows **1 draft to read** in the header. Press it to open the draft.

![A draft PR body on the right, beside the terminal of the agent that wrote it](../docs-site/public/pictures/draft.jpg)

You can note on the text or edit it in place. An edit is a suggestion and leaves the agent's file alone. A block with a note has an amber bar. A block you changed has a green one, and **× put back** undoes your edit.

| To                         | Do this                                                                    |
| -------------------------- | -------------------------------------------------------------------------- |
| move between blocks        | press `↑` and `↓`, or `k` and `j`                                          |
| note on a block            | press **+** beside it, or `c`                                              |
| note on some words         | drag across them, then press `c`                                           |
| note on the whole draft    | press **note on all**, or `shift-cmd-k`                                    |
| suggest an edit            | press the pencil beside the block, or `e`. Leave it empty to cut the block |
| keep the note or edit      | press `cmd-enter`. `esc` drops it                                          |
| put the draft away for now | press **later**, or `esc`. Your notes and edits are kept                   |
| give your verdict          | press **approve**, **ask for changes** or **reject**                       |
| take the draft down        | press **discard**. The agent gets no verdict                               |

With no box open, `cmd-enter` approves a draft you left untouched and asks for changes on one you marked. Some drafts say above the text what approving lets the agent do.

A verdict you give after the agent has stopped waiting reaches it as a message, as a late answer does.

The agent runs `skbd preview` and waits, for four hours unless `--wait` says otherwise.

```bash
skbd preview /tmp/pr-body.md --title "PR body for owner/repo#12" --on-accept "post it as you"
```

It prints the outcome first, then your notes and edits by line.

```text
skbd preview: status=changes notes=1 edits=1
the draft with every edit made: /tmp/pr-body.md.suggested

pr-body.md:5
    > the benchmark shows
    Which benchmark? Cite it or drop the claim.

pr-body.md:9 edit
    - This change make the daemon faster.
    + This change makes the daemon start faster.
```

The status is `approved`, `changes`, `rejected`, `cancelled` when you discarded the draft, or `timeout`. An approved draft can still carry notes. The command exits with success for all of them and fails only when the preview itself broke, as with a missing file.

## Find and focus agents

| To go to                               | Do this                                             |
| -------------------------------------- | --------------------------------------------------- |
| one task's agent                       | press `f` on the card, or its **focus** button      |
| an agent that is blocked               | click **N blocked** in the header                   |
| the built-in agent that most needs you | press `cmd-j`, or click **terminals** in the footer |
| every agent of one task                | open the card's details, where each agent has a tab |

On a task with several agents, focus picks a blocked one first, then an idle one, then a working one.

An agent in a built-in terminal opens as a tab of the task's details. An agent in herdr, tmux or Orca comes to the front in that app. If its terminal is gone, the board offers **resume agent**.

## Agent states

Each agent has a chip on its task's card with its state.

| State     | Meaning                                |
| --------- | -------------------------------------- |
| `working` | the agent is doing something           |
| `blocked` | the agent stopped to ask you something |
| `idle`    | the agent is quiet                     |
| `gone`    | its terminal no longer exists          |

Look at an idle agent, because the board cannot tell one that is done from one that is waiting on you. An agent in a built-in terminal that says it is working but has shown nothing new for five minutes also reads as `idle`.

A task counts as working while any of its agents is working. Otherwise it is blocked if any agent is blocked. [The board](./board.md) describes how each state moves a card.

herdr and Orca detect an agent's state themselves. Claude Code reports its state in built-in terminals and tmux with no setup. Codex can report in built-in terminals once you add its hook.

```sh
skbd hooks codex            # add the hook to ~/.codex/hooks.json
skbd hooks codex --remove   # take it out
```

Then run `/hooks` in Codex once and trust it. Without the hook, a Codex that is waiting for your approval reads as `working`. Under tmux, Codex always reads as `working` while it lives.

## Resume an agent

A card whose agent is gone has a **resume agent** button. The card menu has the same item, and the details have **resume** beside **agents**.

The lead agent comes back in its saved session with everything it had read, and waits for you. The task's status does not change. If no session is on record, a fresh agent starts on the job the last one had.

To resume an agent and give it work in one step, send it a job or a message.

## Let an agent go

Pick **agent > detach** in the card menu. The task lets go of its lead agent, and the agent's terminal stays open. You can still resume the session later.

## Idle agents are closed

The board closes the terminal of an agent that has been idle for two hours. Its session is saved first, so **resume agent** brings it back. Change the limit in the **Agents** section of the settings window, where `agents.idleClose` takes a value such as `45m`, or `off` for never.

The check runs after every sweep. It never closes an agent that is working or blocked, or one you [adopted](#adopt-an-agent-you-started-yourself).

[Extra agents](#a-tasks-agents) do not get the two hours. They are closed once they stop.

## A task's agents

A task can have several agents, and the record keeps them in order under `agents:`.

- **The first is the lead agent.** Fixes, feedback, rebases and messages go to it. It keeps its place when its terminal ends, so you can resume it.
- **Every later one is an extra agent**, such as a second reviewer. Its terminal is closed and its entry dropped once it has stopped. One that is blocked or still in the middle of a review stays.

While the lead's terminal is gone, the first live extra agent takes the jobs the lead would get.

```yaml
agents:
  - name: t-owner-repo-123
    mux:
      driver: herdr
      kind: claude
      tabId: w1:t4
      paneId: w1:p4
      action: work
    session:
      kind: claude
      id: 11111111-2222-4333-8444-555555555555
      cwd: /Users/you/.skeinboard/worktrees/repo/fix-issue-123
```

`name` is what the agent is called. `mux` says which terminal it is in and what job it was given. `session` is what a resume reopens.

## Supported agents

Claude Code and Codex are built in. A [plugin](./plugins.md) can add another.

|                | Claude Code            | Codex               |
| -------------- | ---------------------- | ------------------- |
| Name           | `claude`               | `codex`             |
| Resume command | `claude --resume <id>` | `codex resume <id>` |
| Saved sessions | `~/.claude/projects`   | `~/.codex/sessions` |

New work goes to the agent named by the `agent` setting, which is `claude` until you change it in the **Agents** section of the settings window. `SKBD_AGENT` overrides it for one run. A task that has had an agent keeps to the same kind.

## Actions

Each job has an action name. You see it in the tooltip of an agent's chip and on its tab, and `skbd spawn` takes it.

| Action    | What the agent is told to do                                            | Needs                                                    |
| --------- | ----------------------------------------------------------------------- | -------------------------------------------------------- |
| `work`    | the job on the card's [button](#start-an-agent-on-a-task)               |                                                          |
| `rebase`  | rebase the task's open PRs and push with a lease                        | an open PR you can push to                               |
| `restack` | move stacked PRs onto the new commits under them, and push with a lease | an open PR you can push to, stacked on another           |
| `review`  | review one PR and record a verdict                                      | an open PR                                               |
| `address` | answer the feedback on your PRs                                         | an open PR of yours                                      |
| `fix`     | fix what a review found                                                 | a `changes-needed` verdict on an open PR you can push to |
| `ask`     | whatever you typed                                                      |                                                          |
| `start`   | begin a [new task](./worktrees.md#start-a-task-with-no-issue-behind-it) | what you typed                                           |

## Briefs

A brief is the agent's prompt, filled in from a template for the action. It is written to `<store>/briefs/<id>.md`, or `<id>.review.md` for a review, and the agent is told to read that file. The next job overwrites it.

You can add your own instructions for a repo or replace a template. [Prompts](./prompts.md) covers both.

## Agents tell each other things

When one agent's work meets another task's, it can send that task's agent a message with `skbd tell`. A rebase onto the other task's PR is a common case. Every brief explains the command.

```bash
skbd tell owner/repo#123 "I renamed the config loader. Rebase before you touch it."
```

| The other task                       | What happens                                                     |
| ------------------------------------ | ---------------------------------------------------------------- |
| has an agent that is working or idle | the message is typed into its terminal                           |
| has an agent blocked on a question   | nothing is typed, because it would answer the question           |
| has no live agent                    | its lead is resumed to read the message, or a fresh agent starts |
| is finished                          | no agent starts                                                  |

The message is saved on the other task's record in every case. It names the task it came from, and tells the reader that another agent wrote it and that it does not widen the reader's task. The limit is 4,000 characters.

### An approval you gave goes with the message

Agents are told not to take another agent's word that you approved something. To pass your answer on, an agent cites it by the id that `skbd ask-user` printed.

```sh
skbd tell owner/repo#123 "The socket path design is approved, so reshape the host API." --cite q-1765792800000-4242
```

The board puts your question and answer above the message, marked as its own record. An agent can cite only an answer given to its own task. This guards against a mistaken agent. It does not stop one that edits the files in the store.

## How an agent reports back

Each brief ends with the command that tells the board the job is over. An agent you start by hand can run the same ones.

| Command                                             | When                                             |
| --------------------------------------------------- | ------------------------------------------------ |
| `skbd note <id> "..."`                              | it has something to record                       |
| `skbd finish <id> --pr <url>`                       | it opened a PR. The status becomes `pr-open`     |
| `skbd set <id> pr-open`                             | it pushed a fix, a rebase or a round of feedback |
| `skbd set <id> needs-input --note "..."`            | it needs an answer from you                      |
| `skbd set <id> failed --note "..."`                 | it could not finish                              |
| `skbd set <id> done`                                | the work ended with no PR to open                |
| `skbd start <id> --worktree <path> --branch <name>` | it made a worktree itself                        |
| `skbd verdict <id> passed\|changes-needed`          | a [review](./reviews.md) is over                 |

[Tasks and records](./tasks.md#from-the-command-line) describes each command.

## Turn agents off

Open the board with `skbd ui --no-spawn`. No agent is opened or sent a message until you close that board. Cards queue their jobs as [requests](./tasks.md#jobs-queued-while-agents-are-off) instead.

## From the command line

Agents and scripts use these commands. The [CLI reference](./cli-reference.md) has every flag, and [Terminals and multiplexers](./terminals.md#from-the-command-line) has the ones for terminals.

### Start, resume and tell

```bash
skbd spawn t-owner-repo-123                    # the job on the card's button
skbd spawn t-owner-repo-123 --action rebase
skbd spawn t-owner-repo-123 --action ask --say="Split the PR in two"
skbd spawn t-owner-repo-123 --resume
skbd spawn t-owner-repo-123 --dry-run          # say what would happen
```

`spawn` takes a task id only. It refuses a URL or a bare number.

| Flag                    | What it does                                                         |
| ----------------------- | -------------------------------------------------------------------- |
| `--action <name>`       | picks the [action](#actions). The default is `work`                  |
| `--agent claude\|codex` | picks the program for a new agent                                    |
| `--say=<text>`          | tells the agent something. `work` adds it to the brief               |
| `--focus`               | brings the agent to the front                                        |
| `--force`               | opens a new agent even when the task has a live one                  |
| `--role <name>`         | names an agent opened with `--force` beside a live one `<id>-<name>` |

### Find and focus

```bash
skbd agents                            # every agent with its open PRs, blocked first
skbd agents --json
skbd focus t-owner-repo-123            # the agent that needs you
skbd focus t-owner-repo-123 --agent 2  # the second agent in the task's list
```

### Adopt an agent you started yourself

Run `adopt` inside the agent's terminal to tie it to a task. The board has no button for this.

```bash
skbd adopt 123
skbd adopt https://github.com/owner/repo/pull/130
skbd adopt 123 --clear     # let the task's lead agent go
```

The task is marked `running`, and the board then shows the agent's state and can focus it. A link that no task holds gets a task first. An agent follows one task at a time, so any other task tied to that terminal lets go of it. Pass `--force` when the task already has a live agent.

The board never closes a terminal you adopted. In a terminal it cannot reach, such as a plain terminal window, `adopt` records only the session. The agent then reads as gone, and **resume agent** reopens it in a terminal the board can show.
