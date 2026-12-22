# Terminals and multiplexers

Every agent runs in a terminal. The board has terminals of its own, so you need nothing else installed. If you already work in herdr, tmux or Orca, agents can open there. [Agents](./agents.md) covers starting agents and working with them.

## Multiplexers

Whatever hosts the terminals is called a driver. Four ship with Skeinboard.

| Driver    | Where an agent runs                      |
| --------- | ---------------------------------------- |
| `builtin` | a tab of the task's details in the board |
| `herdr`   | a tab in herdr's `skeinboard` workspace  |
| `tmux`    | a detached session named after the task  |
| `orca`    | a terminal in the Orca app               |

The footer shows the driver in use, as in `agents · builtin`. Click it to switch to the next one, or pick from **Board > Agents Run In**. The label turns red when the board cannot reach the driver.

Until you choose, the label ends in `· auto`. New agents then open in whatever the board was started from, which is `builtin` unless you ran `skbd ui` inside herdr, tmux or Orca. **Wherever the Board Was Started** in the same menu goes back to that. `SKBD_MUX` overrides everything for one run.

A task remembers which driver opened its agent, so switching does not strand agents that are already running.

A tmux session is not on screen until you attach to it. **focus** does that for you, and so does this command.

```bash
tmux -L skeinboard attach -t t-owner-repo-123
```

The `herdr.space` and `tmux.socket` [settings](./settings.md) change the name `skeinboard`.

### A driver of your own

Put an executable file at `<store>/drivers/<name>`, with no extension, to add a driver. It then appears under **Board > Agents Run In**. Skeinboard runs the file with a verb as its first argument and a JSON object on stdin, and reads JSON from stdout.

| Verb        | Stdin                                             | Stdout                                             |
| ----------- | ------------------------------------------------- | -------------------------------------------------- |
| `available` | `{}`                                              | `true` or `false`                                  |
| `list`      | `{}`                                              | an array with one row for each live agent          |
| `status`    | `{block, rows}`                                   | `working`, `blocked` or `idle`, or `null` for gone |
| `open`      | `{label, cwd, prompt, name, agent, resume, argv}` | the fields that find the agent again               |
| `send`      | `{block, prompt}`                                 | ignored                                            |
| `rename`    | `{block, label}`                                  | ignored                                            |
| `focus`     | `{block}`                                         | ignored                                            |
| `close`     | `{block}`                                         | ignored                                            |
| `where`     | `{block}`                                         | a few words that say where the agent is            |
| `here`      | `{}`                                              | the block for the current terminal, or `null`      |

A block is what `open` answered, as the task's record keeps it. In `status`, `rows` is what `list` returned. In `open`, `agent` is `{name, bin, takesSettings}`, and `argv` is the command line that starts or resumes the agent. To report an error, write it to stderr and exit with anything but 0.

## The built-in terminals

Each agent's terminal is a tab of its task's details. [The board](./board.md#agent-tabs) lists the tabs' keys. Agents keep running when you close the board, because a background process called the daemon owns their terminals.

A terminal that belongs to no task shows in [the terminal pane](./board.md#the-terminal-pane). Press `cmd-t` or **+ shell** there to open a shell of your own.

On macOS and Linux a command runs through your login shell, so it finds the same programs a terminal window does.

## The daemon

The daemon hosts the built-in terminals and runs [sweeps](./scan.md). You rarely need to think about it. The board and most `skbd` commands start it when it is not running, and it exits after ten minutes with no terminal and nothing connected. Set `SKBD_NO_DAEMON=1` to keep a command from starting it.

`skbd daemon` lists each agent in a built-in terminal with its state.

| State       | Meaning                                             |
| ----------- | --------------------------------------------------- |
| `working`   | the agent is busy                                   |
| `blocked`   | the agent has stopped to ask you something          |
| `idle`      | the agent has stopped and its terminal is open      |
| `resumable` | the terminal has ended, and a resume brings it back |
| `ended`     | the terminal has ended and no session was found     |

If something goes wrong, read `<store>/daemon.log`.

The daemon takes `GH_TOKEN`, `GITHUB_TOKEN`, `SSH_AUTH_SOCK` and `LINEAR_TOKEN` from the environment of each `skbd` command you run. After you change a token, run any `skbd` command in a shell that has the new one, and the next sweep uses it. A terminal that is already open keeps its old environment. Agents never get `LINEAR_TOKEN` from the daemon.

### What closing a terminal ends

Closing a terminal ends its program and everything the program started, including jobs left in the background. Each process gets 1.5 seconds to exit before it is killed. Stopping the daemon does the same to every terminal. On macOS and Linux, a process that detached itself fully, as a server can, keeps running.

### Load a newer skbd without ending terminals

You do nothing after you install a new build. The daemon reloads itself at the next `skbd` command, and your agents keep running in the same terminals. An open board disconnects for a moment and comes back.

If the new build cannot take the terminals over, the daemon carries on as it was and says why in `daemon.log`. `skbd daemon restart` then loads the new build, but it ends every terminal.

The app is separate. When a newer build of it is installed, **↻ relaunch** appears in the header.

## On Windows

`skbd`, the daemon, sweeps and the built-in terminals run on Windows 10 version 1809 or later. The board itself is a macOS app. Use `skbd board` to print the columns in a terminal, and `skbd term attach` to reach an agent.

- **Programs start directly**, with no login shell in between, so an agent has to be on the daemon's own `PATH`. `skbd term open` starts `pwsh.exe`, or `powershell.exe` when that is missing.
- **Install agents as an `.exe`.** The daemon refuses to pass a `.cmd` or `.bat` file an argument that holds a line break or any of `& | < > ^ % ! "`, and prompts often do. If an agent fails with a message that names its `.cmd` shim, install the native `.exe` and put it first on `PATH`.
- **A crashed daemon takes its terminals with it** after 30 seconds. A reload keeps them, as on macOS.
- **Closing a terminal ends everything it started**, including programs opened in a window of their own with `start`.

## From the command line

The [CLI reference](./cli-reference.md) has every flag.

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
skbd daemon                    # what the daemon is doing
skbd daemon reload             # load the skbd on disk and keep the terminals
skbd daemon restart            # start again, and end the terminals
skbd daemon stop               # shut it down and end the terminals
```

In `attach`, `ctrl-\` detaches and leaves the terminal running.

### Move agents to another multiplexer

```bash
skbd move                               # every agent, to the chosen multiplexer
skbd move t-owner-repo-123 --to tmux    # every agent the task lists
skbd move t-owner-repo-123 --agent 2    # one agent, by its place in the list
skbd move --dry-run
```

`move` ends each agent where it is and resumes its session in the new place. An agent that is working or blocked stays put unless you pass `--force`.

To move an agent that has already stopped, open its tab in the task's details, pick a multiplexer and press **Resume in**.
