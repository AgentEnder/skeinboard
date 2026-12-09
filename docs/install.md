# Install

Skeinboard runs from a checkout. You clone the repo, build the app, link one command onto your `PATH` and write a few settings.

## Requirements

| What                              | Needed for                                                                                    |
| --------------------------------- | --------------------------------------------------------------------------------------------- |
| macOS 12 or later                 | the board, which is a native macOS app                                                        |
| A Rust toolchain (`cargo`)        | building the app and `skbd`                                                                   |
| Xcode                             | building the app, and `swift`, `sips` and `iconutil` for its icon                             |
| `gh`, signed in (`gh auth login`) | the GitHub side of a sweep, and the card actions that write to GitHub                         |
| `LINEAR_TOKEN` in the environment | Linear tickets. Without it a sweep covers GitHub only and says so                             |
| herdr, tmux or Orca               | optional. Agents run in the board's built-in terminals without one. See [Agents](./agents.md) |

Skeinboard is Rust throughout and needs no Node. pnpm and Node run only the docs site, the skill's spec and the Nx task runner, so a contributor needs them and a user does not.

The CLI and the sweep work without the app. `skbd board` prints the same columns in a terminal.

### Windows

`skbd` runs on Windows 10 version 1809 or later, with the daemon, sweeps and the built-in terminals. The board does not, so use `skbd board` and `skbd term`. Build the command with `cargo build --release -p skbd-cli`, which writes `app\target\release\skbd.exe`, and put that directory on your `PATH`. [Agents](./agents.md#on-windows) describes how terminals and reloads differ there.

## Clone

```bash
git clone <repo-url> ~/repos/skeinboard
cd ~/repos/skeinboard
```

## Build the app

```bash
app/bundle
```

`app/bundle` runs a release build of the board and of `skbd` with `cargo` and wraps them as `app/target/Skeinboard.app`. The bundle holds both programs, `skeinboard` and `skbd`, in `Contents/MacOS/`. It prints `built target/Skeinboard.app` when it finishes. `pnpm nx run app:bundle` runs the same script.

`skbd ui` opens the bundle when there is one. Without a bundle it falls back to a plain release build in `app/target/release`, then to a debug build. With no build at all it stops and names the `app/bundle` command to run.

Run `app/bundle` again after you pull changes to `app/` or `crates/`. Until you do, `skbd` and the board are the old build.

## Link the command

```bash
mkdir -p ~/.local/bin
ln -sfn "$PWD/app/target/Skeinboard.app/Contents/MacOS/skbd" ~/.local/bin/skbd
```

`~/.local/bin` must be on your `PATH`. Check the link with the help output.

```bash
skbd help
skbd scan --help
```

## Link the skills

The repo ships two Claude Code skills. `skeinboard` teaches an agent how to read and drive the board. `work-assigned-issues` puts agents on a batch of issues.

```bash
mkdir -p ~/.claude/skills
ln -sfn "$PWD/skills/skeinboard"           ~/.claude/skills/skeinboard
ln -sfn "$PWD/skills/work-assigned-issues" ~/.claude/skills/work-assigned-issues
```

## First settings

Settings live in `~/.skeinboard/config.json`. Nothing that describes your machine has a built-in value, so set these before the first sweep.

```bash
skbd config set github.org <org>
skbd config set github.defaultRepo owner/repo
skbd config set reposDir ~/repos
skbd config set worktreeRoot ~/repos/worktrees
```

| Setting              | What it is                                                  | Without it                                |
| -------------------- | ----------------------------------------------------------- | ----------------------------------------- |
| `github.org`         | the one org a sweep covers                                  | a sweep covers everything of yours        |
| `github.defaultRepo` | the `owner/repo` a bare issue or PR number means            | a bare number is refused                  |
| `reposDir`           | where a repo is looked for, as `<reposDir>/<repo>`          | a repo not in `checkouts` has no checkout |
| `worktreeRoot`       | where worktrees are made, as `<worktreeRoot>/<repo>/<name>` | `<store>/worktrees`                       |
| `store`              | where tasks, notes, the log and theme packs are kept        | `~/.skeinboard`, beside the settings file |

A repo that is not at `<reposDir>/<repo>` goes in `checkouts`, which maps `owner/repo` to an entry with the `path` of its main checkout.

```bash
skbd config checkout owner/repo ~/code/repo
```

To keep the store somewhere else, set `store`.

```bash
skbd config set store ~/work/skeinboard-store
```

`skbd config` lists every setting with its value and where the value came from. `skbd config unset <key>` takes one out of the file. Every setting is described in [Settings](./settings.md).

> [!NOTE]
> `SKBD_DIR` names a different directory for `config.json`. The store moves there too, unless `store` is set. `SKBD_STORE` sets `store` for one run.

## Linear

A sweep reads Linear when `LINEAR_TOKEN` is in its environment. `skbd scan` reads the variable directly. `skbd ui` hands it to the sweeps the board runs. Every other `skbd` command hands it to the daemon for later sweeps and then drops it, so no agent inherits it.

```bash
LINEAR_TOKEN=<token> skbd ui
```

The token is never written to the settings file.

## Check it

```bash
skbd scan --dry-run
```

A dry run reports what a sweep would change and writes nothing. When it lists your issues and PRs, go to [Getting started](./getting-started.md). When it fails, see [Troubleshooting](./troubleshooting.md).
