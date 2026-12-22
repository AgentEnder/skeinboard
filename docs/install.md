# Install

Skeinboard is a desktop app and a command, `skbd`. Both run on macOS 12 or later, on Linux, and on Windows 10 version 1809 or later. You also need the GitHub CLI, signed in with `gh auth login`.

## On a Mac

```bash
brew tap AgentEnder/skeinboard https://github.com/AgentEnder/skeinboard
brew install AgentEnder/skeinboard/skbd
```

`brew upgrade skbd` moves to a new release.

Without Homebrew, this puts Skeinboard in your Applications folder and links `skbd` into `~/.local/bin`, which must be on your `PATH`.

```bash
curl -fsSL https://github.com/AgentEnder/skeinboard/releases/latest/download/install.sh | sh
```

Apple has not notarized the app, so macOS blocks a copy you download in a browser. Use one of the commands above.

## On Linux

```bash
curl -fsSL https://github.com/AgentEnder/skeinboard/releases/latest/download/install.sh | sh
```

This puts Skeinboard in `~/.local/share/Skeinboard`, adds it to your desktop's menu and links `skbd` into `~/.local/bin`, which must be on your `PATH`. It names any library the board needs that your system does not have.

The builds are for x86_64 and arm64, and need glibc 2.35 or later. Ubuntu 22.04, Debian 12 and Fedora 36 all have it. The board runs under Wayland and X11, and draws with Vulkan. If the window does not open, check that `vulkaninfo` finds a driver.

## On Windows

Run this in PowerShell.

```powershell
irm https://github.com/AgentEnder/skeinboard/releases/latest/download/install.ps1 | iex
```

This puts Skeinboard in `%LOCALAPPDATA%\Programs\Skeinboard`, and adds it to the Start menu and your `PATH`. Open a new terminal to use `skbd`.

[Terminals](./terminals.md#on-windows) lists what differs on Windows.

## Update

`brew upgrade skbd` updates a Homebrew install. Otherwise, run the install command again. Restart the board to open the new version.

Each [release](https://github.com/AgentEnder/skeinboard/releases) also has the archives and their checksums, and the install scripts check them. Set `SKBD_VERSION` to install an older release.

## Check it

```bash
skbd scan --dry-run
```

This reads your work from GitHub and prints what the board would hold, without writing anything. If it lists your issues and pull requests, you are ready. If it fails, see [Troubleshooting](./troubleshooting.md).

## Teach your agents the board

A skill tells Claude Code, Codex and other agents how to read and drive the board. With [Node](https://nodejs.org) installed, add it for every project.

```bash
npx skills add AgentEnder/skeinboard --skill skeinboard -g
```

`npx skills update skeinboard -g` brings it up to date.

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

## Build from source

Build it yourself to work on Skeinboard, or to run a change that is not released yet. You need [mise](https://mise.jdx.dev), which fetches the right Rust, and what your system builds with:

- **macOS** needs Xcode.
- **Linux** needs the libraries that `mise run linux-deps` installs on Debian and Ubuntu. On another distribution, install the ones `mise.toml` lists under the names it gives them.
- **Windows** needs CMake, and the Visual Studio Build Tools with the C++ workload.

```bash
git clone https://github.com/AgentEnder/skeinboard.git
cd skeinboard
mise trust
mise run setup
```

This builds the app into `app/target` and links `skbd` into `~/.local/bin`. On Linux it also adds the board to your desktop's menu. On Windows, add `app\target\Skeinboard` to your `PATH` yourself.

Run `mise run build` after you pull changes. A board that is open during the rebuild shows **↻ relaunch** in its header, and a click restarts it in the new build.
