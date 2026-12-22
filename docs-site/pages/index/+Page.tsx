import { Link } from '../../components/Link';
import { applyBaseUrl } from '../../utils/base-url';

const LANES = [
  { id: 'todo', title: 'to start', waiting: 'Nobody has started it.' },
  {
    id: 'community',
    title: 'with others',
    waiting: 'A contributor or another team has the next step.',
  },
  { id: 'active', title: 'in motion', waiting: 'An agent is on it, or CI is running.' },
  {
    id: 'mine',
    title: 'your move',
    waiting: 'An agent asked you something, CI failed, or a reviewer wants changes.',
  },
  { id: 'review', title: 'in review', waiting: 'Your pull request waits for a reviewer.' },
  { id: 'ready', title: 'ready to merge', waiting: 'It is approved, green and free of conflicts.' },
];

const START = `brew tap AgentEnder/skeinboard https://github.com/AgentEnder/skeinboard
brew install AgentEnder/skeinboard/skbd
skbd`;

const LINK = 'text-accent no-underline hover:underline';

export default function LandingPage() {
  return (
    <div className="mx-auto max-w-6xl px-5 sm:px-8">
      <section className="pt-14 pb-10 sm:pt-20">
        <h1 className="t-display max-w-[18ch]">One card per job.</h1>
        <p className="t-lede mt-5 max-w-[56ch]">
          A macOS board for the issues, tickets and pull requests you own, and for the coding agents
          working on them.
        </p>
        <div className="mt-7 flex flex-wrap gap-3">
          <Link href="/docs/install" className="btn btn-primary no-underline">
            Install
          </Link>
          <Link href="/docs/getting-started" className="btn btn-quiet no-underline">
            Take the tour
          </Link>
        </div>
      </section>

      <img
        className="shot"
        src={applyBaseUrl('/pictures/board.jpg')}
        width={1800}
        height={1125}
        alt="The board with a day of sample tasks in six columns, from to start to ready to merge."
      />

      <section className="grid gap-x-14 gap-y-10 pt-16 pb-16 md:grid-cols-[1fr_1.15fr]">
        <div>
          <h2 className="t-heading mb-4">Sorted by who it is waiting on</h2>
          <p className="text-text-2 leading-relaxed mb-4">
            Skeinboard reads your issues, tickets and pull requests from GitHub and Linear, and puts
            the ones that link to each other on one card. The column comes from the state of the
            pull request and the agent, so a card moves by itself when either one changes.
          </p>
          <p className="text-text-2 leading-relaxed">
            <Link href="/docs/board" className={LINK}>
              How the columns are decided
            </Link>
          </p>
        </div>
        <dl className="lanes">
          {LANES.map((lane) => (
            <div key={lane.id} data-lane={lane.id}>
              <dt>{lane.title}</dt>
              <dd>{lane.waiting}</dd>
            </div>
          ))}
        </dl>
      </section>

      <section className="pb-16 max-w-[68ch]">
        <h2 className="t-heading mb-4">Agents work from the cards</h2>
        <p className="text-text-2 leading-relaxed mb-4">
          Press a card&apos;s button to put Claude Code or Codex on the task, in a git worktree of
          its own. Its terminal runs inside the board, or in herdr, tmux or Orca if you use one.
          When the agent has a question, the card moves to <strong>your move</strong> and you answer
          it there.
        </p>
        <p className="text-text-2 leading-relaxed mb-4">
          The board can also review the pull request with a second agent, send back what it found
          and review again until it passes. Merging stays with you.
        </p>
        <p className="text-text-2 leading-relaxed">
          <Link href="/docs/agents" className={LINK}>
            Agents
          </Link>{' '}
          and{' '}
          <Link href="/docs/reviews" className={LINK}>
            the review loop
          </Link>
        </p>
      </section>

      <section className="pb-24 max-w-[68ch]">
        <h2 className="t-heading mb-4">Install</h2>
        <pre className="start-code">
          <code>{START}</code>
        </pre>
        <p className="mt-4 text-text-2 leading-relaxed">
          The board needs macOS 12 or later, Xcode, and <code>gh</code> signed in. Homebrew builds
          it from source, which takes about five minutes.{' '}
          <Link href="/docs/install" className={LINK}>
            Linear and other setup
          </Link>
        </p>
      </section>
    </div>
  );
}
