/**
 * One game per load.
 *
 * A theme supplies the palette as CSS custom properties, a collectible for each
 * column, and the flavour line under each heading. Structure lives in
 * board.html and never moves; only the tokens and the icons change, so a theme
 * cannot break the layout.
 */

export type Lane = 'todo' | 'active' | 'mine' | 'review';
type IconProps = { size?: number; className?: string };
export type Icon = (p: IconProps) => JSX.Element;

export type Theme = {
  id: string;
  name: string;
  blurb: string;
  vars: Record<string, string>;
  icons: Record<Lane, Icon> & { done: Icon; scan: Icon; logo: Icon };
  hint: Record<Lane, string>;
};

const svg = (size: number, className: string | undefined, children: JSX.Element) => (
  <svg
    viewBox="0 0 24 24"
    style={{ width: size, height: size, display: 'block' }}
    className={className}
    aria-hidden
  >
    {children}
  </svg>
);

const ink = 'rgba(0,0,0,.55)';

// ---------------------------------------------------------------------------
// Ocarina of Time
// ---------------------------------------------------------------------------

const Rupee: Icon = ({ size = 16, className }) =>
  svg(size, className, (
    <>
      <path d="M12 1.8l6.6 5.1v10.2L12 22.2l-6.6-5.1V6.9z" fill="currentColor" stroke={ink} strokeWidth="1.2" strokeLinejoin="round" />
      <path d="M12 1.8L8.4 12 12 22.2 15.6 12z" fill="rgba(255,255,255,.26)" />
      <path d="M5.4 6.9L8.4 12l-3 5.1z" fill="rgba(0,0,0,.22)" />
    </>
  ));

const Ocarina: Icon = ({ size = 16, className }) =>
  svg(size, className, (
    <>
      <path d="M3.4 13.4c0-3.4 3.6-5.8 8.4-5.8s8.8 2 8.8 5.2c0 2.6-2.4 4-5 4-2.2 0-3-1-5.2-1-2 0-3 1.2-4.4 1.2-1.6 0-2.6-1.2-2.6-3.6z" fill="currentColor" stroke={ink} strokeWidth="1.2" strokeLinejoin="round" />
      <g fill="rgba(0,0,0,.5)">
        <circle cx="8.4" cy="12.6" r="1.05" />
        <circle cx="12" cy="12.2" r="1.05" />
        <circle cx="15.6" cy="12.6" r="1.05" />
      </g>
      <path d="M20.4 11.6l2.4-1.6" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" />
    </>
  ));

const Navi: Icon = ({ size = 16, className }) =>
  svg(size, className, (
    <>
      <g fill="currentColor" opacity=".45">
        <ellipse cx="7.4" cy="8.4" rx="4.6" ry="3.1" transform="rotate(-38 7.4 8.4)" />
        <ellipse cx="16.6" cy="8.4" rx="4.6" ry="3.1" transform="rotate(38 16.6 8.4)" />
        <ellipse cx="8.2" cy="16" rx="3.6" ry="2.4" transform="rotate(34 8.2 16)" />
        <ellipse cx="15.8" cy="16" rx="3.6" ry="2.4" transform="rotate(-34 15.8 16)" />
      </g>
      <circle cx="12" cy="12" r="3.9" fill="#fff" opacity=".92" />
      <circle cx="12" cy="12" r="2.6" fill="currentColor" />
    </>
  ));

const SheikahEye: Icon = ({ size = 16, className }) =>
  svg(size, className, (
    <>
      <path d="M12 5.6c4.2 0 7.6 3 8.8 5.4-1.2 2.4-4.6 5.4-8.8 5.4s-7.6-3-8.8-5.4C4.4 8.6 7.8 5.6 12 5.6z" fill="currentColor" opacity=".32" />
      <circle cx="12" cy="11" r="3.1" fill="currentColor" />
      <path d="M12 15.8l-2 4.8h4z" fill="currentColor" />
    </>
  ));

const Chest: Icon = ({ size = 16, className }) =>
  svg(size, className, (
    <>
      <path d="M3 10.5A5 5 0 0112 8a5 5 0 019 2.5V12H3z" fill="currentColor" opacity=".8" />
      <rect x="3" y="12" width="18" height="8.4" rx="1.4" fill="currentColor" />
      <rect x="10.6" y="10.6" width="2.8" height="5" rx="1" fill="rgba(0,0,0,.55)" />
    </>
  ));

const MusicNote: Icon = ({ size = 16, className }) =>
  svg(size, className, (
    <>
      <path d="M10 4.6l9-2v3.2l-9 2z" fill="currentColor" />
      <rect x="9" y="4.6" width="1.8" height="12.2" fill="currentColor" />
      <rect x="17.2" y="2.6" width="1.8" height="10.2" fill="currentColor" />
      <ellipse cx="6.8" cy="17.4" rx="3.4" ry="2.6" fill="currentColor" />
      <ellipse cx="15" cy="13.4" rx="3.4" ry="2.6" fill="currentColor" />
    </>
  ));

const Triforce: Icon = ({ size = 16, className }) =>
  svg(size, className, (
    <>
      <path d="M12 2.4l5 8.6h-10z" fill="currentColor" />
      <path d="M6.6 12.2l5 8.6h-10z" fill="currentColor" />
      <path d="M17.4 12.2l5 8.6h-10z" fill="currentColor" />
    </>
  ));

const oot: Theme = {
  id: 'oot',
  name: 'Ocarina of Time',
  blurb: 'rupee ladder, Z-targets and a fairy that will not shut up',
  vars: {
    '--bg': '#0a0e1a',
    '--bg-wash': 'radial-gradient(1100px 650px at 50% -10%, #1b2748 0%, transparent 62%)',
    '--panel': '#121a2e',
    '--card': '#1a2340',
    '--card-hi': '#212c4e',
    '--line': '#2b3759',
    '--ink': '#e9edf7',
    '--ink-dim': '#9aa6bf',
    '--ink-faint': '#64708c',
    '--accent': '#ffcf3f',
    '--accent-lt': '#ffe9a0',
    '--accent-dk': '#9a6f10',
    '--todo': '#52e07a',
    '--active': '#b06bf0',
    '--mine': '#ff8a4a',
    '--review': '#5ab0ff',
    '--icon-todo': '#52e07a',
    '--icon-active': '#d8c9a0',
    '--icon-mine': '#8fe9ff',
    '--icon-review': '#ff6b5a',
    '--bad': '#ff5f52',
    '--good': '#52e07a',
    '--radius': '9px',
  },
  icons: { todo: Rupee, active: Ocarina, mine: Navi, review: SheikahEye, done: Chest, scan: MusicNote, logo: Triforce },
  hint: {
    todo: 'rupees in the grass',
    active: 'a song is playing',
    mine: 'hey! listen!',
    review: 'someone else is watching',
  },
};

// ---------------------------------------------------------------------------
// Banjo-Kazooie
// ---------------------------------------------------------------------------

const Jiggy: Icon = ({ size = 16, className }) =>
  svg(size, className, (
    <>
      <path d="M4 4h5.2a2.4 2.4 0 014.8 0H20v5.2a2.4 2.4 0 010 4.8V20h-6.2a2.4 2.4 0 00-4.8 0H4v-6.2a2.4 2.4 0 000-4.8V4z" fill="currentColor" stroke={ink} strokeWidth="1.3" strokeLinejoin="round" />
      <path d="M7 7.4h4.2" stroke="rgba(255,255,255,.5)" strokeWidth="1.5" strokeLinecap="round" />
    </>
  ));

const Skull: Icon = ({ size = 16, className }) =>
  svg(size, className, (
    <>
      <path d="M12 2.6c4.6 0 7.6 3.2 7.6 7.4 0 2.6-1.2 4.2-2.4 5.2v3.4a1.4 1.4 0 01-1.4 1.4H8.2a1.4 1.4 0 01-1.4-1.4v-3.4c-1.2-1-2.4-2.6-2.4-5.2C4.4 5.8 7.4 2.6 12 2.6z" fill="currentColor" stroke={ink} strokeWidth="1.1" strokeLinejoin="round" />
      <ellipse cx="9" cy="10" rx="2.1" ry="2.5" fill="rgba(0,0,0,.72)" />
      <ellipse cx="15" cy="10" rx="2.1" ry="2.5" fill="rgba(0,0,0,.72)" />
      <path d="M12 13.2l-1.2 2.2h2.4z" fill="rgba(0,0,0,.72)" />
      <g stroke="rgba(0,0,0,.6)" strokeWidth="1.1">
        <path d="M10 17.2v2.6M12 17.2v2.6M14 17.2v2.6" />
      </g>
    </>
  ));

const Honeycomb: Icon = ({ size = 16, className }) =>
  svg(size, className, (
    <>
      <path d="M12 2.2l8.2 4.9v9.8L12 21.8 3.8 16.9V7.1z" fill="currentColor" stroke={ink} strokeWidth="1.2" strokeLinejoin="round" />
      <path d="M12 7l4.2 2.5v5L12 17l-4.2-2.5v-5z" fill="rgba(0,0,0,.3)" />
    </>
  ));

const NoteDoor: Icon = ({ size = 16, className }) =>
  svg(size, className, (
    <>
      <path d="M4.4 20.4V9.6a7.6 7.6 0 0115.2 0v10.8z" fill="currentColor" stroke={ink} strokeWidth="1.2" strokeLinejoin="round" />
      <ellipse cx="10.4" cy="14.6" rx="2.4" ry="1.9" fill="rgba(0,0,0,.65)" />
      <rect x="12.2" y="7.4" width="1.5" height="7.2" fill="rgba(0,0,0,.65)" />
      <path d="M12.2 7.4l4.4-1v2.2l-4.4 1z" fill="rgba(0,0,0,.65)" />
    </>
  ));

const banjo: Theme = {
  id: 'banjo',
  name: 'Banjo-Kazooie',
  blurb: 'jiggies, musical notes and a shaman who wants paying',
  vars: {
    '--bg': '#141009',
    '--bg-wash': 'radial-gradient(1100px 650px at 50% -10%, #3a2d14 0%, transparent 62%)',
    '--panel': '#231b0f',
    '--card': '#2e2414',
    '--card-hi': '#3a2e1b',
    '--line': '#4a3a20',
    '--ink': '#fdf3dc',
    '--ink-dim': '#c0ac84',
    '--ink-faint': '#8a7753',
    '--accent': '#ffd34d',
    '--accent-lt': '#fff0b4',
    '--accent-dk': '#8a5f08',
    '--todo': '#ffcf3f',
    '--active': '#8fd94f',
    '--mine': '#ff7a3d',
    '--review': '#b08bff',
    '--icon-todo': '#ffcf3f',
    '--icon-active': '#ffe27a',
    '--icon-mine': '#f0e6cf',
    '--icon-review': '#ffb43d',
    '--bad': '#ff6a4a',
    '--good': '#8fd94f',
    '--radius': '14px',
  },
  icons: { todo: Jiggy, active: MusicNote, mine: Skull, review: Honeycomb, done: NoteDoor, scan: MusicNote, logo: Jiggy },
  hint: {
    todo: 'jiggies still in the ground',
    active: 'notes are dropping',
    mine: 'mumbo wants a word',
    review: 'waiting at the note door',
  },
};

// ---------------------------------------------------------------------------
// Super Mario 64
// ---------------------------------------------------------------------------

const Star: Icon = ({ size = 16, className }) =>
  svg(size, className, (
    <path d="M12 2.2l2.9 6.2 6.8.8-5 4.7 1.3 6.7L12 17.3l-6 3.3 1.3-6.7-5-4.7 6.8-.8z" fill="currentColor" stroke={ink} strokeWidth="1.3" strokeLinejoin="round" />
  ));

const Pipe: Icon = ({ size = 16, className }) =>
  svg(size, className, (
    <>
      <rect x="3.4" y="4.4" width="17.2" height="5" rx="1.4" fill="currentColor" stroke={ink} strokeWidth="1.1" />
      <rect x="5.8" y="9.4" width="12.4" height="10.6" fill="currentColor" stroke={ink} strokeWidth="1.1" />
      <rect x="7.4" y="9.4" width="2.4" height="10.6" fill="rgba(255,255,255,.28)" />
      <rect x="5.4" y="4.4" width="2.6" height="5" fill="rgba(255,255,255,.28)" />
    </>
  ));

const ExclamationBox: Icon = ({ size = 16, className }) =>
  svg(size, className, (
    <>
      <rect x="2.8" y="2.8" width="18.4" height="18.4" rx="2.6" fill="currentColor" stroke={ink} strokeWidth="1.3" />
      <g fill="rgba(0,0,0,.2)">
        <circle cx="5.9" cy="5.9" r="1.1" />
        <circle cx="18.1" cy="5.9" r="1.1" />
        <circle cx="5.9" cy="18.1" r="1.1" />
        <circle cx="18.1" cy="18.1" r="1.1" />
      </g>
      <path d="M10.7 6.4h2.6l-.5 8h-1.6z" fill="rgba(0,0,0,.75)" />
      <circle cx="12" cy="17.2" r="1.5" fill="rgba(0,0,0,.75)" />
    </>
  ));

const Coin: Icon = ({ size = 16, className }) =>
  svg(size, className, (
    <>
      <ellipse cx="12" cy="12" rx="6.4" ry="9.2" fill="currentColor" stroke={ink} strokeWidth="1.2" />
      <ellipse cx="12" cy="12" rx="3.2" ry="6" fill="rgba(0,0,0,.22)" />
      <ellipse cx="9.6" cy="9.4" rx="1" ry="2.2" fill="rgba(255,255,255,.5)" />
    </>
  ));

const CastleDoor: Icon = ({ size = 16, className }) =>
  svg(size, className, (
    <>
      <path d="M5 21V10a7 7 0 0114 0v11z" fill="currentColor" stroke={ink} strokeWidth="1.2" strokeLinejoin="round" />
      <path d="M12 3.4l1.5 3.2 3.5.4-2.6 2.4.7 3.4L12 11.1l-3.1 1.7.7-3.4L7 7l3.5-.4z" fill="rgba(0,0,0,.45)" />
      <rect x="11.2" y="15.4" width="1.6" height="5.6" rx=".8" fill="rgba(0,0,0,.45)" />
    </>
  ));

const Cap: Icon = ({ size = 16, className }) =>
  svg(size, className, (
    <>
      <path d="M3.4 15.4c0-5.4 3.6-9 8.6-9s8.6 3.4 8.6 8.2v1.6H12z" fill="currentColor" stroke={ink} strokeWidth="1.1" strokeLinejoin="round" />
      <path d="M3.4 15.4h9.4c-.4 2.2-3 3.4-6.2 3.4-2 0-3.2-1.2-3.2-3.4z" fill="currentColor" stroke={ink} strokeWidth="1.1" strokeLinejoin="round" />
      <circle cx="12" cy="10.6" r="3.1" fill="#fff" />
      <path d="M10.3 12.4l.5-3.6h.9l.3 1.6.3-1.6h.9l.5 3.6h-.9l-.2-2-.3 2h-.6l-.3-2-.2 2z" fill="currentColor" />
    </>
  ));

const mario64: Theme = {
  id: 'mario64',
  name: 'Super Mario 64',
  blurb: 'stars, coins and a block that wants hitting',
  vars: {
    '--bg': '#08112b',
    '--bg-wash': 'radial-gradient(1100px 650px at 50% -12%, #16306e 0%, transparent 64%)',
    '--panel': '#102048',
    '--card': '#16295a',
    '--card-hi': '#1d3570',
    '--line': '#2d4584',
    '--ink': '#f4f8ff',
    '--ink-dim': '#9fb4e4',
    '--ink-faint': '#6b82b8',
    '--accent': '#ffd800',
    '--accent-lt': '#fff08a',
    '--accent-dk': '#a07400',
    '--todo': '#ffd800',
    '--active': '#2fb04f',
    '--mine': '#ff5a4a',
    '--review': '#3f8dff',
    '--icon-todo': '#ffd800',
    '--icon-active': '#3ecb63',
    '--icon-mine': '#ffd800',
    '--icon-review': '#ffd800',
    '--bad': '#ff4438',
    '--good': '#3ecb63',
    '--radius': '16px',
  },
  icons: { todo: Star, active: Pipe, mine: ExclamationBox, review: Coin, done: CastleDoor, scan: Coin, logo: Cap },
  hint: {
    todo: 'stars still in their courses',
    active: 'gone down the pipe',
    mine: 'hit the ! block',
    review: 'coins in the bank',
  },
};

// ---------------------------------------------------------------------------
// Metroid Prime
// ---------------------------------------------------------------------------

const MissileTank: Icon = ({ size = 16, className }) =>
  svg(size, className, (
    <>
      <rect x="4.4" y="6.4" width="15.2" height="11.2" rx="1.6" fill="currentColor" stroke={ink} strokeWidth="1.1" />
      <path d="M9 12l3.4-3.2v2h3.2v2.4h-3.2v2z" fill="rgba(0,0,0,.68)" />
      <rect x="6.2" y="8.2" width="1.3" height="7.6" rx=".6" fill="rgba(0,0,0,.4)" />
    </>
  ));

const ScanReticle: Icon = ({ size = 16, className }) =>
  svg(size, className, (
    <>
      <g stroke="currentColor" strokeWidth="1.7" fill="none" strokeLinecap="round">
        <path d="M4 8.4V5.2a1.2 1.2 0 011.2-1.2h3.2" />
        <path d="M20 8.4V5.2a1.2 1.2 0 00-1.2-1.2h-3.2" />
        <path d="M20 15.6v3.2a1.2 1.2 0 01-1.2 1.2h-3.2" />
        <path d="M4 15.6v3.2a1.2 1.2 0 001.2 1.2h3.2" />
      </g>
      <circle cx="12" cy="12" r="3" fill="currentColor" />
    </>
  ));

const AlarmHex: Icon = ({ size = 16, className }) =>
  svg(size, className, (
    <>
      <path d="M12 2.4l8.4 4.8v9.6L12 21.6l-8.4-4.8V7.2z" fill="currentColor" stroke={ink} strokeWidth="1.1" strokeLinejoin="round" />
      <path d="M10.9 6.6h2.2l-.4 7.4h-1.4z" fill="rgba(0,0,0,.75)" />
      <circle cx="12" cy="16.8" r="1.35" fill="rgba(0,0,0,.75)" />
    </>
  ));

const EnergyTank: Icon = ({ size = 16, className }) =>
  svg(size, className, (
    <>
      <rect x="5" y="3.6" width="14" height="16.8" rx="6.6" fill="currentColor" stroke={ink} strokeWidth="1.1" />
      <rect x="11" y="7.6" width="2" height="8.8" rx=".9" fill="rgba(0,0,0,.6)" />
      <rect x="7.6" y="11" width="8.8" height="2" rx=".9" fill="rgba(0,0,0,.6)" />
    </>
  ));

const SaveStation: Icon = ({ size = 16, className }) =>
  svg(size, className, (
    <>
      <ellipse cx="12" cy="19" rx="8.4" ry="2.6" fill="currentColor" opacity=".55" />
      <rect x="9" y="5" width="6" height="13" rx="1.2" fill="currentColor" stroke={ink} strokeWidth="1" />
      <rect x="6.4" y="2.6" width="11.2" height="3" rx="1.2" fill="currentColor" />
    </>
  ));

const Visor: Icon = ({ size = 16, className }) =>
  svg(size, className, (
    <>
      <path d="M3.6 10.4a8.4 8.4 0 0116.8 0c0 4.4-3.8 7.6-8.4 7.6S3.6 14.8 3.6 10.4z" fill="currentColor" stroke={ink} strokeWidth="1.1" />
      <path d="M6.6 9.2a5.6 5.6 0 0110.8 0c0 2.6-2.4 4.4-5.4 4.4S6.6 11.8 6.6 9.2z" fill="rgba(0,0,0,.55)" />
      <circle cx="9.4" cy="8" r="1.3" fill="rgba(255,255,255,.65)" />
    </>
  ));

const metroid: Theme = {
  id: 'metroid',
  name: 'Metroid Prime',
  blurb: 'a scan visor, expansions on the map and something hostile',
  vars: {
    '--bg': '#07090c',
    '--bg-wash': 'radial-gradient(1100px 650px at 50% -10%, #1d2024 0%, transparent 60%)',
    '--panel': '#101418',
    '--card': '#161b21',
    '--card-hi': '#1e252d',
    '--line': '#2b333d',
    '--ink': '#e6f0f5',
    '--ink-dim': '#93a3b0',
    '--ink-faint': '#5d6b78',
    '--accent': '#ff9f1c',
    '--accent-lt': '#ffd08a',
    '--accent-dk': '#8a4f00',
    '--todo': '#39c0ff',
    '--active': '#ffb000',
    '--mine': '#ff3b30',
    '--review': '#5ee2a0',
    '--icon-todo': '#39c0ff',
    '--icon-active': '#ffb000',
    '--icon-mine': '#ff3b30',
    '--icon-review': '#5ee2a0',
    '--bad': '#ff3b30',
    '--good': '#5ee2a0',
    '--radius': '3px',
  },
  icons: { todo: MissileTank, active: ScanReticle, mine: AlarmHex, review: EnergyTank, done: SaveStation, scan: Visor, logo: Visor },
  hint: {
    todo: 'expansions on the map',
    active: 'scanning',
    mine: 'hostile contact',
    review: 'logged, awaiting review',
  },
};

// ---------------------------------------------------------------------------
// registry
// ---------------------------------------------------------------------------

export const THEMES: Theme[] = [oot, banjo, mario64, metroid];

export const byId = (id: string | null | undefined) =>
  THEMES.find((t) => t.id === id) ?? null;

/**
 * The theme for this load.
 *
 * `?theme=` pins one, which is what makes a bug reproducible. Otherwise pick at
 * random while refusing an immediate repeat, so reloading actually changes it.
 */
export function pickTheme(search: string, lastId: string | null): Theme {
  const pinned = byId(new URLSearchParams(search).get('theme'));
  if (pinned) return pinned;
  const pool = THEMES.length > 1 ? THEMES.filter((t) => t.id !== lastId) : THEMES;
  return pool[Math.floor(Math.random() * pool.length)];
}

/** Tokens onto the root, id onto the body, so CSS can reach both. */
export function applyTheme(theme: Theme) {
  for (const [key, value] of Object.entries(theme.vars)) {
    document.documentElement.style.setProperty(key, value);
  }
  document.body.dataset.theme = theme.id;
}

/** Z-target brackets, drawn over whatever card the cursor is on. */
export function Reticle() {
  const corner = 'M0 9V2a2 2 0 012-2h7';
  return (
    <svg className="reticle" viewBox="0 0 100 100" preserveAspectRatio="none" aria-hidden>
      <g stroke="currentColor" strokeWidth="2.4" fill="none" strokeLinecap="round" vectorEffect="non-scaling-stroke">
        <path d={corner} transform="translate(1,1)" />
        <path d={corner} transform="translate(99,1) rotate(90)" />
        <path d={corner} transform="translate(99,99) rotate(180)" />
        <path d={corner} transform="translate(1,99) rotate(270)" />
      </g>
    </svg>
  );
}
