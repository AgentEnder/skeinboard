# Install

Skeinboard installs with Homebrew or runs from a checkout. Both build it from source on your machine. A contributor wants the checkout.

## Requirements

| What                                | Needed for                                                                                       |
| ----------------------------------- | ------------------------------------------------------------------------------------------------ |
| macOS 12 or later                   | the board, which is a native macOS app                                                           |
| Rust 1.100 or later (`cargo`)       | building the app and `skbd`                                                                      |
| the `wasm32-unknown-unknown` target | building the plugins that ship inside `skbd`. `rustup target add wasm32-unknown-unknown` adds it |
| Xcode                               | building the app, and `swift`, `sips` and `iconutil` for its icon                                |
| `gh`, signed in (`gh auth login`)   | the GitHub side of a sweep, and the card actions that write to GitHub                            |
| `LINEAR_TOKEN` in the environment   | Linear tickets. Without it a sweep covers GitHub only and says so                                |
| herdr, tmux or Orca                 | optional. Agents run in the board's built-in terminals without one. See [Agents](./agents.md)    |

Skeinboard is Rust throughout and needs no Node. pnpm and Node run only the docs site, the skill's spec and the Nx task runner, so a contributor needs them and a user does not.

The CLI and the sweep work without the app. `skbd board` prints the same columns in a terminal.

### Windows

`skbd` runs on Windows 10 version 1809 or later, with the daemon, sweeps and the built-in terminals. The board does not, so use `skbd board` and `skbd term`. Build the command with `cargo build --release -p skbd-cli`, which writes `app\target\release\skbd.exe`, and put that directory on your `PATH`. [Agents](./agents.md#on-windows) describes how terminals and reloads differ there.

## With Homebrew

```bash
brew tap AgentEnder/skeinboard https://github.com/AgentEnder/skeinboard
brew install AgentEnder/skeinboard/skbd
```

The tap command names the repo's address because the formula lives in the Skeinboard repo itself, in `Formula/skbd.rb`. You run it once.

The install builds the board and `skbd` with `cargo`, which takes about five minutes. Homebrew brings `rustup`, and the build downloads the Rust toolchain it needs into its own build directory, so a Rust you already have is left alone.

| What is installed          | Where                                     |
| -------------------------- | ----------------------------------------- |
| `skbd`                     | on your `PATH`, in Homebrew's `bin`       |
| the board, with its themes | `$(brew --prefix skbd)/Skeinboard.app`    |
| the Claude Code skills     | `$(brew --prefix skbd)/share/skbd/skills` |

Link the skills from there, then go to [First settings](#first-settings).

```bash
mkdir -p ~/.claude/skills
ln -sfn "$(brew --prefix skbd)/share/skbd/skills/skeinboard"           ~/.claude/skills/skeinboard
ln -sfn "$(brew --prefix skbd)/share/skbd/skills/work-assigned-issues" ~/.claude/skills/work-assigned-issues
```

The formula follows the `main` branch and has no releases yet, so `brew upgrade` does not see new commits. Run `brew reinstall skbd` to build the latest.

## From a checkout

You clone the repo, build the app and link one command onto your `PATH`. The sections from here to [First settings](#first-settings) are for a checkout only.

### Clone

```bash
git clone <repo-url> ~/repos/skeinboard
cd ~/repos/skeinboard
```

### Build the app

```bash
app/bundle
```

`app/bundle` runs a release build of the board and of `skbd` with `cargo` and wraps them as `app/target/Skeinboard.app`. The bundle holds both programs, `skeinboard` and `skbd`, in `Contents/MacOS/`. It also holds a copy of the built-in theme packs, so it runs from wherever it is put. It prints `built target/Skeinboard.app` when it finishes. `pnpm nx run app:bundle` runs the same script.

`skbd ui` opens the bundle when there is one. Without a bundle it falls back to a plain release build in `app/target/release`, then to a debug build. With no build at all it stops and names the `app/bundle` command to run.

Run `app/bundle` again after you pull changes to `app/` or `crates/`. Until you do, `skbd` and the board are the old build. A board that is open during the rebuild shows **↻ relaunch** in its header, and a click restarts it in the new build.

### Link the command

```bash
mkdir -p ~/.local/bin
ln -sfn "$PWD/app/target/Skeinboard.app/Contents/MacOS/skbd" ~/.local/bin/skbd
```

`~/.local/bin` must be on your `PATH`. Check the link with the help output.

```bash
skbd help
skbd scan --help
```

### Link the skills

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

Once the board is open, its settings window (`cmd-,`) edits the same file. It lists every setting with its value and where the value came from, and its **Repos** section finds your checkouts for you. `skbd config` prints the same list in a terminal, and `skbd config unset <key>` takes a setting out of the file. Every setting is described in [Settings](./settings.md).

> [!NOTE]
> `SKBD_DIR` names a different directory for `config.json`. The store moves there too, unless `store` is set. `SKBD_STORE` sets `store` for one run.

## Linear

A sweep reads Linear when `LINEAR_TOKEN` is in its environment. Open the board with the variable set, and the board hands it to the sweeps it runs.

```bash
LINEAR_TOKEN=<token> skbd
```

`skbd scan` reads the variable directly. Every other `skbd` command hands it to the daemon for later sweeps and then drops it, so no agent inherits it.

The token is never written to the settings file.

## Check it

```bash
skbd scan --dry-run
```

A dry run reports what a sweep would change and writes nothing. When it lists your issues and PRs, open the board with `skbd` and go to [Getting started](./getting-started.md). When it fails, see [Troubleshooting](./troubleshooting.md).
