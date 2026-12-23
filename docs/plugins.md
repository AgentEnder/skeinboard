# Plugins

A plugin connects Skeinboard to a program or a service. One reads your pull requests from GitHub, another starts Claude Code, and you can install more, such as one for an issue tracker the board does not know. To write one yourself, see [Write a plugin](./writing-plugins.md).

## Built-in plugins

Five plugins come with Skeinboard. They need no install, and all of them are on to begin with.

| Plugin   | What it does                                                                                 | What it needs                                                                    |
| -------- | -------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------- |
| `github` | reads your issues and pull requests, and merges, marks ready, approves CI and closes for you | the `gh` program, signed in                                                      |
| `linear` | reads the Linear tickets assigned to you                                                     | a token in `LINEAR_TOKEN`                                                        |
| `git`    | has the board read a task again when you push its branch                                     | `skbd hooks git`, run once. See [Refetch on a push](./scan.md#refetch-on-a-push) |
| `claude` | starts, resumes and reads Claude Code agents                                                 | the `claude` program                                                             |
| `codex`  | starts, resumes and reads Codex agents                                                       | the `codex` program. See [Agent states](./agents.md#agent-states) for its hook   |

Linear is optional. The `linear` plugin reads nothing until it has a token, and [Linear](./linear.md) covers how to give it one. Without a token, each sweep notes that `LINEAR_TOKEN` is not set. If you do not use Linear, turn the plugin off and the note goes away.

## Install a plugin

A plugin is a folder that holds `plugin.json`, which says what the plugin does and what it may reach, and `plugin.wasm`, which is the plugin itself. You can install from a folder on your machine or from a git repository.

### In the board

Open the settings window with `cmd-,` and pick **Plugins**.

1. Press **install…** and type a folder or the address of a git repository, or press **install from folder…** and choose one.
2. Read what the board found. It lists each plugin with what that plugin may reach, and nothing is installed yet.
3. Press **install**.

The button reads **build and install** when a plugin has to be compiled first. Installing a plugin you already have replaces it.

The section also lists every plugin you have. Press one to see what it may reach, where it came from and its settings.

### From a terminal

| To                                    | Run                                       |
| ------------------------------------- | ----------------------------------------- |
| install every plugin in a folder      | `skbd plugin add <dir>`                   |
| install every plugin in a repository  | `skbd plugin add https://host/owner/repo` |
| install one plugin of several         | `skbd plugin add <from> --only <name>`    |
| compile a plugin that is only source  | `skbd plugin add <from> --build`          |
| replace one that is installed         | `skbd plugin add <from> --force`          |
| list every plugin and what each needs | `skbd plugins`                            |

`skbd plugin add` looks in the folder you name and up to four folders below it. A git address starts with `https://`, `ssh://`, `file://` or `git@`, and the board takes the newest commit.

A plugin the board cannot take, such as one with a broken `plugin.json`, is left out and named. The command installs nothing when a plugin needs `--build` or `--force` and you did not pass it. Once a plugin is in, the command prints what it may reach. Installed plugins are kept in `~/.skeinboard/plugins`.

## What a plugin may reach

A plugin cannot open a file, start a program or use the network by itself. It asks the board, and the board allows only what the plugin's `plugin.json` lists. You see that list before you install in the settings window, and in `skbd plugins` afterwards.

| Line          | The plugin may                        |
| ------------- | ------------------------------------- |
| `runs`        | run these programs                    |
| `reads`       | read files under these directories    |
| `writes`      | write these files, and read them back |
| `network`     | make HTTP requests to these hosts     |
| `environment` | read these environment variables      |

Look hardest at `runs`. The limits hold for the plugin and not for a program it starts, so a plugin that runs `gh` can do anything `gh` can do with your account. Install a plugin only when you trust its author with what it asks for.

Compiling a plugin has no such limits either. Its build scripts run on your machine as any program does, so build only source you have read or trust.

## Turn a plugin off

Turn off the switch beside the plugin in the settings window, or use the command line.

```sh
skbd plugin off linear
skbd plugin on linear
```

The plugin stays installed and the board stops loading it. A sweep skips it, its agent is not offered, and its sections leave the filter menu. This works for the built-in plugins too. The names are kept in the `plugins.off` setting.

To leave a plugin out of one sweep only, run `skbd scan --no-<name>`, as in `skbd scan --no-linear`.

## Remove a plugin

Press **remove** beside the plugin and then **confirm remove**, or run `skbd plugin remove <name>`. Its settings stay in `config.json`. A built-in plugin can be turned off and not removed.

## Change a plugin's settings

Press the plugin in the **Plugins** section, and its settings show under it. The `github` plugin has one for the org a sweep covers, for example. From a terminal, a plugin's setting is named `<plugin>.<key>`.

```sh
skbd config set github.org my-org
```

[Settings](./settings.md) lists the settings of the built-in plugins.

## When a plugin fails

A plugin that fails during a sweep costs its own items and nothing else. The sweep prints a note that names the plugin and the first line of the error, and the other plugins' items still arrive.

Some failures stop the whole sweep, because going on would hide a broken setup. GitHub stops it when `gh` fails. Linear stops it when `LINEAR_TOKEN` holds a `secret://` reference that nothing resolved. [Troubleshooting](./troubleshooting.md) covers the messages.

Every sweep names a plugin that does not load until you fix it, turn it off or remove it. When the fault is in its `plugin.json`, `skbd plugins` lists it as `BROKEN` with the reason, and the **Plugins** section shows the reason too.
