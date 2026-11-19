# work-board

One board over the three places a job lives. GitHub has issues and pull requests in one number
space, Linear has tickets, and a single piece of work routinely spans several of each. This
collapses that into **one task per job** and answers the only question worth asking at a glance,
which is who it is waiting on.

```
work-scan  ->  ~/.nx-work/tasks/*.md  ->  work-ui  ->  one page
 providers      the store, one file       watcher      four columns
 + their        per task                  + SSE        by who is blocked
 own links
```

## Install

```bash
npm install
npm run build

ln -sfn "$PWD/tools/work"      ~/.local/bin/work
ln -sfn "$PWD/tools/work-scan" ~/.local/bin/work-scan
ln -sfn "$PWD/tools/work-ui"   ~/.local/bin/work-ui
ln -sfn "$PWD/skills/work-board" ~/.claude/skills/work-board
ln -sfn "$PWD/skills/work-assigned-issues" ~/.claude/skills/work-assigned-issues
```

`generated/board.js` is committed, so a fresh clone runs without a build and without a network.

## Use

```bash
work-scan                        # one GraphQL round trip per provider
work-ui --scan --rescan 300 --open
work board                       # the same thing in a terminal
work agents                      # tasks with a herdr tab, blocked first
```

## Why it is built this way

- **Correlation comes only from records the providers keep** — GitHub's `closingIssuesReferences`
  and Linear attachments. Scraping `Fixes #123` out of a body is a guess dressed as a fact, and a
  wrong edge silently fuses two unrelated jobs into one row.
- **A ref's kind comes from its URL, never its grammar.** `nrwl/nx#36629` addresses an issue and a
  PR identically. Only `/pull/` versus `/issues/` tells them apart.
- **Records are written only when the bytes change.** An unconditional write wakes the UI's file
  watcher on every sweep, which turns a no-op scan into a full re-render.
- **Task ids are assigned once and never recomputed.** A branch, a worktree and a session get
  named after one.
- **Lanes are computed, never stored**, so nothing drags between columns. Moving a card means
  changing the PR or agent state the lane is derived from.

## Layout

| Path | What |
| --- | --- |
| `tools/work` | the CLI every skill and agent writes through |
| `tools/work-scan` | the provider sweep and the correlation |
| `tools/work-ui` | a zero-dependency server over the store |
| `tools/work-lib/` | store, refs, reconcile, herdr, board model |
| `tools/work-lib/ui/` | the React board |
| `themes/` | theme packs: a manifest, images and sounds each (see `themes/README.md`) |
| `skills/work-board/` | the board skill, symlinked into `~/.claude/skills` |
| `skills/work-assigned-issues/` | the skill that puts agents on issues, symlinked the same way |

## Test

```bash
npm test
```
