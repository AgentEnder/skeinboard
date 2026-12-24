import { Link } from '../../components/Link';
import { REPO_URL } from '../../site';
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
      <section className="grid items-end gap-x-14 gap-y-6 pt-12 pb-10 sm:pt-16 lg:grid-cols-[1fr_1fr]">
        <h1 className="t-display">See which pull request needs you next</h1>
        <div>
          <p className="t-lede max-w-[52ch]">
            Skeinboard is a desktop board for your GitHub issues and pull requests, and for the
            coding agents working on them. Each job is one card, in a column that says who it is
            waiting on. It runs on macOS, Linux and Windows.
          </p>
          <div className="mt-6 flex flex-wrap gap-3">
            <Link href="/docs/install" className="btn btn-primary">
              Install
            </Link>
            <Link href="/docs/getting-started" className="btn btn-quiet">
              Follow one task through
            </Link>
          </div>
        </div>
      </section>

      <img
        className="shot"
        src={applyBaseUrl('/pictures/board.jpg')}
        width={1800}
        height={1125}
        alt="The board with a day of sample tasks in six columns, from to start to ready to merge."
      />

      <section className="grid gap-x-14 gap-y-8 pt-20 md:grid-cols-[1fr_1.15fr]">
        <div>
          <h2 className="t-heading mb-3">The cards move themselves</h2>
          <p className="leading-relaxed mb-4">
            A card&apos;s column comes from its pull request and its agent. When a check fails or a
            reviewer approves, the card moves without you touching it. Start with{' '}
            <strong>your move</strong> and work to the right.
          </p>
          <p>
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

      <section className="grid items-center gap-x-14 gap-y-8 pt-20 lg:grid-cols-[1.6fr_1fr]">
        <img
          className="shot"
          src={applyBaseUrl('/pictures/agent-asks.jpg')}
          width={1800}
          height={1133}
          loading="lazy"
          alt="An agent's terminal, with a form under it that asks whether to fix a second export too."
        />
        <div className="max-lg:order-first">
          <h2 className="t-heading mb-3">Put an agent on a card</h2>
          <p className="leading-relaxed mb-4">
            <strong>start work</strong> starts Claude Code or Codex on the issue, in a git worktree
            of its own. When the agent needs a decision, it asks you on the board and waits.
          </p>
          <p className="leading-relaxed mb-4">
            A second agent reviews the draft, and the first one fixes what it finds. You read the
            result and decide whether to merge.
          </p>
          <p>
            <Link href="/docs/agents" className={LINK}>
              Working with agents
            </Link>
          </p>
        </div>
      </section>

      <section className="pt-20">
        <div className="grid gap-x-14 gap-y-4 pb-8 md:grid-cols-[1fr_1.15fr]">
          <h2 className="t-heading">Review the pull request on the board</h2>
          <div>
            <p className="leading-relaxed mb-4">
              Read the diff in a tab, comment on a line, and ask the agent about it or have it make
              the change. Your comments on somebody else&apos;s pull request go to GitHub as one
              review, once you have read it over.
            </p>
            <p>
              <Link href="/docs/review-pane" className={LINK}>
                The review pane
              </Link>
            </p>
          </div>
        </div>
        <img
          className="shot"
          src={applyBaseUrl('/pictures/pane.jpg')}
          width={1800}
          height={1125}
          loading="lazy"
          alt="A pull request in the review pane. A comment thread sits under a line of the diff, and the chat with the agent is on the right."
        />
      </section>

      <section className="pt-20 pb-20">
        <h2 className="t-heading mb-3">Install</h2>
        <p className="leading-relaxed mb-4 max-w-[62ch]">
          On a Mac you need macOS 12 or later and the GitHub CLI signed in. There are builds for{' '}
          <Link href="/docs/install#on-linux" className={LINK}>
            Linux
          </Link>{' '}
          and{' '}
          <Link href="/docs/install#on-windows" className={LINK}>
            Windows
          </Link>{' '}
          too.
        </p>
        <pre className="start-code max-w-3xl">
          <code>{START}</code>
        </pre>
      </section>

      <footer className="flex flex-wrap gap-x-8 gap-y-2 border-t border-hairline py-8 text-sm text-text-3">
        <Link href="/docs" className="hover:text-text">
          Docs
        </Link>
        <a href={REPO_URL} className="hover:text-text">
          GitHub
        </a>
        <a href={`${REPO_URL}/issues`} className="hover:text-text">
          Report a problem
        </a>
        <span className="sm:ml-auto">MIT license</span>
      </footer>
    </div>
  );
}
