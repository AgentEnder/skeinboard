# Themes

A theme sets the board's colours, icons, sounds, music and backdrop. Two are built in. `skein` is drawn in wool and thread, and `slate` uses plain shapes and a compact layout.

![The board in the skein pack](../docs-site/public/pictures/board.jpg)

![The same board in the slate pack](../docs-site/public/pictures/board-slate.jpg)

## Choose a theme

With nothing chosen, the board picks a theme at random each time it opens, and it avoids the one it showed last time. The footer shows the pack's name, with a shuffle icon after it while none is kept.

- Press `t` on the board to switch to another pack at random. This lets go of a kept theme.
- Click the theme's name in the footer to open the picker, and click a pack to keep it. Click it again to go back to a random pick. **Skeinboard > Themes…** opens the same picker.
- **View > Theme** in the menu bar lists every pack. **Choose at Random Each Launch** lets go of a kept theme, and **Another at Random** does what `t` does.

The picker also lists the chosen pack's backdrops and music tracks. Each is picked at random until you keep one, and that choice is stored per pack. A pack that fails validation appears in the picker with the reason and is never chosen.

## Backdrop and sound

| To                                   | Do this                                                          |
| ------------------------------------ | ---------------------------------------------------------------- |
| show or hide the backdrop            | press `v`, or pick **View > Hide Backdrop** or **Show Backdrop** |
| turn sound and music off or on       | press `m`, or pick **View > Mute Sound** or **Unmute Sound**     |
| set a level for each sound and track | pick **View > Sound Mixer…**, or press **mixer…** in the picker  |

The mixer has a level and a switch for all effects, for music, and for each sound and track of the theme. Effect levels are kept by name across themes, and music levels are kept per track.

The other keys are in [The board](./board.md).

## Install a pack

A theme comes as a pack, which is a folder of images and sounds with a `theme.json`. A pack holds no code. Install one from a terminal.

```bash
skbd theme install ./example
```

`skbd theme install <dir>` validates the pack and then copies it into your themes directory. It refuses a pack that does not validate and lists every problem at once. Installing a pack whose id is already there replaces the old copy. The pack is in the picker the next time the board opens.

## Write a pack

A pack holds one manifest, `theme.json`, and the images and sounds the manifest names.

```text
example/
  theme.json
  icons/      svg png webp gif jpg
  sfx/        wav mp3 ogg
  music/      wav mp3 ogg
  backdrops/  images, or mp4 and webm video
```

The subdirectory names are yours to choose. The manifest names each file by its path inside the pack.

Start from a copy of a built-in pack's `theme.json`, or from this one.

```json
{
  "schema": 1,
  "id": "example",
  "name": "Example",
  "blurb": "A plain dark pack.",
  "tokens": {
    "--bg": "#101418",
    "--accent": "#e0a030",
    "--radius": "6px"
  },
  "icons": {
    "todo": "icons/todo.svg",
    "active": "icons/active.svg",
    "mine": "icons/mine.svg",
    "review": "icons/review.svg",
    "community": "icons/community.svg",
    "done": "icons/done.svg",
    "scan": "icons/scan.svg",
    "logo": "icons/logo.svg"
  },
  "motion": { "active": "spin" },
  "layout": { "selection": "outline", "density": "cozy" },
  "sfx": { "move": "sfx/move.wav", "alert": "sfx/alert.wav" },
  "music": ["music/loop.ogg"],
  "backdrops": ["backdrops/night.png"]
}
```

Then check it by installing it and opening the board on it.

```bash
skbd theme install ./example
skbd ui --theme example
```

### Where packs live

| Directory                        | What                                                                                                |
| -------------------------------- | --------------------------------------------------------------------------------------------------- |
| `themes/` in the Skeinboard repo | the built-in packs. The app bundle carries a copy in `Contents/Resources/themes` and reads that one |
| `<store>/themes`                 | yours                                                                                               |

The store is `~/.skeinboard` unless the `store` setting moves it, so your packs are in `~/.skeinboard/themes` by default. The `themesDir` setting names a different directory, and `SKBD_THEMES_DIR` overrides it for one run.

A pack in your directory replaces a built-in pack with the same id.

### Manifest keys

| Key                | Required | What                                                                                          |
| ------------------ | -------- | --------------------------------------------------------------------------------------------- |
| `schema`           | yes      | `1`                                                                                           |
| `id`               | yes      | lowercase letters, digits and dashes. It must match the directory name                        |
| `name`             | yes      | shown in the bottom bar and the picker                                                        |
| `blurb`            | no       | a line about the pack                                                                         |
| `collection`       | no       | the name of the collection the picker lists the pack under, such as `Classic OS`              |
| `icons`            | yes      | one image each for `todo`, `active`, `mine`, `review`, `community`, `done`, `scan` and `logo` |
| `icons.ready`      | no       | the icon for the `ready to merge` column. Without it the column borrows the `done` icon       |
| `headings`         | no       | your own name for a column                                                                    |
| `tokens`           | no       | colours and the corner radius, listed below                                                   |
| `motion`           | no       | per column, one of `spin`, `pulse` or `bob`                                                   |
| `layout.selection` | no       | `reticle`, `outline` or `glow`                                                                |
| `layout.density`   | no       | `cozy` or `compact`                                                                           |
| `layout.pixelArt`  | no       | `true` when the icons are small sprites that should scale without smoothing                   |
| `layout.chrome`    | no       | `glass`, `solid` or `window`, described below                                                 |
| `layout.edges`     | no       | `soft` or `hard`. `hard` gives buttons and tags a two-tone edge, lit from the top left        |
| `layout.footer`    | no       | `plain` or `taskbar`. `taskbar` adds a start button and a clock to the bottom bar             |
| `fonts`            | no       | font names for `heading` and `body`, and font `files`, described below                        |
| `skin`             | no       | pictures the columns, cards, buttons and bars are drawn with, described below                 |
| `sfx`              | no       | sounds for `move`, `lane`, `act`, `alert`, `scan`, `error`, `hover`, `press` and `start`      |
| `laneSfx`          | no       | one sound per column, played as the cursor enters it                                          |
| `volume`           | no       | 0 to 1, for sound effects                                                                     |
| `music`            | no       | a list of tracks. One is picked per load and looped                                           |
| `musicVolume`      | no       | 0 to 1                                                                                        |
| `backdrops`        | no       | a list of images and videos shown behind the columns. One is picked per load                  |
| `backdropDim`      | no       | 0 to 1                                                                                        |

Column keys are the lane ids `todo`, `community`, `active`, `mine`, `review` and `ready`. They head the columns **to start**, **with others**, **in motion**, **your move**, **in review** and **ready to merge**.

### Collections

Packs that name the same `collection` are listed together in the theme picker, under that name. A press on the name opens or shuts the list. A shut collection shows the logos of its packs, and the one that holds the theme in use starts open.

```json
{ "collection": "Classic OS" }
```

A pack that names no collection is listed alone, after the collections.

### Chrome

`layout.chrome` sets how the columns, the cards and the bars are painted over a backdrop.

| Value    | What                                                                      |
| -------- | ------------------------------------------------------------------------- |
| `glass`  | the backdrop shows through, blurred. This is the default                  |
| `solid`  | the columns, cards and bars are painted in `--panel` and `--card`, opaque |
| `window` | `solid`, and each column's heading is a title bar in the accent colour    |

Under `solid` and `window` the backdrop shows only between the columns.

The start button of a `taskbar` footer shows the pack's `logo` icon and opens the command palette. The `start` sound plays once, as the board opens.

### Fonts

`fonts` names the fonts the board is lettered in.

```json
{ "fonts": { "heading": "Trebuchet MS", "body": "Tahoma" } }
```

`heading` letters the column headings and the title of every window. `body` letters the rest, apart from fixed-width text. A font has to be installed on the computer, and one that is not falls back to the system's font.

A pack can bring its own fonts. List the `.ttf` and `.otf` files under `files`, and name the family they hold as `heading` or `body`.

```json
{
  "fonts": {
    "heading": "Selawik",
    "body": "Selawik",
    "files": ["fonts/selawk.ttf", "fonts/selawkb.ttf"]
  }
}
```

Ship only fonts whose licence lets you.

### Skin

A skin replaces what the board paints with the pack's own pictures. Each part is a PNG cut into nine pieces. The corners keep their size, and the edges and the middle fill the space between.

```json
{
  "skin": {
    "scale": 2,
    "controls": "skin/controls.png",
    "controlsSide": "right",
    "parts": {
      "bar": { "src": "skin/bar.png", "slice": [18, 16, 8, 16] },
      "button": { "src": "skin/button.png", "slice": [8, 8, 8, 8], "fill": "stretch" }
    }
  }
}
```

| Part      | What it draws                                                             |
| --------- | ------------------------------------------------------------------------- |
| `column`  | a column, behind its cards                                                |
| `bar`     | a column's title bar                                                      |
| `card`    | a card                                                                    |
| `button`  | a button                                                                  |
| `primary` | a button in the accent colour. Without it these use `button`              |
| `start`   | the start button of a `taskbar` footer. Without it the button is `button` |
| `strip`   | the bar across the top and the one across the bottom                      |

`slice` is how much of the top, right, bottom and left keeps its size, in the picture's own pixels. `fill` is `stretch` or `tile`, and says how the edges and the middle cover their space. `scale` is how many of the picture's pixels make one point, so a picture drawn for a sharp display sets `2`.

`controls` is one picture shown at the end of every title bar, such as a window's close and minimise buttons. It is for show and takes no clicks. `controlsSide` is `left` or `right`.

A part with a picture loses the board's own fill, border and shadow. Its lettering still takes its colour from the tokens.

### Tokens

Token names are CSS custom properties. The board reads these:

- `--bg`, `--panel`, `--card`, `--card-hi`, `--line`
- `--ink`, `--ink-dim`, `--ink-faint`
- `--accent`, `--accent-lt`, `--accent-dk`
- `--title`, `--title-lt`, `--title-ink`
- `--strip`, `--strip-ink`
- `--good`, `--bad`
- `--todo`, `--community`, `--active`, `--mine`, `--review`
- `--radius`

A colour is `#rgb`, `#rrggbb` or `#rrggbbaa`. `--radius` is a number of pixels, such as `6px`. A token that is left out or does not parse keeps the board's default.

`--title` and `--title-lt` colour a column's title bar under `window` chrome, and `--title-ink` letters it. Left out, they follow the accent. `--strip` colours the bars across the top and the bottom, and `--strip-ink` letters them.

Tags and chips follow `--radius`. Under 5 pixels a pill becomes a box with that corner.

### Music and backdrop entries

An entry in `music` or `backdrops` is a path, or an object with a `src`.

```json
{
  "music": [{ "src": "music/loop.ogg", "title": "Loop", "volume": 0.4 }],
  "backdrops": [
    "backdrops/night.png",
    {
      "src": "backdrops/intro.mp4",
      "title": "Intro",
      "loop": false,
      "then": "backdrops/night.png",
      "dim": 0.5
    }
  ]
}
```

An `.mp4` holds H.264 video, and a `.webm` holds VP8 or VP9. macOS also plays HEVC in an `.mp4`, but Linux and Windows do not. A video loops unless `loop` is `false`. A video that plays once settles on the still named by `then`, which must be an image. `dim` and `volume` take 0 to 1.

An image with `"tile": true` repeats across the window at its own size instead of being stretched over it. Draw a tile one pixel to the point.

### What a pack cannot do

- A pack cannot reorder the columns. A manifest that sets `layout.columns` is refused.
- A pack cannot name a file outside its own directory, or by an absolute path.
- A pack cannot name a file type other than the image, audio, video and font types above.
- A token value cannot contain `;`, `{`, `}`, `<` or `>`.

The repo's own notes on the format are in [themes/README.md](../themes/README.md).

## From the command line

```bash
skbd themes
skbd themes --json
skbd ui --theme example
```

`skbd themes` prints each pack's id, whether it is `builtin` or `user`, and its name. A pack that fails validation is listed as `BROKEN` with its first problem. The last two lines print the two directories that were searched.

`skbd ui --theme <id>` starts one launch on that pack. It wins over the kept theme for that launch and does not change it.
