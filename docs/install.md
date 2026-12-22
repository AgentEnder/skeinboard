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

Install the libraries the board is built against. These are their names on Debian and Ubuntu.

```bash
sudo apt install build-essential clang cmake pkg-config libasound2-dev libfontconfig-dev \
  libwayland-dev libx11-xcb-dev libxkbcommon-dev libxkbcommon-x11-dev
```

With [Rust](https://rustup.rs) 1.100 or later, build the board from a clone.

```bash
git clone https://github.com/AgentEnder/skeinboard.git
cd skeinboard
rustup target add wasm32-unknown-unknown
app/bundle
```

This writes `app/target/Skeinboard`, a folder that holds the board, `skbd` and the built-in themes. Put `skbd` on your `PATH`, and the board in your desktop's menu.

```bash
mkdir -p ~/.local/bin ~/.local/share/applications
ln -sfn "$PWD/app/target/Skeinboard/skbd" ~/.local/bin/skbd
cp app/target/Skeinboard/dev.skeinboard.app.desktop ~/.local/share/applications/
```

The board runs under Wayland and X11, and draws with Vulkan. If the window does not open, check that `vulkaninfo` finds a driver.

## On Windows

You need [Rust](https://rustup.rs) 1.100 or later, CMake, and the Visual Studio Build Tools with the C++ workload. Build the board from a clone, in PowerShell.

```powershell
git clone https://github.com/AgentEnder/skeinboard.git
cd skeinboard
rustup target add wasm32-unknown-unknown
powershell -ExecutionPolicy Bypass -File app\bundle.ps1
```

This writes `app\target\Skeinboard`, a folder that holds `skeinboard.exe`, `skbd.exe` and the built-in themes. Move the folder where you keep programs, and add it to your `PATH`. Pin `skeinboard.exe` to the taskbar to open the board from there.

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

Use a checkout to work on Skeinboard itself. On Linux and Windows the steps above already gave you one. On a Mac it needs Xcode, and Rust 1.100 or later with the target the built-in plugins compile to, which `rustup target add wasm32-unknown-unknown` adds.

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

On a Mac this writes `app/target/Skeinboard.app`, which holds the board, `skbd` and the built-in themes.

Run the bundle script again after you pull changes. A board that is open during the rebuild shows **↻ relaunch** in its header, and a click restarts it in the new build.

### Link the command

```bash
mkdir -p ~/.local/bin
ln -sfn "$PWD/app/target/Skeinboard.app/Contents/MacOS/skbd" ~/.local/bin/skbd
```

`~/.local/bin` must be on your `PATH`. `skbd --version` prints the version when the link works, and `skbd help` lists the commands.

### Link the skill

```bash
mkdir -p ~/.claude/skills
ln -sfn "$PWD/skills/skeinboard" ~/.claude/skills/skeinboard
```
