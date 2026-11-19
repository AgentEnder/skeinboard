import { useEffect, useState } from 'react';

/**
 * Theme packs, as the browser sees them.
 *
 * Nothing about a theme is compiled in. The server lists the packs it found on
 * disk, this picks one, and everything a theme changes arrives as data: CSS
 * tokens, image files, sound files and a few layout choices.
 */

export type Lane = 'todo' | 'active' | 'mine' | 'review' | 'community';
export type IconSlot = Lane | 'done' | 'scan' | 'logo';
export type Sound =
  | 'move'
  | 'lane'
  | 'act'
  | 'alert'
  | 'scan'
  | 'error'
  | 'hover'
  | 'press'
  | `col:${Lane}`;

/** What plays when a pack predates a slot, so an older pack is not silent. */
const FALLBACK: Partial<Record<Sound, Sound>> = { hover: 'move', press: 'lane' };

/** Hovering happens constantly, so it sits well under everything else. */
const GAIN: Partial<Record<Sound, number>> = { hover: 0.45, press: 0.8 };

export type Backdrop = {
  src: string;
  /** Videos loop unless this is false. */
  loop?: boolean;
  /** The still a video that does not loop settles on when it ends. */
  then?: string;
  dim?: number;
};

export type Theme = {
  id: string;
  name: string;
  blurb?: string;
  base: string;
  tokens: Record<string, string>;
  icons: Record<IconSlot, string>;
  motion?: Partial<Record<Lane, 'spin' | 'pulse' | 'bob'>>;
  hints: Record<Lane, string>;
  headings?: Partial<Record<Lane, string>>;
  layout?: {
    selection?: 'reticle' | 'outline' | 'glow';
    density?: 'cozy' | 'compact';
    /** Icons are small sprites and should scale without smoothing. */
    pixelArt?: boolean;
  };
  sfx?: Partial<Record<Sound, string>>;
  /** The sound of each column's own collectible, played as the cursor enters it. */
  laneSfx?: Partial<Record<Lane, string>>;
  volume?: number;
  music?: string;
  musicVolume?: number;
  /** Images and videos to sit behind the board. One is picked per load. */
  backdrops?: (string | Backdrop)[];
  backdropDim?: number;
};

const TOKEN = (window as any).__WORK_TOKEN__ as string;

/** A pack file's URL. Asset requests carry the token like every other one. */
export const assetUrl = (theme: Theme, rel: string) => `${theme.base}/${rel}?t=${TOKEN}`;

export function ThemeIcon({
  theme,
  slot,
  size = 16,
  className = '',
}: {
  theme: Theme;
  slot: IconSlot;
  size?: number;
  className?: string;
}) {
  return (
    <img
      src={assetUrl(theme, theme.icons[slot])}
      width={size}
      height={size}
      className={`ticon ${className}`}
      alt=""
      draggable={false}
    />
  );
}

/**
 * The theme for this load.
 *
 * `?theme=` pins one, which is what makes a visual bug reproducible. Otherwise
 * pick at random while refusing an immediate repeat, so reloading changes it.
 */
export function pickTheme(themes: Theme[], search: string, lastId: string | null): Theme {
  // The URL wins, then the one chosen in the picker, then chance.
  const wanted = new URLSearchParams(search).get('theme') ?? localStorage.getItem('pinnedTheme');
  const pinned = themes.find((t) => t.id === wanted);
  if (pinned) return pinned;
  const pool = themes.length > 1 ? themes.filter((t) => t.id !== lastId) : themes;
  return pool[Math.floor(Math.random() * pool.length)];
}

const isVideo = (src: string) => /\.(mp4|webm)$/i.test(src);

/**
 * One of the theme's backdrops, refusing an immediate repeat.
 *
 * A video that plays once needs somewhere to land. If it names no still of its
 * own, it borrows the pack's first image, so it never ends on a frozen frame
 * of whatever the last second happened to be.
 */
export function pickBackdrop(theme: Theme): Backdrop | null {
  const all = (theme.backdrops ?? []).map((b) => (typeof b === 'string' ? { src: b } : b));
  if (!all.length) return null;
  const key = `backdrop:${theme.id}`;
  const last = localStorage.getItem(key);
  const pool = all.length > 1 ? all.filter((b) => b.src !== last) : all;
  const chosen = pool[Math.floor(Math.random() * pool.length)];
  localStorage.setItem(key, chosen.src);
  if (isVideo(chosen.src) && chosen.loop === false && !chosen.then) {
    const still = all.find((b) => !isVideo(b.src));
    if (still) return { ...chosen, then: still.src };
  }
  return chosen;
}

export function BackdropLayer({ theme, backdrop }: { theme: Theme; backdrop: Backdrop }) {
  const [ended, setEnded] = useState(false);
  useEffect(() => setEnded(false), [backdrop.src]);
  const still = ended && backdrop.then ? backdrop.then : null;
  const dim = backdrop.dim ?? theme.backdropDim ?? 0.55;
  return (
    <div className="backdrop" style={{ ['--dim' as string]: dim }}>
      {still || !isVideo(backdrop.src) ? (
        <img key={still ?? backdrop.src} src={assetUrl(theme, still ?? backdrop.src)} alt="" />
      ) : (
        <video
          key={backdrop.src}
          src={assetUrl(theme, backdrop.src)}
          autoPlay
          muted
          playsInline
          loop={backdrop.loop !== false}
          onEnded={() => setEnded(true)}
        />
      )}
    </div>
  );
}

let applied: string[] = [];

/** Tokens onto the root, layout choices onto the body, so CSS reaches both. */
export function applyTheme(theme: Theme) {
  const root = document.documentElement.style;
  // Clear the last theme's tokens first. A pack may define fewer than the one
  // before it, and a leftover would bleed one game into the next.
  for (const key of applied) root.removeProperty(key);
  applied = Object.keys(theme.tokens);
  for (const key of applied) root.setProperty(key, theme.tokens[key]);
  document.body.dataset.theme = theme.id;
  document.body.dataset.selection = theme.layout?.selection ?? 'reticle';
  document.body.dataset.density = theme.layout?.density ?? 'cozy';
  document.body.dataset.pixel = theme.layout?.pixelArt ? 'on' : 'off';
}

/** A theme's sounds, loaded once and replayable while one is still ringing. */
export function createSounds(theme: Theme) {
  const loaded = new Map<string, HTMLAudioElement>();
  for (const [name, rel] of Object.entries(theme.sfx ?? {})) {
    const audio = new Audio(assetUrl(theme, rel));
    audio.preload = 'auto';
    loaded.set(name, audio);
  }
  for (const [lane, rel] of Object.entries(theme.laneSfx ?? {})) {
    const audio = new Audio(assetUrl(theme, rel));
    audio.preload = 'auto';
    loaded.set(`col:${lane}`, audio);
  }
  // Column sounds share one voice. They can be seconds long, and the cursor
  // crosses columns faster than that, so a new one has to cut the last one off
  // instead of piling on top of it.
  let columnVoice: HTMLAudioElement | null = null;

  return (name: Sound) => {
    const source = loaded.get(name) ?? loaded.get(FALLBACK[name] ?? '');
    if (!source) return;
    const column = name.startsWith('col:');
    const voice = source.cloneNode() as HTMLAudioElement;
    voice.volume = (theme.volume ?? 0.35) * (GAIN[name] ?? (column ? 0.6 : 1));
    if (column) {
      columnVoice?.pause();
      columnVoice = voice;
    }
    // Browsers refuse audio before the first key or click. That is expected.
    voice.play().catch(() => {});
  };
}

/** Z-target brackets, drawn over whatever card the cursor is on. */
export function Reticle() {
  const corner = 'M0 9V2a2 2 0 012-2h7';
  return (
    <svg className="reticle" viewBox="0 0 100 100" preserveAspectRatio="none" aria-hidden>
      <g
        stroke="currentColor"
        strokeWidth="2.4"
        fill="none"
        strokeLinecap="round"
        vectorEffect="non-scaling-stroke"
      >
        <path d={corner} transform="translate(1,1)" />
        <path d={corner} transform="translate(99,1) rotate(90)" />
        <path d={corner} transform="translate(99,99) rotate(180)" />
        <path d={corner} transform="translate(1,99) rotate(270)" />
      </g>
    </svg>
  );
}
