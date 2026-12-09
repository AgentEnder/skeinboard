import { Link } from '../../components/Link';
import { SectionHeader } from '../../components/ui/SectionHeader';
import { SITE_TAGLINE } from '../../site';

interface MiniCard {
  title: string;
  refs: string;
  note?: string;
}

interface Lane {
  id: 'todo' | 'active' | 'mine' | 'review' | 'ready';
  title: string;
  waiting: string;
  cards: MiniCard[];
}

/**
 * A board in miniature. The lanes and their order are the app's own, and the
 * cards are invented. Each one shows the refs a real card correlates.
 */
const LANES: Lane[] = [
  {
    id: 'todo',
    title: 'to start',
    waiting: 'nobody has started',
    cards: [
      { title: 'Cache key ignores the lockfile', refs: 'issue #412 · ENG-88' },
      { title: 'Docs for the new flag', refs: 'ENG-91' },
    ],
  },
  {
    id: 'active',
    title: 'in motion',
    waiting: 'an agent is on it',
    cards: [{ title: 'Watcher drops renames', refs: 'issue #398', note: 'working · 12m' }],
  },
  {
    id: 'mine',
    title: 'your move',
    waiting: 'it is waiting on you',
    cards: [
      { title: 'Retry on a stale handle', refs: 'PR #420 · issue #377', note: 'CI failing' },
      { title: 'Trim the startup path', refs: 'PR #418', note: 'review loop 2/5' },
    ],
  },
  {
    id: 'review',
    title: 'in review',
    waiting: 'it is waiting on a reviewer',
    cards: [{ title: 'Typed config loader', refs: 'PR #409 · ENG-70', note: 'asked 2d ago' }],
  },
  {
    id: 'ready',
    title: 'ready to merge',
    waiting: 'approved, green and clean',
    cards: [{ title: 'Drop the legacy flag', refs: 'PR #401', note: 'merge it' }],
  },
];

const PARTS = [
  {
    title: 'A sweep fills the store',
    body: 'skbd scan asks GitHub and Linear for your issues, pull requests and tickets, and writes one markdown record per job. It joins them only by links the providers keep themselves.',
    href: '/docs/scan',
    link: 'The sweep',
  },
  {
    title: 'The board sorts by who is blocked',
    body: 'A lane is computed from the state of the pull requests and the agent on a task. Nothing is dragged between columns. A card moves when the thing it describes changes.',
    href: '/docs/board',
    link: 'The board',
  },
  {
    title: 'Agents do the work in tabs you can see',
    body: 'One key puts Claude or Codex on a task in herdr, tmux or Orca, in a worktree of its own. The board reviews the pull request, sends the findings back, and reviews again until it passes.',
    href: '/docs/agents',
    link: 'Agents',
  },
];

const START = `pnpm install
app/bundle                      # builds Skeinboard.app
skbd config set github.org <org>
skbd scan                       # one sweep of GitHub and Linear
skbd ui                         # the board`;

export default function LandingPage() {
  return (
    <div className="mx-auto max-w-6xl px-5 sm:px-8">
      <section className="pt-20 pb-14 sm:pt-28">
        <p className="t-eyebrow mb-5 sk-fade">GitHub issues · Linear tickets · pull requests</p>
        <h1 className="t-display max-w-[18ch] sk-rise">One card per job.</h1>
        <p className="t-lede mt-6 max-w-[56ch] sk-rise" style={{ animationDelay: '80ms' }}>
          {SITE_TAGLINE}
        </p>
        <div className="mt-9 flex flex-wrap gap-3 sk-rise" style={{ animationDelay: '140ms' }}>
          <Link href="/docs/getting-started" className="btn btn-primary no-underline">
            Get started
          </Link>
          <Link href="/docs/overview" className="btn btn-quiet no-underline">
            How it works
          </Link>
        </div>
      </section>

      <section className="pb-20" aria-label="An example board">
        <div className="board sk-rise" style={{ animationDelay: '200ms' }}>
          {LANES.map((lane) => (
            <div key={lane.id} className="lane" data-lane={lane.id}>
              <div className="lane-head">
                <span className="lane-dot" aria-hidden="true" />
                <span className="lane-title">{lane.title}</span>
                <span className="lane-count">{lane.cards.length}</span>
              </div>
              <p className="lane-waiting">{lane.waiting}</p>
              {lane.cards.map((card) => (
                <div key={card.title} className="mini-card">
                  <span className="mini-card-title">{card.title}</span>
                  <span className="mini-card-refs">{card.refs}</span>
                  {card.note && <span className="mini-card-note">{card.note}</span>}
                </div>
              ))}
            </div>
          ))}
        </div>
      </section>

      <section className="pb-20 reveal">
        <SectionHeader title="How it works" note="three moving parts" />
        <ul className="grid gap-px bg-hairline border border-hairline rounded-lg overflow-hidden md:grid-cols-3">
          {PARTS.map((part) => (
            <li key={part.title} className="bg-panel">
              <Link href={part.href} className="doc-card block no-underline p-6 h-full">
                <span className="t-heading block mb-2">{part.title}</span>
                <span className="block text-sm leading-relaxed text-text-3 mb-4">{part.body}</span>
                <span className="text-sm text-accent">{part.link} →</span>
              </Link>
            </li>
          ))}
        </ul>
      </section>

      <section className="pb-24 reveal">
        <SectionHeader title="Start" note="macOS" />
        <div className="grid gap-8 md:grid-cols-[1fr_1.2fr] md:items-start">
          <div>
            <p className="text-text-2 leading-relaxed mb-4">
              The board is a native macOS app, and everything it does goes through the{' '}
              <code className="font-mono text-sm text-text">skbd</code> command. You can run the
              whole thing from a terminal and never open the window.
            </p>
            <Link href="/docs/install" className="text-sm text-accent no-underline hover:underline">
              The full install guide →
            </Link>
          </div>
          <pre className="start-code">
            <code>{START}</code>
          </pre>
        </div>
      </section>
    </div>
  );
}
