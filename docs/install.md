# Install

Skeinboard is a desktop app and a command, `skbd`. Both run on macOS 12 or later, on Linux, and on Windows 10 version 1809 or later. You also need the GitHub CLI, signed in with `gh auth login`.

There are no releases yet, so every install builds from source. On a Mac, Homebrew does that for you. On [Linux](#on-linux) and [Windows](#on-windows) you build from a clone.

## On a Mac

Homebrew needs Xcode to build the app.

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

The formula follows the `main` branch, so `brew upgrade` does not see new commits. Run `brew reinstall skbd` to build the latest.

## On Linux

With [mise](https://mise.jdx.dev) installed, build the board from a clone.

```bash
git clone https://github.com/AgentEnder/skeinboard.git
cd skeinboard
mise trust
mise run linux-deps
mise run setup
```

`linux-deps` installs the libraries the board is built against, on Debian and Ubuntu. On another distribution, install the ones `mise.toml` lists under the names it gives them.

`setup` fetches Rust and builds `app/target/Skeinboard`, a folder that holds the board, `skbd` and the built-in themes. It links `skbd` into `~/.local/bin`, which must be on your `PATH`, and adds the board to your desktop's menu.

The board runs under Wayland and X11, and draws with Vulkan. If the window does not open, check that `vulkaninfo` finds a driver.

## On Windows

You need [mise](https://mise.jdx.dev), CMake, and the Visual Studio Build Tools with the C++ workload. Build the board from a clone, in PowerShell.

```powershell
git clone https://github.com/AgentEnder/skeinboard.git
cd skeinboard
mise trust
mise run build
```

This fetches Rust and writes `app\target\Skeinboard`, a folder that holds `skeinboard.exe`, `skbd.exe` and the built-in themes. Move the folder where you keep programs, and add it to your `PATH`. Pin `skeinboard.exe` to the taskbar to open the board from there.

[Terminals](./terminals.md#on-windows) lists what differs on Windows.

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

The board's settings window (`cmd-,`, or `ctrl-,` off the Mac) edits the same values. [Settings](./settings.md) lists them all.

If your team plans in Linear, [connect it](./linear.md) as well. Otherwise go on to [Getting started](./getting-started.md).

## From a checkout

Use a checkout to work on Skeinboard itself. On Linux and Windows the steps above already gave you one. On a Mac you need Xcode and [mise](https://mise.jdx.dev).

```bash
git clone https://github.com/AgentEnder/skeinboard.git
cd skeinboard
mise trust
mise run setup
```

This writes `app/target/Skeinboard.app`, which holds the board, `skbd` and the built-in themes, and links `skbd` into `~/.local/bin`. That folder must be on your `PATH`. `skbd --version` prints the version when the link works, and `skbd help` lists the commands.

Run `mise run build` after you pull changes. A board that is open during the rebuild shows **↻ relaunch** in its header, and a click restarts it in the new build.

### Link the skill

```bash
mkdir -p ~/.claude/skills
ln -sfn "$PWD/skills/skeinboard" ~/.claude/skills/skeinboard
```
