import { createRoot } from 'react-dom/client';
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from 'react';
import {
  Reticle,
  Sound,
  Theme,
  BackdropLayer,
  Slot,
  backdropsOf,
  isVideo,
  labelOf,
  pickMusic,
  pinOf,
  setPin,
  tracksOf,
  ThemeIcon,
  applyTheme,
  pickBackdrop,
  assetUrl,
  createSounds,
  pickTheme,
} from './themes';
import { ReviewPr, reviewHtml } from './slack';

// ---------------------------------------------------------------------------
// model
// ---------------------------------------------------------------------------

const COLUMNS = ['todo', 'community', 'active', 'mine', 'review', 'ready'] as const;
type Lane = (typeof COLUMNS)[number];

const HEADING: Record<Lane, string> = {
  todo: 'to start',
  active: 'in motion',
  mine: 'your move',
  review: 'in review',
  community: 'with others',
  ready: 'ready to merge',
};

const EMPTY: Record<Lane, string> = {
  todo: 'all collected',
  active: 'nothing running',
  mine: 'nothing needs you',
  review: 'no PRs out for review',
  community: 'nobody else is on anything',
  ready: 'nothing ready',
};

type Ref = {
  ref: string;
  kind: 'pr' | 'issue';
  provider: 'github' | 'linear';
  label: string;
  url: string | null;
  title: string | null;
  state: string | null;
  ci: string | null;
  mergeable: string | null;
  mergeStateStatus: string | null;
  reviewDecision: string | null;
  pushedSinceReview: boolean | null;
  lastCommitAt: string | null;
  updatedAt: string | null;
  author: string | null;
  theirs: boolean;
  unresolved: boolean;
};

type Herdr = {
  tabId?: string;
  paneId?: string;
  agent?: string;
  action?: string;
  label?: string;
  startedAt?: string;
  status?: string | null;
};

type StackLink = { id: string; title: string; label: string };

type Task = {
  id: string;
  title: string;
  status: string | null;
  lane: Lane | 'done' | 'broken';
  reasons: string[];
  priority: { rank: number; name: string } | null;
  projects: string[];
  labels: string[];
  confidence: string | null;
  branch: string | null;
  sessionUrl: string | null;
  request: { action: string; at: string } | null;
  held: boolean;
  job: 'issue' | 'ci' | 'review' | 'pr';
  herdr: Herdr | null;
  stack: { on: StackLink[]; under: StackLink[]; depth: number } | null;
  startedAt: string | null;
  updated: string | null;
  issues: Ref[];
  prs: Ref[];
  file: string;
};

type Scan = {
  at: string | null;
  ok: boolean | null;
  error: string | null;
  summary: string | null;
  linear?: string | null;
  running: boolean;
} | null;

type Board = {
  statuses: string[];
  scan: Scan;
  counts: Record<string, number>;
  groups: Record<string, Task[]>;
  herdr: { available: boolean };
};

const TOKEN = (window as any).__WORK_TOKEN__ as string;

const api = (p: string, init?: RequestInit) =>
  fetch(p + (p.includes('?') ? '&' : '?') + 't=' + TOKEN, init).then((r) => r.json());

const post = (p: string, body: unknown) =>
  api(p, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify(body),
  });

// ---------------------------------------------------------------------------
// derived
// ---------------------------------------------------------------------------

function rel(iso?: string | null) {
  if (!iso) return '';
  const secs = (Date.now() - Date.parse(iso)) / 1000;
  if (!Number.isFinite(secs)) return '';
  if (secs < 90) return 'now';
  const mins = secs / 60;
  if (mins < 60) return `${Math.round(mins)}m`;
  if (mins < 1440) return `${Math.round(mins / 60)}h`;
  return `${Math.round(mins / 1440)}d`;
}

const days = (iso?: string | null) =>
  iso ? (Date.now() - Date.parse(iso)) / 86400000 : 0;

const OPEN = (r: Ref) => r.state === 'open' || r.state === 'draft';

const isStale = (r: Ref) =>
  OPEN(r) &&
  (r.mergeable === 'CONFLICTING' ||
    r.mergeStateStatus === 'DIRTY' ||
    r.mergeStateStatus === 'BEHIND');

const needsRebase = (t: Task) => t.prs.some(isStale);

/**
 * A PR's state as a glyph plus a word.
 *
 * Colour is never the only signal. Each state has its own symbol and its own
 * wording, so the row reads the same to someone who cannot tell red from green.
 */
function prState(r: Ref): [string, string] {
  if (r.state === 'merged') return ['\u2713 merged', 'good'];
  if (r.state === 'closed') return ['\u2715 closed', 'dim'];
  if (r.mergeable === 'CONFLICTING' || r.mergeStateStatus === 'DIRTY') return ['\u26a0 conflicts', 'bad'];
  if (r.mergeStateStatus === 'BEHIND') return ['\u21a7 behind', 'warn'];
  if (r.reviewDecision === 'CHANGES_REQUESTED') {
    return r.pushedSinceReview ? ['\u270e changes \u00b7 pushed', 'warn'] : ['\u270e changes', 'bad'];
  }
  if (r.reviewDecision === 'APPROVED') return ['\u2713 approved', 'good'];
  if (r.state === 'draft') return ['\u25c7 draft', 'draft'];
  return ['open', 'dim'];
}

/**
 * CI gets its own badge, told apart three ways at once: the glyph, the word,
 * and the shape of the chip (filled, dashed, outlined).
 */
function ciBadge(r: Ref): [string, string] | null {
  if (!OPEN(r)) return null;
  if (r.ci === 'failing') return ['\u2715 ci failed', 'fail'];
  if (r.ci === 'pending') return ['\u25cc ci running', 'run'];
  if (r.ci === 'passing') return ['\u2713 ci passed', 'pass'];
  return null;
}

/** The clock each column cares about. A todo's stamp is only the last sweep. */
function clockOf(t: Task, lane: Lane): [string, boolean] {
  if (lane === 'active' && t.startedAt) return [`run ${rel(t.startedAt)}`, false];
  if (lane === 'review') return [rel(t.updated), days(t.updated) >= 5];
  if (lane === 'todo') return ['', false];
  return [rel(t.updated), false];
}

/** Reasons name the full ref; the card's own rows already do. */
function shorten(text: string, t: Task) {
  let out = text;
  for (const r of [...t.prs, ...t.issues]) {
    if (r.provider === 'github') out = out.split(r.label).join(`#${r.label.split('#')[1]}`);
  }
  return out;
}

/**
 * The ways a column can be ordered.
 *
 * `smart` is the per-column order the server computes, which also keeps a
 * stack together. The other two are plain newest-first lists, by the last
 * activity GitHub recorded on any of the task's refs or by its last commit.
 */
const SORTS = ['smart', 'updated', 'commit'] as const;
type Sort = (typeof SORTS)[number];
const SORT_LABEL: Record<Sort, string> = {
  smart: 'smart order',
  updated: 'last update',
  commit: 'last commit',
};

const newest = (values: (string | null)[]) =>
  Math.max(0, ...values.map((v) => (v ? Date.parse(v) || 0 : 0)));

const sortKey: Record<Exclude<Sort, 'smart'>, (t: Task) => number> = {
  updated: (t) => newest([...t.prs, ...t.issues].map((r) => r.updatedAt)),
  commit: (t) => newest(t.prs.map((r) => r.lastCommitAt)),
};

/** What "work it" will actually do on this card, so the button can say so. */
const JOB_LABEL: Record<Task['job'], string> = {
  issue: 'work it',
  ci: 'fix CI',
  review: 'address review',
  pr: 'look at it',
};

/** Shape carries the level, so priority does not rest on colour. */
const PRIORITY_GLYPH: Record<number, string> = { 1: '\u25b2\u25b2', 2: '\u25b2', 3: '\u25c6', 4: '\u25bd' };

const haystack = (t: Task) =>
  [
    t.title,
    t.id,
    t.status,
    t.priority ? `priority:${t.priority.name}` : '',
    ...t.projects,
    ...t.labels,
    ...[...t.issues, ...t.prs].map((r) => `${r.label} ${r.title ?? ''}`),
  ]
    .join(' ')
    .toLowerCase();

// ---------------------------------------------------------------------------
// data
// ---------------------------------------------------------------------------

/**
 * One game per load, from whatever packs the server found on disk.
 *
 * Picked once and held, never re-picked on a refetch, so a scan landing does
 * not change the palette under you mid-read.
 */
type BrokenPack = { id: string; problem: string; more: number };

function useTheme() {
  const [themes, setThemes] = useState<Theme[]>([]);
  const [broken, setBroken] = useState<BrokenPack[]>([]);
  const [theme, setTheme] = useState<Theme | null>(null);
  const [muted, setMuted] = useState(() => localStorage.getItem('muted') === '1');
  const [backdrop, setBackdrop] = useState(() => localStorage.getItem('backdrop') !== 'off');

  useEffect(() => {
    api('/api/themes').then(({ packs, broken }: { packs: Theme[]; broken: BrokenPack[] }) => {
      setBroken(broken ?? []);
      setThemes(packs);
      if (packs.length) {
        setTheme(pickTheme(packs, location.search, localStorage.getItem('lastTheme')));
      }
    });
  }, []);

  useLayoutEffect(() => {
    if (!theme) return;
    applyTheme(theme);
    localStorage.setItem('lastTheme', theme.id);
  }, [theme]);

  // Chosen with the theme and held, so a refetch does not swap the picture.
  // `pins` only exists to re-run these when a variation is pinned or released.
  const [pins, setPins] = useState(0);
  const scene = useMemo(() => (theme ? pickBackdrop(theme) : null), [theme, pins]);
  const track = useMemo(() => (theme ? pickMusic(theme) : null), [theme, pins]);

  /** Pin one variation of a slot for this theme, or pass null to leave it to chance. */
  const pinSlot = useCallback(
    (slot: Slot, src: string | null) => {
      if (!theme) return;
      setPin(theme, slot, src);
      setPins((n) => n + 1);
    },
    [theme]
  );
  const sounds = useMemo(() => (theme ? createSounds(theme) : null), [theme]);
  const mutedRef = useRef(muted);
  mutedRef.current = muted;
  const play = useCallback(
    (name: Sound) => {
      if (!mutedRef.current) sounds?.(name);
    },
    [sounds]
  );

  // The loop under everything. Browsers refuse audio before the first key or
  // click, so it waits for one; it also stops when the tab is hidden, because
  // music from a tab you cannot see is a nuisance.
  useEffect(() => {
    if (!theme || !track || muted) return;
    const audio = new Audio(assetUrl(theme, track.src));
    audio.loop = true;
    audio.volume = track.volume ?? theme.musicVolume ?? 0.12;
    const start = () => {
      if (!document.hidden) audio.play().catch(() => {});
    };
    const visibility = () => (document.hidden ? audio.pause() : start());
    start();
    document.addEventListener('keydown', start);
    document.addEventListener('mousedown', start);
    document.addEventListener('visibilitychange', visibility);
    return () => {
      audio.pause();
      document.removeEventListener('keydown', start);
      document.removeEventListener('mousedown', start);
      document.removeEventListener('visibilitychange', visibility);
    };
  }, [theme, track, muted]);

  useLayoutEffect(() => {
    document.body.dataset.backdrop = backdrop && scene ? 'on' : 'off';
  }, [backdrop, scene]);

  const toggleBackdrop = useCallback(() => {
    setBackdrop((on) => {
      localStorage.setItem('backdrop', on ? 'off' : 'on');
      return !on;
    });
  }, []);

  const [pinned, setPinned] = useState(() => localStorage.getItem('pinnedTheme'));

  const cycle = useCallback(() => {
    // Asking for another one is asking for chance again, so it drops the pin.
    localStorage.removeItem('pinnedTheme');
    setPinned(null);
    setTheme((now) =>
      themes.length ? themes.filter((t) => t.id !== now?.id)[Math.floor(Math.random() * Math.max(1, themes.length - 1))] ?? now : now
    );
  }, [themes]);

  /** Choose a theme and keep it across reloads, or pass null to go back to chance. */
  const choose = useCallback(
    (id: string | null) => {
      if (id) localStorage.setItem('pinnedTheme', id);
      else localStorage.removeItem('pinnedTheme');
      setPinned(id);
      const next = themes.find((t) => t.id === id);
      if (next) setTheme(next);
    },
    [themes]
  );

  const toggleMute = useCallback(() => {
    setMuted((m) => {
      localStorage.setItem('muted', m ? '0' : '1');
      return !m;
    });
  }, []);

  return {
    theme,
    themes,
    brokenPacks: broken,
    pinned,
    choose,
    cycle,
    play,
    muted,
    toggleMute,
    backdrop,
    toggleBackdrop,
    scene,
    track,
    pinSlot,
  };
}

function useBoard() {
  const [data, setData] = useState<Board | null>(null);
  const [live, setLive] = useState(false);
  const inFlight = useRef(false);

  const load = useCallback(async () => {
    if (inFlight.current) return;
    inFlight.current = true;
    try {
      setData(await api('/api/board'));
    } finally {
      inFlight.current = false;
    }
  }, []);

  useEffect(() => {
    load();
    const es = new EventSource(`/events?t=${TOKEN}`);
    es.addEventListener('open', () => setLive(true));
    es.addEventListener('error', () => setLive(false));
    es.addEventListener('invalidate', () => load());
    es.addEventListener('scan', (e) => {
      // A sweep that changes nothing writes no files, so no invalidate follows.
      // Without this the header would keep showing the previous sweep's age.
      const scan = JSON.parse((e as MessageEvent).data) as Scan;
      setData((d) => (d ? { ...d, scan } : d));
      if (!scan?.running) load();
    });
    return () => es.close();
  }, [load]);

  return { data, live, load };
}

/** Ids whose rendered content just changed, so the card can say so. */
function useFlash(data: Board | null) {
  const seen = useRef(new Map<string, string>());
  const [flash, setFlash] = useState<Set<string>>(new Set());

  useEffect(() => {
    if (!data) return;
    const next = new Map<string, string>();
    const changed = new Set<string>();
    for (const lane of COLUMNS) {
      for (const t of data.groups[lane] ?? []) {
        const sig = JSON.stringify([t.status, t.reasons, t.request, t.herdr, t.prs, t.issues]);
        next.set(t.id, sig);
        const before = seen.current.get(t.id);
        if (before !== undefined && before !== sig) changed.add(t.id);
      }
    }
    seen.current = next;
    if (!changed.size) return;
    setFlash(changed);
    const timer = setTimeout(() => setFlash(new Set()), 1100);
    return () => clearTimeout(timer);
  }, [data]);

  return flash;
}

// ---------------------------------------------------------------------------
// pieces
// ---------------------------------------------------------------------------

function RefRow({ r, lane }: { r: Ref; lane: Lane }) {
  const kind = r.provider === 'linear' ? 'linear' : r.kind;
  const label = r.provider === 'linear' ? 'linear' : r.kind === 'pr' ? 'pr' : 'issue';
  const [txt, cls] = r.kind === 'pr' ? prState(r) : [r.state ?? '', 'dim'];
  const ci = r.kind === 'pr' ? ciBadge(r) : null;
  return (
    <a
      className="ref"
      // No link is better than one that reopens the board.
      {...(r.url ? { href: r.url, target: '_blank', rel: 'noreferrer' } : {})}
      title={r.title ?? ''}
    >
      <span className={`k ${kind}`}>{label}</span>
      <span className="id">{r.label}</span>
      {r.theirs && r.author ? <span className="by">@{r.author}</span> : null}
      {lane !== 'todo' ? (
        <span className="rt">{r.unresolved ? 'not in the last scan' : r.title ?? ''}</span>
      ) : (
        <span className="rt" />
      )}
      {ci ? <span className={`cib ${ci[1]}`}>{ci[0]}</span> : null}
      <span className={`st ${cls}`}>{txt}</span>
    </a>
  );
}

const PIP_GLYPH: Record<string, string> = {
  working: '\u25b6',
  blocked: '\u25a0',
  idle: '\u2016',
  gone: '\u2205',
};

function AgentPip({ h }: { h: Herdr }) {
  const state = h.status ?? 'gone';
  const what = h.action ? `${h.action} agent` : 'agent';
  const since = h.startedAt ? `, up ${rel(h.startedAt)}` : '';
  const label =
    state === 'blocked'
      ? `${what} is blocked${since}`
      : state === 'working'
        ? `${what} is working${since}`
        : state === 'idle'
          ? `${what} went quiet — look at it, herdr cannot tell done from asking`
          : `${what}'s pane is gone`;
  return (
    <span className={`pip ${state}`} title={label}>
      <b>{PIP_GLYPH[state] ?? '\u2205'}</b>
      {state}
    </span>
  );
}

type CardProps = {
  t: Task;
  lane: Lane;
  selected: boolean;
  reticle: boolean;
  /** Stacks are only indented in the order that keeps them together. */
  nested: boolean;
  flash: boolean;
  canSpawn: boolean;
  /** The action whose agent tab is being opened right now, if any. */
  busy: string | null;
  onSelect(): void;
  onRequest(action: string | null): void;
  onSpawn(action: string): void;
  onFocus(): void;
  onJump(id: string): void;
  onMenu(x: number, y: number): void;
  /** Ask to mark one of the task's own draft PRs ready for review. */
  onReady(pr: Ref): void;
};

function Card(props: CardProps) {
  const { t, lane, selected, flash, canSpawn, busy } = props;
  const node = useRef<HTMLElement>(null);
  const [clock, stale] = clockOf(t, lane);

  useLayoutEffect(() => {
    if (selected) node.current?.scrollIntoView({ block: 'nearest' });
  }, [selected]);

  const label = (act: string, idle: string) => (t.request?.action === act ? 'cancel' : idle);
  const live = Boolean(t.herdr?.status);
  const depth = props.nested ? Math.min(t.stack?.depth ?? 0, 4) : 0;
  const workable = (lane === 'todo' || lane === 'mine') && !live;

  return (
    <article
      ref={node}
      className={`card${selected ? ' sel' : ''}${flash ? ' flash' : ''}${t.stack?.on.length ? ' stacked' : ''}`}
      data-id={t.id}
      style={depth ? { marginLeft: depth * 14 } : undefined}
      onClick={(e) => {
        if ((e.target as HTMLElement).closest('a, select, button')) return;
        props.onSelect();
      }}
      onContextMenu={(e) => {
        e.preventDefault();
        props.onSelect();
        props.onMenu(e.clientX, e.clientY);
      }}
    >
      {selected && props.reticle ? <Reticle /> : null}
      <div className="ctop">
        <h3 className="title">{t.title}</h3>
        {clock ? <span className={`age${stale ? ' stale' : ''}`}>{clock}</span> : null}
      </div>

      {t.priority || t.projects.length || t.labels.length ? (
        <div className="tags">
          {t.priority ? (
            <span className={`tag pri p${t.priority.rank}`} title={`priority: ${t.priority.name}`}>
              {PRIORITY_GLYPH[t.priority.rank]} {t.priority.name}
            </span>
          ) : null}
          {t.projects.map((p) => (
            <span key={p} className="tag proj" title={`Linear project: ${p}`}>
              {'\u25a3'} {p}
            </span>
          ))}
          {t.labels.slice(0, 3).map((l) => (
            <span key={l} className="tag" title={l}>
              {l.replace(/^(scope|type):\s*/, '')}
            </span>
          ))}
          {t.labels.length > 3 ? (
            <span className="tag more" title={t.labels.slice(3).join('\n')}>
              +{t.labels.length - 3}
            </span>
          ) : null}
        </div>
      ) : null}

      {t.reasons.length ? (
        <ul className="reasons">
          {t.reasons.map((r) => (
            <li key={r}>{shorten(r, t)}</li>
          ))}
        </ul>
      ) : null}

      {t.stack ? (
        <div className="stackrow">
          {t.stack.on.map((p) => (
            <button key={p.id} className="stackchip on" onClick={() => props.onJump(p.id)} title={`sits on: ${p.title}`}>
              {'\u2193'} on #{p.label.split('#')[1]}
            </button>
          ))}
          {t.stack.under.map((c) => (
            <button key={c.id} className="stackchip" onClick={() => props.onJump(c.id)} title={`on top of this: ${c.title}`}>
              {'\u2191'} #{c.label.split('#')[1]}
            </button>
          ))}
        </div>
      ) : null}

      <div className="refs">
        {[...t.issues, ...t.prs].map((r) => (
          <RefRow key={r.ref} r={r} lane={lane} />
        ))}
      </div>

      <div className="foot">
        {t.status === 'needs-input' || t.status === 'failed' ? (
          <span className="chip">{t.status === 'failed' ? '\u2715 agent failed' : '? agent is asking'}</span>
        ) : null}
        {lane === 'todo' && t.confidence ? <span className="chip">{t.confidence}</span> : null}
        {t.branch ? <span className="chip">{t.branch}</span> : null}
        {t.request ? <span className="chip queued">queued: {t.request.action}</span> : null}
        {t.herdr ? <AgentPip h={t.herdr} /> : null}
        {t.sessionUrl ? (
          <a className="chip" href={t.sessionUrl} target="_blank" rel="noreferrer">
            session
          </a>
        ) : null}

        <span className="act">
          {t.herdr?.status ? (
            <button className="gold" onClick={props.onFocus} title="bring its herdr tab to front">
              focus
            </button>
          ) : null}
          {t.prs
            .filter((r) => r.state === 'draft' && !r.theirs)
            .slice(0, 1)
            .map((r) => (
              <button
                key={r.ref}
                onClick={() => props.onReady(r)}
                title={`mark ${r.label} ready for review on GitHub — asks first`}
              >
                mark ready
              </button>
            ))}
          {t.herdr && !t.herdr.status && canSpawn ? (
            <button
              disabled={Boolean(busy)}
              className="gold"
              onClick={() => props.onSpawn(t.herdr?.action ?? 'work')}
              title="its tab is gone — open a new one and pick the task back up"
            >
              restart
            </button>
          ) : null}
          {needsRebase(t) && !live && t.status !== 'running' ? (
            <button
              disabled={Boolean(busy)}
              className={busy === 'rebase' ? 'starting' : ''}
              onClick={() =>
                canSpawn
                  ? props.onSpawn('rebase')
                  : props.onRequest(t.request?.action === 'rebase' ? null : 'rebase')
              }
              title={canSpawn ? 'open a herdr tab and rebase it' : 'queue a rebase for the drainer'}
            >
              {busy === 'rebase' ? <i className="spinner" /> : null}
              {busy === 'rebase' ? 'starting' : canSpawn ? 'rebase' : label('rebase', 'rebase')}
            </button>
          ) : null}
          {workable ? (
            <button
              disabled={Boolean(busy)}
              className={busy === 'work' ? 'starting' : ''}
              onClick={() =>
                canSpawn
                  ? props.onSpawn('work')
                  : props.onRequest(t.request?.action === 'work' ? null : 'work')
              }
              title={canSpawn ? 'open a herdr tab for this' : 'queue this for an agent'}
            >
              {busy === 'work' ? <i className="spinner" /> : null}
              {busy === 'work'
                ? 'starting'
                : canSpawn
                  ? JOB_LABEL[t.job]
                  : label('work', JOB_LABEL[t.job])}
            </button>
          ) : null}
        </span>
      </div>
    </article>
  );
}

type MenuItem = { label: string; hint?: string; run(): void } | 'sep';

/**
 * The board's own right-click menu.
 *
 * It owns the keyboard while it is open, so arrowing through it does not also
 * move the card selection underneath. It is placed after measuring, because a
 * menu opened near the bottom or the right edge has to grow the other way.
 */
function ContextMenu({
  x,
  y,
  title,
  items,
  play,
  onClose,
}: {
  x: number;
  y: number;
  title: string;
  items: MenuItem[];
  play(name: Sound): void;
  onClose(): void;
}) {
  const node = useRef<HTMLDivElement>(null);
  const rows = items.filter((i): i is Exclude<MenuItem, 'sep'> => i !== 'sep');
  const [at, setAt] = useState(0);
  const [pos, setPos] = useState({ left: x, top: y });

  useLayoutEffect(() => {
    const box = node.current?.getBoundingClientRect();
    if (!box) return;
    setPos({
      left: Math.max(6, Math.min(x, window.innerWidth - box.width - 6)),
      top: Math.max(6, Math.min(y, window.innerHeight - box.height - 6)),
    });
  }, [x, y]);

  const choose = useCallback(
    (item: Exclude<MenuItem, 'sep'>) => {
      onClose();
      item.run();
    },
    [onClose]
  );

  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      e.stopPropagation();
      e.preventDefault();
      if (e.key === 'Escape') return onClose();
      if (e.key === 'ArrowDown' || e.key === 'j') {
        setAt((i) => (i + 1) % rows.length);
        play('hover');
      } else if (e.key === 'ArrowUp' || e.key === 'k') {
        setAt((i) => (i - 1 + rows.length) % rows.length);
        play('hover');
      } else if (e.key === 'Enter' || e.key === ' ') {
        choose(rows[at]);
      }
    };
    const away = (e: MouseEvent) => {
      if (!node.current?.contains(e.target as Node)) onClose();
    };
    // Capture, so the menu sees a key before the board's own handler does.
    document.addEventListener('keydown', key, true);
    document.addEventListener('mousedown', away, true);
    window.addEventListener('blur', onClose);
    window.addEventListener('resize', onClose);
    return () => {
      document.removeEventListener('keydown', key, true);
      document.removeEventListener('mousedown', away, true);
      window.removeEventListener('blur', onClose);
      window.removeEventListener('resize', onClose);
    };
  }, [rows, at, choose, onClose, play]);

  let row = -1;
  return (
    <div ref={node} className="menu" style={pos} role="menu" onContextMenu={(e) => e.preventDefault()}>
      <div className="mtitle">{title}</div>
      {items.map((item, i) => {
        if (item === 'sep') return <div key={`s${i}`} className="msep" />;
        row++;
        const mine = row;
        return (
          <div
            key={item.label}
            role="menuitem"
            className={`mitem${mine === at ? ' on' : ''}`}
            onMouseEnter={() => {
              if (mine !== at) play('hover');
              setAt(mine);
            }}
            onMouseDown={(e) => {
              e.preventDefault();
              play('press');
              choose(item);
            }}
          >
            <span>{item.label}</span>
            {item.hint ? <kbd>{item.hint}</kbd> : null}
          </div>
        );
      })}
    </div>
  );
}

/** A draft as text, with each link's url kept beside its text. */
function plainOf(root: HTMLElement) {
  return [...root.childNodes]
    .map((node) => {
      const wrap = document.createElement('div');
      wrap.append(node.cloneNode(true));
      for (const a of wrap.querySelectorAll('a')) a.replaceWith(`${a.textContent} (${a.href})`);
      return wrap.textContent ?? '';
    })
    .join('\n');
}

/**
 * A Slack message for the PRs in review, editable before it is copied.
 *
 * The box is contenteditable and holds real anchors, so a copy, by the button
 * or by hand, pastes into Slack as links. It is left uncontrolled: React only
 * fills it on open and on `reset`, so a refetch never throws away an edit.
 * Like the menu, it owns the keyboard while open.
 */
function SlackComposer({
  prs,
  play,
  say,
  onClose,
}: {
  prs: ReviewPr[];
  play(name: Sound): void;
  say(msg: string): void;
  onClose(): void;
}) {
  const box = useRef<HTMLDivElement>(null);

  const reset = useCallback(() => {
    if (box.current) box.current.innerHTML = reviewHtml(prs);
  }, [prs]);

  const copy = useCallback(async () => {
    const root = box.current;
    if (!root) return;
    const plain = plainOf(root);
    try {
      await navigator.clipboard.write([
        new ClipboardItem({
          'text/html': new Blob([root.innerHTML], { type: 'text/html' }),
          'text/plain': new Blob([plain], { type: 'text/plain' }),
        }),
      ]);
    } catch {
      await navigator.clipboard.writeText(plain);
    }
    play('act');
    say('copied the Slack message');
  }, [play, say]);

  const link = useCallback(() => {
    const url = window.prompt('link to');
    box.current?.focus();
    if (url) document.execCommand('createLink', false, url);
  }, []);

  // Once, on open. A later `prs` must not clobber an edit.
  useLayoutEffect(() => {
    reset();
    box.current?.focus();
  }, []);

  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      e.stopPropagation();
      const mod = e.metaKey || e.ctrlKey;
      if (e.key === 'Escape') {
        e.preventDefault();
        onClose();
      } else if (e.key === 'Enter' && mod) {
        e.preventDefault();
        copy();
      } else if (e.key === 'k' && mod) {
        e.preventDefault();
        link();
      }
    };
    // Capture, so the board's own handler never sees a key typed here.
    document.addEventListener('keydown', key, true);
    return () => document.removeEventListener('keydown', key, true);
  }, [copy, link, onClose]);

  return (
    <div className="help" onMouseDown={onClose}>
      <div className="box slack" onMouseDown={(e) => e.stopPropagation()}>
        <h3 className="n64">ask for review</h3>
        <p className="blurb">
          {prs.length} PR{prs.length === 1 ? '' : 's'} in review. Edit freely; the links paste into
          Slack as links. Cmd+K links the selection, cmd+click opens a link.
        </p>
        <div
          ref={box}
          className="draft"
          contentEditable
          suppressContentEditableWarning
          spellCheck
          onClick={(e) => {
            const a = (e.target as HTMLElement).closest('a');
            if (a && (e.metaKey || e.ctrlKey)) window.open(a.href, '_blank', 'noreferrer');
          }}
        />
        <div className="sbar">
          <button onClick={reset} title="rebuild the draft from the board">
            reset
          </button>
          <button onClick={link} title="link the selected text — cmd+k">
            link
          </button>
          <span className="grow" />
          <button onClick={onClose}>close</button>
          <button className="gold" onClick={copy} title="copy — cmd+enter">
            copy
          </button>
        </div>
      </div>
    </div>
  );
}

function Column({
  lane,
  tasks,
  focused,
  theme,
  onEnter,
  children,
}: {
  lane: Lane;
  tasks: Task[];
  focused: boolean;
  theme: Theme;
  onEnter(lane: Lane): void;
  children: React.ReactNode;
}) {
  const motion = theme.motion?.[lane];
  return (
    <section
      className={`col${focused ? ' focused' : ''}`}
      data-lane={lane}
      // mouseenter does not fire for moves between a column's own children,
      // so this plays once per arrival and not on every card crossed.
      onMouseEnter={() => onEnter(lane)}
    >
      <div className="chead">
        <ThemeIcon theme={theme} slot={lane} size={30} className={motion ? `motion-${motion}` : ''} />
        <div className="ctitle">
          <h2 className="n64">{theme.headings?.[lane] ?? HEADING[lane]}</h2>
          <span className="hint">{theme.hints[lane] ?? 'approved, green and mergeable'}</span>
        </div>
        <span className="rupee">{tasks.length}</span>
      </div>
      <div className="stack">
        {tasks.length ? children : <p className="empty">{EMPTY[lane]}</p>}
      </div>
    </section>
  );
}

function ScanState({ scan }: { scan: Scan }) {
  if (!scan) return <span className="scanstate" />;
  if (scan.running) return <span className="scanstate busy">collecting…</span>;
  if (scan.error) {
    return (
      <span className="scanstate err" title={scan.error}>
        scan failed
      </span>
    );
  }
  if (scan.at) {
    return (
      <span className="scanstate" title={scan.linear ?? scan.summary ?? ''}>
        scanned {rel(scan.at)}
        {scan.linear ? <b className="nolinear"> {'\u26a0'} no Linear</b> : null}
      </span>
    );
  }
  return <span className="scanstate">not scanned</span>;
}

const KEYS: [string, string][] = [
  ['j k', 'move down / up the column'],
  ['h l', 'move between columns'],
  ['1 – 6', 'jump to a column'],
  ['enter', 'open the PR, or the issue if there is none'],
  ['w', 'work it — opens a herdr tab, or queues it'],
  ['b', 'rebase it'],
  ['f', 'focus its herdr tab'],
  ['c', 'copy the task id'],
  ['right-click', 'a card\'s menu: open, refetch, work, rebase, mark'],
  ['/', 'filter; esc clears'],
  ['g', 'scan GitHub and Linear now'],
  ['r', 'reload from disk'],
  ['d', 'show what is done'],
  ['t', 'another game'],
  ['m', 'sound and music on / off'],
  ['v', 'backdrop on / off'],
  ['o', 'order: smart, last update, last commit'],
  ['s', 'draft a Slack message asking for review'],
  ['?', 'this'],
];

// ---------------------------------------------------------------------------
// app
// ---------------------------------------------------------------------------

function App() {
  const {
    theme,
    themes,
    brokenPacks,
    pinned,
    choose,
    cycle,
    play,
    muted,
    toggleMute,
    backdrop,
    toggleBackdrop,
    scene,
    track,
    pinSlot,
  } = useTheme();
  const [picker, setPicker] = useState(false);
  // Fixed, never themed. Where a column sits is muscle memory.
  const { data, live, load } = useBoard();
  // `ready to merge` appears only when something is in it. An empty column for
  // a state that is usually empty would cost a sixth of the board for nothing.
  const columns: readonly Lane[] = useMemo(
    () => COLUMNS.filter((l) => l !== 'ready' || (data?.groups.ready ?? []).length > 0),
    [data]
  );
  const flash = useFlash(data);

  const [filter, setFilter] = useState('');
  const [lane, setLane] = useState<Lane>(
    () => (localStorage.getItem('lane') as Lane) ?? 'mine'
  );
  const [sel, setSel] = useState<string | null>(null);
  const [drawer, setDrawer] = useState(() => localStorage.getItem('done') === 'open');
  const [help, setHelp] = useState(false);
  const [slack, setSlack] = useState(false);
  const [toast, setToast] = useState('');
  const [offer, setOffer] = useState<{ text: string; label: string; run(): void } | null>(null);
  const [sort, setSort] = useState<Sort>(() => {
    const saved = localStorage.getItem('sort') as Sort;
    return SORTS.includes(saved) ? saved : 'smart';
  });
  const cycleSort = useCallback(() => {
    setSort((now) => {
      const next = SORTS[(SORTS.indexOf(now) + 1) % SORTS.length];
      localStorage.setItem('sort', next);
      return next;
    });
  }, []);
  const [menu, setMenu] = useState<{ x: number; y: number; id: string } | null>(null);
  const filterRef = useRef<HTMLInputElement>(null);

  const say = useCallback((msg: string) => {
    setToast(msg);
    setTimeout(() => setToast((t) => (t === msg ? '' : t)), 1800);
  }, []);

  const shown = useMemo(() => {
    const q = filter.trim().toLowerCase();
    const out = {} as Record<Lane, Task[]>;
    for (const l of COLUMNS) {
      const rows = data?.groups[l] ?? [];
      const kept = q ? rows.filter((t) => haystack(t).includes(q)) : rows;
      // A task with no date for the chosen key sorts last, in its smart order.
      out[l] =
        sort === 'smart' ? kept : [...kept].sort((a, b) => sortKey[sort](b) - sortKey[sort](a));
    }
    return out;
  }, [data, filter, sort]);

  const selected = useMemo(
    () => COLUMNS.flatMap((l) => shown[l]).find((t) => t.id === sel) ?? null,
    [shown, sel]
  );

  const canSpawn = Boolean(data?.herdr?.available);

  /** Your open, non-draft PRs in review, in the column's order and filter. */
  const reviewPrs = useMemo(() => {
    const seen = new Set<string>();
    const out: ReviewPr[] = [];
    for (const t of shown.review) {
      for (const r of t.prs) {
        if (r.state !== 'open' || r.theirs || !r.url || seen.has(r.url)) continue;
        seen.add(r.url);
        out.push({ label: r.label, title: r.title ?? t.title, url: r.url });
      }
    }
    return out;
  }, [shown]);

  /** Select a card wherever it is, which is how a stack is walked. */
  const jump = useCallback(
    (id: string) => {
      const home = COLUMNS.find((l) => shown[l].some((t) => t.id === id));
      if (!home) return say('that task is filtered out or done');
      setLane(home);
      setSel(id);
      play('lane');
    },
    [shown, say, play]
  );

  const act = useCallback(
    async (path: string, body: unknown, ok: string) => {
      const r = await post(path, body);
      if (r.error) {
        play('error');
        return say(r.error);
      }
      play('act');
      say(ok);
      load();
    },
    [load, say, play]
  );

  /**
   * Jump to a task's agent, and when its tab turns out to be gone, offer to
   * start a new one. A dead tab is the usual reason focus fails, and "restart"
   * is what you were about to do next anyway.
   */
  const focusAgent = useCallback(
    async (t: Task) => {
      const r = await post('/api/focus', { id: t.id });
      if (!r.error) {
        play('act');
        return say('focused its tab');
      }
      play('error');
      if (!canSpawn) return say(r.error);
      const action = t.herdr?.action ?? 'work';
      setOffer({
        text: 'its tab is gone',
        label: 'restart it',
        run: () => spawn(t.id, action, `restarted ${t.id}`),
      });
      load();
    },
    [act, canSpawn, load, play, say]
  );

  /**
   * Marking a PR ready notifies its reviewers, so the button only asks. The
   * request goes out when the question is answered.
   */
  const askReady = useCallback(
    (t: Task, pr: Ref) => {
      play('press');
      setOffer({
        text: `mark ${pr.label} ready for review? its reviewers are notified`,
        label: 'mark ready',
        run: () => act('/api/ready', { id: t.id, pr: pr.label }, `${pr.label} is ready for review`),
      });
    },
    [act, play]
  );

  // An offer left unanswered goes away on its own.
  useEffect(() => {
    if (!offer) return;
    const timer = setTimeout(() => setOffer(null), 9000);
    return () => clearTimeout(timer);
  }, [offer]);

  /**
   * Open an agent tab for a task, and say so while it is happening.
   *
   * Starting an agent takes several seconds: a tab, then Claude, then the
   * prompt. Without a visible state the button looks like it did nothing and
   * gets pressed again, which starts a second agent on the same task.
   */
  const [starting, setStarting] = useState<Record<string, string>>({});
  const spawn = useCallback(
    async (id: string, action: string, ok: string) => {
      if (starting[id]) return;
      setStarting((s) => ({ ...s, [id]: action }));
      try {
        await act('/api/spawn', { id, action }, ok);
      } finally {
        setStarting((s) => {
          const { [id]: _done, ...rest } = s;
          return rest;
        });
      }
    },
    [act, starting]
  );

  const doScan = useCallback(async () => {
    const r = await api('/api/scan', { method: 'POST' });
    if (r.error) say(`scan failed: ${r.error}`);
    else if (r.skipped) say('a scan is already running');
    load();
  }, [load, say]);

  const moveSel = useCallback(
    (delta: number) => {
      const list = shown[lane];
      if (!list.length) return;
      const at = list.findIndex((t) => t.id === sel);
      const next = at < 0 ? (delta > 0 ? 0 : list.length - 1) : at + delta;
      setSel(list[Math.max(0, Math.min(list.length - 1, next))].id);
      play('move');
    },
    [shown, lane, sel, play]
  );

  const moveLane = useCallback(
    (to: Lane | number) => {
      const at = columns.indexOf(lane);
      const idx = Math.max(0, shown[lane].findIndex((t) => t.id === sel));
      const next =
        typeof to === 'number'
          ? columns[Math.max(0, Math.min(columns.length - 1, at + to))]
          : to;
      if (next !== lane) play('lane');
      setLane(next);
      localStorage.setItem('lane', next);
      const list = shown[next];
      setSel(list.length ? list[Math.min(idx, list.length - 1)].id : null);
    },
    [lane, shown, sel, columns, play]
  );

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.metaKey || e.ctrlKey || e.altKey) return;
      const target = e.target as HTMLElement;
      const typing = /input|select|textarea/i.test(target.tagName);
      if (e.key === 'Escape') {
        setHelp(false);
        setPicker(false);
        if (typing) {
          setFilter('');
          filterRef.current?.blur();
        }
        return;
      }
      if (typing) return;
      if (e.key === '/') {
        e.preventDefault();
        filterRef.current?.focus();
        return;
      }
      const column = columns[Number(e.key) - 1];
      if (column) {
        e.preventDefault();
        moveLane(column);
        return;
      }
      const t = selected;
      const actions: Record<string, () => void> = {
        j: () => moveSel(1),
        k: () => moveSel(-1),
        ArrowDown: () => moveSel(1),
        ArrowUp: () => moveSel(-1),
        h: () => moveLane(-1),
        l: () => moveLane(1),
        ArrowLeft: () => moveLane(-1),
        ArrowRight: () => moveLane(1),
        Enter: () => {
          const first = t && [...t.prs, ...t.issues].find((r) => r.url);
          if (first) window.open(first.url!, '_blank', 'noreferrer');
        },
        w: () => {
          if (!t) return;
          if (canSpawn) spawn(t.id, 'work', `opened a tab for ${t.id}`);
          else act('/api/request', { id: t.id, action: t.request?.action === 'work' ? null : 'work' }, `queued ${t.id}`);
        },
        b: () => {
          if (!t) return;
          if (canSpawn) spawn(t.id, 'rebase', `rebasing ${t.id}`);
          else act('/api/request', { id: t.id, action: t.request?.action === 'rebase' ? null : 'rebase' }, `queued ${t.id}`);
        },
        f: () => t?.herdr && focusAgent(t),
        c: () => {
          if (!t) return;
          navigator.clipboard.writeText(t.id);
          say(`copied ${t.id}`);
        },
        r: () => load(),
        g: () => doScan(),
        d: () =>
          setDrawer((open) => {
            localStorage.setItem('done', open ? 'shut' : 'open');
            return !open;
          }),
        t: () => cycle(),
        m: () => toggleMute(),
        v: () => toggleBackdrop(),
        o: () => cycleSort(),
        s: () => reviewPrs.length && setSlack(true),
        '?': () => setHelp((h) => !h),
      };
      if (actions[e.key]) {
        e.preventDefault();
        actions[e.key]();
      }
    };
    document.addEventListener('keydown', onKey);
    return () => document.removeEventListener('keydown', onKey);
  }, [selected, moveSel, moveLane, focusAgent, spawn, act, canSpawn, columns, cycle, toggleMute, toggleBackdrop, cycleSort, doScan, load, say, reviewPrs]);

  // Ages are relative, so they go stale without any refetch.
  const [, tick] = useState(0);
  useEffect(() => {
    const id = setInterval(() => tick((n) => n + 1), 60000);
    return () => clearInterval(id);
  }, []);

  const blocked = useMemo(
    () => COLUMNS.flatMap((l) => shown[l]).filter((t) => t.herdr?.status === 'blocked'),
    [shown]
  );

  const staleRefs = useMemo(() => {
    const set = new Set<string>();
    for (const l of COLUMNS) {
      for (const t of shown[l]) for (const r of t.prs) if (isStale(r) && !r.theirs) set.add(r.label);
    }
    return [...set];
  }, [shown]);

  // The cursor crossing onto a button, and a button going down. Delegated, so
  // buttons on cards that mount later are covered without wiring each one.
  useEffect(() => {
    let last = 0;
    const button = (e: Event) => {
      const hit = (e.target as HTMLElement).closest?.('button') as HTMLButtonElement | null;
      // A button that makes its own sound opts out of the generic tick.
      return hit && !hit.disabled && hit.dataset.sound !== 'own' ? hit : null;
    };
    const over = (e: MouseEvent) => {
      const hit = button(e);
      // Moving between a button's own children is not arriving on it.
      if (!hit || (e.relatedTarget && hit.contains(e.relatedTarget as Node))) return;
      const now = performance.now();
      // Sweeping across a row of buttons should tick, not machine-gun.
      if (now - last < 70) return;
      last = now;
      play('hover');
    };
    const down = (e: MouseEvent) => {
      if (button(e)) play('press');
    };
    document.addEventListener('mouseover', over);
    document.addEventListener('mousedown', down);
    return () => {
      document.removeEventListener('mouseover', over);
      document.removeEventListener('mousedown', down);
    };
  }, [play]);

  // A sweep finishing and an agent stopping are the two things worth hearing
  // about when the board is in another window.
  const scannedAt = data?.scan?.at ?? null;
  const lastScan = useRef<string | null>(null);
  useEffect(() => {
    if (lastScan.current && scannedAt && scannedAt !== lastScan.current) play('scan');
    lastScan.current = scannedAt;
  }, [scannedAt, play]);

  const lastBlocked = useRef(0);
  useEffect(() => {
    if (blocked.length > lastBlocked.current) play('alert');
    lastBlocked.current = blocked.length;
  }, [blocked.length, play]);

  // Sweeping the cursor across all five columns should not play five sounds on
  // top of each other, so arrivals closer than this are dropped.
  const lastEnter = useRef(0);
  const enterColumn = useCallback(
    (l: Lane) => {
      const now = performance.now();
      if (now - lastEnter.current < 220) return;
      lastEnter.current = now;
      play(`col:${l}`);
    },
    [play]
  );

  const menuTask = menu
    ? (COLUMNS.flatMap((l) => shown[l]).find((t) => t.id === menu.id) ?? null)
    : null;

  /** What can be done to one card, built from the state it is actually in. */
  const menuItems = (t: Task): MenuItem[] => {
    const open = (r: Ref) => () => window.open(r.url!, '_blank', 'noreferrer');
    const short = (r: Ref) => (r.provider === 'linear' ? r.label : `#${r.label.split('#')[1]}`);
    const items: MenuItem[] = [];
    for (const r of t.prs.filter((p) => p.url).slice(0, 3)) {
      items.push({ label: `open PR ${short(r)}`, hint: items.length ? undefined : 'enter', run: open(r) });
    }
    for (const r of t.issues.filter((p) => p.url).slice(0, 3)) {
      items.push({ label: `open ${r.provider === 'linear' ? 'ticket' : 'issue'} ${short(r)}`, run: open(r) });
    }
    for (const r of t.prs.filter((p) => p.state === 'draft' && !p.theirs)) {
      items.push({ label: `mark ${short(r)} ready for review`, run: () => askReady(t, r) });
    }
    items.push('sep');
    items.push({
      label: 'refetch from GitHub',
      run: () => act('/api/refetch', { id: t.id }, `refetched ${t.id}`),
    });
    const live = Boolean(t.herdr?.status);
    if (live) {
      items.push({ label: 'focus its agent', hint: 'f', run: () => focusAgent(t) });
    }
    if (t.herdr && !live && canSpawn) {
      const action = t.herdr.action ?? 'work';
      items.push({
        label: 'restart its agent',
        run: () => spawn(t.id, action, `restarted ${t.id}`),
      });
    }
    if (!live && (t.lane === 'todo' || t.lane === 'mine' || t.lane === 'community')) {
      items.push({
        label: JOB_LABEL[t.job],
        hint: 'w',
        run: () =>
          canSpawn
            ? spawn(t.id, 'work', `opened a tab for ${t.id}`)
            : act('/api/request', { id: t.id, action: 'work' }, 'queued work'),
      });
    }
    if (!live && needsRebase(t)) {
      items.push({
        label: 'rebase it',
        hint: 'b',
        run: () =>
          canSpawn
            ? spawn(t.id, 'rebase', `rebasing ${t.id}`)
            : act('/api/request', { id: t.id, action: 'rebase' }, 'queued a rebase'),
      });
    }
    if (t.held) {
      items.push({ label: 'take it back', run: () => act('/api/hold', { id: t.id, held: false }, 'released') });
    } else if (t.lane === 'mine' || t.lane === 'review' || t.lane === 'todo') {
      items.push({
        label: 'waiting on the community',
        run: () => act('/api/hold', { id: t.id, held: true }, 'held until their branch moves'),
      });
    }
    items.push('sep');
    items.push({
      label: 'copy task id',
      hint: 'c',
      run: () => {
        navigator.clipboard.writeText(t.id);
        say(`copied ${t.id}`);
      },
    });
    const link = [...t.prs, ...t.issues].find((r) => r.url);
    if (link) {
      items.push({
        label: 'copy link',
        run: () => {
          navigator.clipboard.writeText(link.url!);
          say('copied the link');
        },
      });
    }
    items.push('sep');
    for (const status of ['done', 'dismissed', 'triaged']) {
      if (status !== t.status) {
        items.push({
          label: `mark ${status}`,
          run: () => act('/api/status', { id: t.id, status }, `${t.id} \u2192 ${status}`),
        });
      }
    }
    return items;
  };

  if (!data || !theme) {
    return (
      <div className="boot">
        {theme ? <ThemeIcon theme={theme} slot="logo" size={40} className="motion-spin" /> : null}
      </div>
    );
  }

  const broken = data.groups.broken ?? [];
  const done = data.groups.done ?? [];

  return (
    <>
      {backdrop && scene ? <BackdropLayer theme={theme} backdrop={scene} /> : null}
      <header>
        <ThemeIcon theme={theme} slot="logo" size={18} className="logo" />
        <h1 className="n64">work</h1>
        <span className={`dot${live ? ' live' : ''}`} title="live connection to the store" />

        <span className="tally">
          {columns.map((l) => {
            return (
              <button
                key={l}
                className={`count ${l}`}
                data-sound="own"
                onMouseEnter={() => play(`col:${l}`)}
                onClick={() => moveLane(l)}
                title={theme.headings?.[l] ?? HEADING[l]}
              >
                <ThemeIcon theme={theme} slot={l} size={15} />
                <b>{shown[l].length}</b>
              </button>
            );
          })}
        </span>

        <span className="grow" />

        {blocked.length ? (
          <button
            className="blocked"
            title={`focus ${blocked[0].title}`}
            onClick={() => {
              setLane(blocked[0].lane as Lane);
              setSel(blocked[0].id);
              act('/api/focus', { id: blocked[0].id }, 'focused its tab');
            }}
          >
            <i />
            {blocked.length} blocked
          </button>
        ) : null}

        {staleRefs.length ? (
          <button
            className="warn"
            title={`copy  /rebase-conflicting-prs ${staleRefs.join(' ')}`}
            onClick={() => {
              navigator.clipboard.writeText(`/rebase-conflicting-prs ${staleRefs.join(' ')}`);
              say('copied the rebase command');
            }}
          >
            rebase {staleRefs.length}
          </button>
        ) : null}

        {reviewPrs.length ? (
          <button onClick={() => setSlack(true)} title="draft a Slack message for the PRs in review — press s">
            ask for review {reviewPrs.length}
          </button>
        ) : null}

        <input
          ref={filterRef}
          type="search"
          placeholder="filter  /"
          value={filter}
          autoComplete="off"
          spellCheck={false}
          onChange={(e) => setFilter(e.target.value)}
        />
        <button onClick={cycleSort} title="how columns are ordered — press o">
          {SORT_LABEL[sort]}
        </button>
        <ScanState scan={data.scan} />
        <button className="gold" onClick={doScan} disabled={data.scan?.running}>
          <ThemeIcon theme={theme} slot="scan" size={14} />
          scan
        </button>
        <button onClick={() => setHelp((h) => !h)}>?</button>
      </header>

      {broken.length ? (
        <div className="broken">
          {broken.length} record(s) will not parse — fix by hand:{' '}
          {broken.map((t) => t.file).join('  ')}
        </div>
      ) : null}

      <div className="cols" style={{ ['--n' as string]: columns.length }}>
        {columns.map((l) => (
          <Column
            key={l}
            lane={l}
            tasks={shown[l]}
            focused={l === lane}
            theme={theme}
            onEnter={enterColumn}
          >
            {shown[l].map((t) => (
              <Card
                key={t.id}
                t={t}
                lane={l}
                selected={t.id === sel}
                reticle={(theme.layout?.selection ?? 'reticle') === 'reticle'}
                nested={sort === 'smart'}
                flash={flash.has(t.id)}
                canSpawn={canSpawn}
                busy={starting[t.id] ?? null}
                onSelect={() => {
                  setLane(l);
                  localStorage.setItem('lane', l);
                  setSel(t.id);
                }}
                onRequest={(action) =>
                  act('/api/request', { id: t.id, action }, action ? `queued ${action}` : 'cleared')
                }
                onSpawn={(action) =>
                  spawn(t.id, action, `opened a tab for ${t.id}`)
                }
                onFocus={() => focusAgent(t)}
                onJump={jump}
                onReady={(pr) => askReady(t, pr)}
                onMenu={(x, y) => {
                  play('press');
                  setMenu({ x, y, id: t.id });
                }}
              />
            ))}
          </Column>
        ))}
      </div>

      <footer className={drawer ? 'open' : ''}>
        <div
          className="dbar"
          onClick={() =>
            setDrawer((open) => {
              localStorage.setItem('done', open ? 'shut' : 'open');
              return !open;
            })
          }
        >
          <ThemeIcon theme={theme} slot="done" size={15} />
          <span>done {done.length}</span>
          <span className="caret">{drawer ? '▾' : '▸'}</span>
          <span className="grow" />
          <button
            className="themename"
            data-sound="own"
            onClick={(e) => {
              e.stopPropagation();
              play('press');
              setPicker(true);
            }}
            title="choose a theme"
          >
            <ThemeIcon theme={theme} slot="logo" size={14} />
            {theme.name}
            {pinned ? '' : ' \u00b7 random'}
          </button>
        </div>
        {drawer ? (
          <div className="donelist">
            {done.slice(0, 60).map((t) => (
              <div className="drow" key={t.id}>
                <span className="chip">{t.status}</span>
                <span className="dt">{t.title}</span>
                <span className="age">{rel(t.updated)}</span>
              </div>
            ))}
          </div>
        ) : null}
      </footer>

      {menuTask ? (
        <ContextMenu
          x={menu!.x}
          y={menu!.y}
          title={menuTask.title}
          items={menuItems(menuTask)}
          play={play}
          onClose={() => setMenu(null)}
        />
      ) : null}

      {slack ? (
        <SlackComposer prs={reviewPrs} play={play} say={say} onClose={() => setSlack(false)} />
      ) : null}

      {offer ? (
        <div className="offer">
          <span>{offer.text}</span>
          <button
            className="gold"
            onClick={() => {
              setOffer(null);
              offer.run();
            }}
          >
            {offer.label}
          </button>
          <button onClick={() => setOffer(null)}>dismiss</button>
        </div>
      ) : null}

      {picker ? (
        <div className="help" onMouseDown={() => setPicker(false)}>
          <div className="box picker" onMouseDown={(e) => e.stopPropagation()}>
            <div className="pside">
              <div className="psec">
                <h3 className="n64">themes</h3>
                {pinned ? (
                  <button className="pclear" onClick={() => choose(null)} title="pick one at random each time">
                    clear
                  </button>
                ) : (
                  <span className="pany">a different one each time</span>
                )}
              </div>
              <div className="plist">
                {themes.map((t) => (
                  <button
                    key={t.id}
                    className={`pitem${pinned === t.id ? ' on' : ''}${t.id === theme.id ? ' now' : ''}`}
                    data-sound="own"
                    onMouseEnter={() => play('hover')}
                    onClick={() => choose(pinned === t.id ? null : t.id)}
                    title={t.blurb}
                  >
                    <ThemeIcon theme={t} slot="logo" size={28} />
                    <span className="pname">{t.name}</span>
                    <span className="pblurb">{t.blurb}</span>
                  </button>
                ))}
              </div>
              {brokenPacks.length ? (
                <div className="pbroken">
                  {brokenPacks.map((p) => (
                    <p key={p.id}>
                      <b>{p.id}</b> could not be loaded: {p.problem}
                      {p.more ? ` (and ${p.more} more)` : ''}
                    </p>
                  ))}
                </div>
              ) : null}
            </div>

            <div className="pmain">
              <div className="phead">
                <ThemeIcon theme={theme} slot="logo" size={34} />
                <div>
                  <h3>{theme.name}</h3>
                  <p>{theme.blurb}</p>
                </div>
              </div>

              <div className="pbody">
                <div className="psec">
                  <h4>backdrop</h4>
                  <button
                    className={`ptoggle${backdrop ? ' on' : ''}`}
                    role="switch"
                    aria-checked={backdrop}
                    onClick={toggleBackdrop}
                    title="show the backdrop behind the board — press v"
                  >
                    <i />
                    {backdrop ? 'shown' : 'hidden'}
                  </button>
                  {pinOf(theme, 'backdrop') ? (
                    <button className="pclear" onClick={() => pinSlot('backdrop', null)}>
                      clear
                    </button>
                  ) : (
                    <span className="pany">picked at random</span>
                  )}
                </div>
                <div className="vgrid">
                  {backdropsOf(theme).map((b) => (
                    <button
                      key={b.src}
                      className={`vitem${pinOf(theme, 'backdrop') === b.src ? ' on' : ''}`}
                      onClick={() => pinSlot('backdrop', pinOf(theme, 'backdrop') === b.src ? null : b.src)}
                      title={labelOf(b)}
                    >
                      {isVideo(b.src) ? (
                        <span className="vthumb any">{'\u25b6'}</span>
                      ) : (
                        <img className="vthumb" src={assetUrl(theme, b.src)} alt="" />
                      )}
                      <span className="vname">{labelOf(b)}</span>
                      {scene?.src === b.src ? <span className="vnow">showing</span> : null}
                    </button>
                  ))}
                </div>

                <div className="psec">
                  <h4>sound and music</h4>
                  <button
                    className={`ptoggle${muted ? '' : ' on'}`}
                    role="switch"
                    aria-checked={!muted}
                    onClick={toggleMute}
                    title="sound effects and music — press m"
                  >
                    <i />
                    {muted ? 'muted' : 'on'}
                  </button>
                  {pinOf(theme, 'music') ? (
                    <button className="pclear" onClick={() => pinSlot('music', null)}>
                      clear
                    </button>
                  ) : (
                    <span className="pany">picked at random</span>
                  )}
                </div>
                <div className="tgrid">
                  {tracksOf(theme).map((m) => (
                    <button
                      key={m.src}
                      className={`titem${pinOf(theme, 'music') === m.src ? ' on' : ''}`}
                      onClick={() => pinSlot('music', pinOf(theme, 'music') === m.src ? null : m.src)}
                    >
                      <span>{track?.src === m.src ? '\u266b' : '\u266a'}</span>
                      {labelOf(m)}
                      {track?.src === m.src ? <em>{muted ? 'selected' : 'playing'}</em> : null}
                    </button>
                  ))}
                </div>
              </div>

              <div className="pfoot">
                <span>nothing chosen means a random pick each load; choices are kept per theme</span>
                <button className="gold" onClick={() => setPicker(false)}>
                  done
                </button>
              </div>
            </div>
          </div>
        </div>
      ) : null}

      <div className={`toast${toast ? ' on' : ''}`}>{toast}</div>

      {help ? (
        <div className="help" onClick={() => setHelp(false)}>
          <div className="box" onClick={(e) => e.stopPropagation()}>
            <h3 className="n64">{theme.name}</h3>
            <p className="blurb">{theme.blurb}</p>
            <dl>
              {KEYS.map(([k, v]) => (
                <div key={k} className="krow">
                  <dt>{k}</dt>
                  <dd>{v}</dd>
                </div>
              ))}
            </dl>
            {!canSpawn ? (
              <p className="note">
                herdr is not running, so <b>w</b> and <b>b</b> queue the task instead of opening a
                tab. Drain the queue with <code>work take</code>.
              </p>
            ) : null}
          </div>
        </div>
      ) : null}
    </>
  );
}

createRoot(document.getElementById('root')!).render(<App />);
