# Skeinboard

A piece of work often spans an issue, a pull request or two, and sometimes a Linear ticket. Skeinboard
puts them on **one card per job**, in a native app for macOS, Linux and Windows, in columns by who the job is waiting on.

![The board with a day of sample tasks in six columns](docs-site/public/pictures/board.jpg)

You work from the board. A card's buttons and menu put an agent (Claude Code or Codex) on the task,
take you to its terminal, review its pull request and merge it. The `skbd` command opens the board,
and agents and scripts use it to reach the same tasks.

![A pull request in the review pane, with a comment thread under a line of the diff](docs-site/public/pictures/pane.jpg)

Pull requests open in a review pane beside the board. You read the diff, comment on its lines, have the
agent answer or change the code, and post it all to GitHub as one review.

## Install

```bash
brew tap AgentEnder/skeinboard https://github.com/AgentEnder/skeinboard
brew install AgentEnder/skeinboard/skbd
```

On Linux, or on a Mac without Homebrew:

```bash
curl -fsSL https://github.com/AgentEnder/skeinboard/releases/latest/download/install.sh | sh
```

On Windows, in PowerShell:

```powershell
irm https://github.com/AgentEnder/skeinboard/releases/latest/download/install.ps1 | iex
```

`docs/install.md` has the rest of the setup, and `docs/linear.md` connects Linear if you use it.

To teach Claude Code, Codex and other agents to read and drive the board, add its skill:

```bash
npx skills add AgentEnder/skeinboard --skill skeinboard -g
```

To build it from source, with [mise](https://mise.jdx.dev) installed:

```bash
mise trust
mise run setup           # fetches the toolchain, builds the board and links skbd
```

`mise run build` builds without linking. On a Mac it writes `app/target/Skeinboard.app`, and `skbd` opens it. The bundle holds both programs, `skeinboard` and `skbd`, in `Contents/MacOS/`. On Linux and Windows it writes the same things to the folder `app/target/Skeinboard`.

The product is Rust throughout. pnpm and Node run the docs site, the skill's spec and the Nx task
runner, and nothing else.

## Use

```bash
skbd                             # open the board; it sweeps as it opens and every five minutes
```

Everything else happens in the window. Press `?` for the keys, right-click a card for its menu, and
open the settings with `cmd-,` (`ctrl-,` on Linux and Windows). The guides in `docs/` start at `docs/getting-started.md`.

Agents and scripts drive the same tasks from a terminal.

```bash
skbd board                       # the columns as text
skbd agents                      # tasks with an agent, blocked first
skbd scan                        # one sweep, without the board
```

## Why it is built this way

- **Correlation comes only from records the providers keep.** Those are GitHub's
  `closingIssuesReferences` and Linear attachments. Scraping `Fixes #123` out of a body is a guess,
  and a wrong edge fuses two unrelated jobs into one row with nothing to show it happened.
- **A ref's kind comes from its URL, never its grammar.** `nrwl/nx#36629` addresses an issue and a
  PR identically. Only `/pull/` versus `/issues/` tells them apart.
- **Records are written only when the bytes change.** An unconditional write wakes the UI's file
  watcher on every sweep, which turns a no-op scan into a full re-render.
- **Task ids are assigned once and never recomputed.** A branch, a worktree and a session get
  named after one.
- **Lanes are computed, never stored**, so nothing drags between columns. Moving a card means
  changing the PR or agent state the lane is derived from.

## Layout

| Path                           | What                                                                              |
| ------------------------------ | --------------------------------------------------------------------------------- |
| `crates/skbd-config`           | settings and the log format                                                       |
| `crates/skbd-store`            | the task model, the store, correlation and usage                                  |
| `crates/skbd-daemon-client`    | the daemon's protocol and its client                                              |
| `crates/skbd-agents`           | agent adapters and multiplexer drivers                                            |
| `crates/skbd-worktrees`        | worktree planning                                                                 |
| `crates/skbd-scan`             | the sweep of GitHub and Linear                                                    |
| `crates/skbd-board`            | the board view, jobs and themes                                                   |
| `crates/skbd-ops`              | what each command does, as typed operations the CLI and the app both call         |
| `crates/skbd-daemon`           | the daemon, with its server and terminal host                                     |
| `crates/skbd-cli`              | the `skbd` binary, which turns arguments into `skbd-ops` calls and prints text    |
| `app/`                         | the board, a native app in Rust, which reads and writes through `skbd-ops`        |
| `themes/`                      | theme packs, each a manifest, images and sounds (see `themes/README.md`)          |
| `skills/skeinboard/`           | the board skill, which `npx skills add` installs                                  |
| `skills/work-assigned-issues/` | an example skill that puts agents on a batch of issues, for `nrwl/nx` maintainers |
| `docs/`                        | the guides, one flat markdown file each                                           |
| `docs-site/`                   | the site that publishes them, built with Vike                                     |

## Workspace

The repo is an Nx workspace. Each crate and plugin is a project with the name in its `Cargo.toml`, so the
app is `skeinboard`. The others are `themes`, `docs`, `docs-site` and `workspace`, which has the skills.
`@monodon/rust` reads how the crates depend on each other from Cargo. A dependency Cargo does not know
of, such as the plugins built into `skbd-plugins`, is under `implicitDependencies` in `project.json`.

A Cargo workspace at the repo root builds the crates and the app into `app/target/`.

```bash
pnpm install
pnpm nx run-many -t test             # every crate's tests, the skill's spec and the site's tests
pnpm nx affected -t lint,test        # only what your changes reach
pnpm nx run skbd-store:test          # one crate
pnpm nx run-many -t lint,format:check,check
pnpm nx run docs:vale                # prose lint; needs vale, pinned in mise.toml
pnpm sfx                             # regenerate the theme sounds
```

To look at the board without opening it, draw it off screen. This fills an empty store with a few
tasks and saves one PNG per screen:

```bash
SKBD_DIR=$(mktemp -d) cargo run -p skeinboard --example pictures --features pictures -- /tmp/board-pictures
```

The guides have pictures of a sample task. Redraw them when the board's look changes:

```bash
docs-site/pictures
```

## Docs

```bash
pnpm nx run docs-site:dev            # the site at localhost:3000
pnpm nx run docs-site:build          # static pages and the search index, in docs-site/dist/client
pnpm nx run docs:generate            # rewrite the two reference pages from `skbd help` and the settings table
```

`docs/cli-reference.md` and `docs/settings.md` are generated by a Rust test,
`crates/skbd-cli/tests/docs.rs`. `docs:check` fails when either is stale.

## Release

```bash
pnpm nx release --skip-publish --dry-run     # what the next release would be
pnpm nx release --skip-publish               # commit and tag it here
git push --atomic --follow-tags origin main  # send it out
```

The commits since the last tag decide the version. A `feat` is a minor release, a `fix` is a patch, and
a breaking change is a major one. To choose it yourself, name it, as in `pnpm nx release minor --skip-publish`. Every crate
has the one version in `Cargo.toml`. Nx changes it there, writes `CHANGELOG.md`, commits and
tags the commit. Nothing leaves your machine until you push.

The tag starts `.github/workflows/release.yml`. It builds each system, installs each build, publishes
the release with its part of the changelog and points the Homebrew formula at it. That adds a commit to
`main`, so pull before the next release. `gh workflow run release.yml` builds and installs, and publishes nothing.

## License

MIT. See `LICENSE`.
