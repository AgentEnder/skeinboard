/**
 * Theme packs, as the browser sees them.
 *
 * Nothing about a theme is compiled in. The server lists the packs it found on
 * disk, this picks one, and everything a theme changes arrives as data: CSS
 * tokens, image files, sound files and a few layout choices.
 */

export type Lane = 'todo' | 'active' | 'mine' | 'review' | 'community';
export type IconSlot = Lane | 'done' | 'scan' | 'logo';
export type Sound = 'move' | 'lane' | 'act' | 'alert' | 'scan' | 'error' | 'hover' | 'press';

/** What plays when a pack predates a slot, so an older pack is not silent. */
const FALLBACK: Partial<Record<Sound, Sound>> = { hover: 'move', press: 'lane' };

/** Hovering happens constantly, so it sits well under everything else. */
const GAIN: Partial<Record<Sound, number>> = { hover: 0.45, press: 0.8 };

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
  volume?: number;
  music?: string;
  musicVolume?: number;
  /** An image or a video behind the board. */
  backdrop?: string;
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
  const wanted = new URLSearchParams(search).get('theme');
  const pinned = themes.find((t) => t.id === wanted);
  if (pinned) return pinned;
  const pool = themes.length > 1 ? themes.filter((t) => t.id !== lastId) : themes;
  return pool[Math.floor(Math.random() * pool.length)];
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
  return (name: Sound) => {
    const source = loaded.get(name) ?? loaded.get(FALLBACK[name] ?? '');
    if (!source) return;
    const voice = source.cloneNode() as HTMLAudioElement;
    voice.volume = (theme.volume ?? 0.35) * (GAIN[name] ?? 1);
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
