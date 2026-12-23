# Theme packs

A pack is a directory: one `theme.json`, plus the images and sounds it names. Packs are data and
never code, so one can come from anywhere. The board loads every valid pack it finds and picks
one per load.

```
my-theme/
  theme.json
  icons/   svg png webp gif jpg
  sfx/     wav mp3 ogg
```

## Where packs live

| Directory | What |
| --- | --- |
| `<repo>/themes/` | the two built in, `skein` and `slate`. The app bundle carries a copy |
| `<store>/themes/` (`SKBD_THEMES_DIR`) | yours; a pack here replaces a built-in one with the same id |

```bash
skbd themes                     # what was found, and anything broken
skbd theme install ./my-theme   # validate, then copy into your directory
```

Install refuses a pack that does not validate and lists every problem at once.

## theme.json

| Key | Required | What |
| --- | --- | --- |
| `schema` | yes | `1` |
| `id` | yes | lowercase, digits, dashes; must match the directory name |
| `name`, `blurb` | name | shown in the theme picker, and the name in the footer |
| `collection` | no | the name of a collection. The picker lists the packs that share one together, under that name |
| `tokens` | no | CSS custom properties, e.g. `--bg`, `--accent`, `--todo`, `--radius` |
| `icons` | yes | one image each for `todo active mine review community done scan logo` |
| `motion` | no | per lane: `spin`, `pulse` or `bob` |
| `icons.ready` | no | the icon for the `ready to merge` column, which appears only when a PR is approved, green and mergeable. Without it the column borrows the `done` icon |
| `headings` | no | rename a column |
| `layout.selection` | no | `reticle`, `outline` or `glow` |
| `layout.density` | no | `cozy` or `compact` |
| `layout.pixelArt` | no | `true` when the icons are small sprites that should scale without smoothing |
| `layout.chrome` | no | `glass`, `solid` or `window`. `glass` lets the backdrop show through the columns and cards. `solid` paints them in the pack's own colours. `window` is `solid` with a title bar in the accent colour on each column |
| `layout.edges` | no | `soft` or `hard`. `hard` gives buttons and tags a two-tone edge |
| `layout.footer` | no | `plain` or `taskbar`. `taskbar` adds a start button, which opens the command palette, and a clock |
| `fonts` | no | font names for `heading` (the column headings and every window's title) and `body` (everything else that is not fixed-width). The font has to be installed, or be one of the pack's own `.ttf`/`.otf` files listed under `files`; one that is neither falls back to the system's |
| `skin` | no | nine-slice PNGs for `column bar card button primary start strip`, each `{ src, slice, fill }`, with a `scale`, and a `controls` picture for the end of every title bar. [docs/themes.md](../docs/themes.md#skin) has the details |
| `sfx` | no | sounds for `move lane act alert scan error hover press start`. `start` plays once as the board opens |
| `laneSfx` | no | one sound per column (`todo community active mine review`), played as the cursor enters it; meant to match that column's icon |
| `volume` | no | 0 to 1 |
| `music`, `musicVolume` | no | a list of tracks, one picked at random per load and looped quietly; stops when the tab is hidden. An entry is a path, or `{ src, title, volume }` |
| `backdrops`, `backdropDim` | no | a list of images and `mp4`/`webm` videos; one is picked at random per load. An entry is a path, or `{ src, title, loop, then, dim }`: a video loops unless `loop` is `false`, and one that plays once settles on the still named by `then` (or the pack's first image). An image with `tile: true` repeats at its own size |

Copy `skein/theme.json` for the full token list. A token left out falls back to the stylesheet's
default.

## What a pack cannot do

- Reorder the columns. Where a column sits is muscle memory, and a theme picked at random must
  not move it. A manifest that sets `layout.columns` is refused.
- Name a file outside its own directory. Paths are resolved and confined before anything is read.
- Serve anything but images, audio, video and fonts. Even its own `theme.json` is not reachable as an asset.
- Inject CSS. Token values containing `; { } < >` are refused.

## Built-in assets

The shipped icons are original drawings and the sounds are synthesized by
`cargo run -p skbd-board --example make_sfx`. The built-in packs name no game, film or other
product. A pack that does, or one that uses assets you own, lives in your directory and stays
out of the repo.
