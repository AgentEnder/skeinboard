# Themes

A theme pack sets the board's colours, icons, sounds, music and backdrops. A pack is a directory of plain files, so you can install one without rebuilding the app.

## What a pack is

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

A pack is data and never code. Skeinboard validates the manifest and refuses any path that leaves the pack's directory.

## Where packs live

| Directory                        | What                                                                                                |
| -------------------------------- | --------------------------------------------------------------------------------------------------- |
| `themes/` in the Skeinboard repo | the built-in packs. The app bundle carries a copy in `Contents/Resources/themes` and reads that one |
| `<store>/themes`                 | yours                                                                                               |

The store is `~/.skeinboard` unless the `store` setting moves it, so your packs are in `~/.skeinboard/themes` by default. The `themesDir` setting names a different directory, and `SKBD_THEMES_DIR` overrides it for one run.

Two packs are built in. `skein` is drawn in wool and thread, and `slate` uses plain shapes and a compact layout. Neither names a game or any other product, and a pack that does belongs in your directory.

A pack in your directory replaces a built-in pack with the same id.

## Choose a theme

With nothing chosen, the board picks a pack at random each time it opens, and it avoids the one it showed last time. The footer shows the pack's name, with `· random` after it while none is kept.

- Press `t` on the board to switch to another pack at random. This lets go of a kept theme.
- Click the theme's name in the footer to open the picker, and click a pack to keep it. Click it again to go back to a random pick. **Skeinboard > Themes…** opens the same picker.
- **View > Theme** in the menu bar lists every pack. **Choose at Random Each Launch** lets go of a kept theme, and **Another at Random** does what `t` does.

The kept theme is stored as `pinnedTheme` in `app-settings.json` in the store.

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

Installing a pack has no place on the board, so it takes a command.

```bash
skbd theme install ./example
```

`skbd theme install <dir>` validates the pack and then copies it into your themes directory. It refuses a pack that does not validate and lists every problem at once. Installing a pack whose id is already there replaces the old copy. The pack is in the picker the next time the board opens.

## Write a pack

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
  "hints": {
    "todo": "nothing opened yet",
    "active": "an agent or CI is on it",
    "mine": "waiting on you",
    "review": "waiting on a reviewer",
    "community": "in somebody else's hands"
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

### Manifest keys

| Key                          | Required | What                                                                                                          |
| ---------------------------- | -------- | ------------------------------------------------------------------------------------------------------------- |
| `schema`                     | yes      | `1`                                                                                                           |
| `id`                         | yes      | lowercase letters, digits and dashes. It must match the directory name                                        |
| `name`                       | yes      | shown in the bottom bar and the picker                                                                        |
| `blurb`                      | no       | a line about the pack                                                                                         |
| `icons`                      | yes      | one image each for `todo`, `active`, `mine`, `review`, `community`, `done`, `scan` and `logo`                 |
| `hints`                      | yes      | the line under each column heading, for `todo`, `active`, `mine`, `review` and `community`                    |
| `icons.ready`, `hints.ready` | no       | the icon and hint for the `ready to merge` column. Without them it borrows the `done` icon and a default hint |
| `headings`                   | no       | your own name for a column                                                                                    |
| `tokens`                     | no       | colours and the corner radius, listed below                                                                   |
| `motion`                     | no       | per column, one of `spin`, `pulse` or `bob`                                                                   |
| `layout.selection`           | no       | `reticle`, `outline` or `glow`                                                                                |
| `layout.density`             | no       | `cozy` or `compact`                                                                                           |
| `layout.pixelArt`            | no       | `true` when the icons are small sprites that should scale without smoothing                                   |
| `sfx`                        | no       | sounds for `move`, `lane`, `act`, `alert`, `scan`, `error`, `hover` and `press`                               |
| `laneSfx`                    | no       | one sound per column, played as the cursor enters it                                                          |
| `volume`                     | no       | 0 to 1, for sound effects                                                                                     |
| `music`                      | no       | a list of tracks. One is picked per load and looped                                                           |
| `musicVolume`                | no       | 0 to 1                                                                                                        |
| `backdrops`                  | no       | a list of images and videos shown behind the columns. One is picked per load                                  |
| `backdropDim`                | no       | 0 to 1                                                                                                        |

Column keys are the lane ids `todo`, `community`, `active`, `mine`, `review` and `ready`. They head the columns **to start**, **with others**, **in motion**, **your move**, **in review** and **ready to merge**.

### Tokens

Token names are CSS custom properties. The board reads these:

- `--bg`, `--panel`, `--card`, `--card-hi`, `--line`
- `--ink`, `--ink-dim`, `--ink-faint`
- `--accent`, `--accent-lt`, `--accent-dk`
- `--good`, `--bad`
- `--todo`, `--community`, `--active`, `--mine`, `--review`
- `--radius`

A colour is `#rgb`, `#rrggbb` or `#rrggbbaa`. `--radius` is a number of pixels, such as `6px`. A token that is left out or does not parse keeps the board's default.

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

A video loops unless `loop` is `false`. A video that plays once settles on the still named by `then`, which must be an image. `dim` and `volume` take 0 to 1.

### What a pack cannot do

- A pack cannot reorder the columns. A manifest that sets `layout.columns` is refused.
- A pack cannot name a file outside its own directory, or by an absolute path.
- A pack cannot name a file type other than the image, audio and video types above.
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
