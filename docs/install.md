# Install

Skeinboard is a native macOS app with a command, `skbd`. You need:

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

## On Windows

`skbd` runs on Windows 10 version 1809 or later, with the daemon, sweeps and the built-in terminals. The board does not, so use `skbd board` and `skbd term`. Build the command with `cargo build --release -p skbd-cli`, which writes `app\target\release\skbd.exe`, and put that directory on your `PATH`. [Terminals](./terminals.md#on-windows) describes how terminals and reloads differ there.
