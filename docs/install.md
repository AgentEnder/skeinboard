# Install

Skeinboard has two parts. The board is a macOS app. The `skbd` command also runs on [Linux and Windows](#on-linux-and-windows), where you work from a terminal instead of the board.

On a Mac you need:

- macOS 12 or later
- Xcode, because Homebrew builds the app on your machine
- the GitHub CLI, signed in with `gh auth login`

## With Homebrew

```bash
brew tap AgentEnder/skeinboard https://github.com/AgentEnder/skeinboard
brew install AgentEnder/skeinboard/skbd
```

The build takes about five minutes. It downloads the Rust toolchain it needs into its own build directory, so a Rust you already have is left alone.

If you use Claude Code, link the skill that teaches it to read and drive the board.

```bash
mkdir -p ~/.claude/skills
ln -sfn "$(brew --prefix skbd)/share/skbd/skills/skeinboard" ~/.claude/skills/skeinboard
```

There are no releases yet. The formula follows the `main` branch, so `brew upgrade` does not see new commits. Run `brew reinstall skbd` to build the latest.

## Check it

```bash
skbd scan --dry-run
```

This reads your work from GitHub and prints what the board would hold, without writing anything. If it lists your issues and pull requests, you are ready. If it fails, see [Troubleshooting](./troubleshooting.md).

## First settings

Every setting is optional, and two are worth setting before you start.

```bash
skbd config set reposDir ~/repos
skbd config set github.org <org>
```

- `reposDir` is the folder you clone into. The board looks for `owner/repo` at `<reposDir>/repo`, and an agent's worktree is cut from the clone it finds there. A clone that lives somewhere else can be [named by itself](./worktrees.md#tell-skeinboard-where-your-repos-are).
- `github.org` limits the board to one organization. Without it, the board shows everything of yours on GitHub.

The board's settings window (`cmd-,`) edits the same values. [Settings](./settings.md) lists them all.

If your team plans in Linear, [connect it](./linear.md) as well. Otherwise go on to [Getting started](./getting-started.md).

## From a checkout

Use a checkout to work on Skeinboard itself. Besides the list above, it needs Rust 1.100 or later with the target the built-in plugins compile to, which `rustup target add wasm32-unknown-unknown` adds.

`mise install` in the repo brings the right Rust. Node and pnpm run only the docs site and the Nx task runner, and you can leave them out if you do not touch those.

### Clone

```bash
git clone https://github.com/AgentEnder/skeinboard.git ~/repos/skeinboard
cd ~/repos/skeinboard
```

### Build the app

```bash
app/bundle
```

This writes `app/target/Skeinboard.app`, which holds the board, `skbd` and the built-in themes.

Run `app/bundle` again after you pull changes. A board that is open during the rebuild shows **↻ relaunch** in its header, and a click restarts it in the new build.

### Link the command

```bash
mkdir -p ~/.local/bin
ln -sfn "$PWD/app/target/Skeinboard.app/Contents/MacOS/skbd" ~/.local/bin/skbd
```

`~/.local/bin` must be on your `PATH`. `skbd help` prints the commands when the link works.

### Link the skill

```bash
mkdir -p ~/.claude/skills
ln -sfn "$PWD/skills/skeinboard" ~/.claude/skills/skeinboard
```

## On Linux and Windows

`skbd` reads your work, keeps the tasks, starts agents in its built-in terminals and reviews pull requests, as it does on a Mac.

Build it from a clone. You need Rust 1.100 or later, and `gh` signed in. On Windows you need version 1809 of Windows 10 or later.

```bash
git clone https://github.com/AgentEnder/skeinboard.git
cd skeinboard
rustup target add wasm32-unknown-unknown
cargo build --release -p skbd-cli
```

This writes `app/target/release/skbd`, or `skbd.exe` on Windows. Put it on your `PATH`, then try the commands that stand in for the board.

| To                              | Run                                         |
| ------------------------------- | ------------------------------------------- |
| read your work from GitHub      | `skbd scan`                                 |
| see the columns                 | `skbd board`                                |
| put an agent on a task          | `skbd spawn <id>`                           |
| see every agent and its state   | `skbd agents`                               |
| list and open agents' terminals | `skbd term list`, `skbd term attach <term>` |

Nothing sweeps on a timer without the board, so run `skbd scan` when you want fresh cards. [Terminals](./terminals.md#on-windows) lists what differs on Windows.
