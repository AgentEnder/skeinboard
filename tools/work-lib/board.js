'use strict';

/**
 * The board's view model.
 *
 * Kept out of the server so the shape the page renders can be built, and
 * tested, without binding a port. The server adds only its own live state.
 */

const store = require('./store');
const herdr = require('./herdr');

function refView(r) {
  const bare = String(r.ref).replace(/^(github|linear):/, '');
  return {
    ref: r.ref,
    kind: r.kind ?? 'issue',
    provider: String(r.ref).startsWith('linear:') ? 'linear' : 'github',
    label: bare,
    url: r.url ?? null,
    title: r.title ?? null,
    state: r.state ?? null,
    ci: r.ci ?? null,
    mergeable: r.mergeable ?? null,
    mergeStateStatus: r.mergeStateStatus ?? null,
    reviewDecision: r.reviewDecision ?? null,
    headRefName: r.headRefName ?? null,
    baseRefName: r.baseRefName ?? null,
    pushedSinceReview: r.pushedSinceReview ?? null,
    lastCommitAt: r.lastCommitAt ?? null,
    updatedAt: r.updatedAt ?? null,
    author: r.author ?? null,
    theirs: Boolean(r.theirs),
    unresolved: Boolean(r.unresolved),
  };
}

/**
 * The frontmatter the lanes should judge.
 *
 * `running` is a claim an agent made, and a claim outlives a tab that was
 * closed or crashed. When herdr says the pane is gone, the claim is stale, and
 * honouring it would park the card in the active column forever with its real
 * problems hidden.
 */
function effectiveFront(rec, live) {
  const front = rec.front;
  if (!front || !live || !herdr.blockOf(rec)) return { front, stale: false };
  const claimed = front.status === 'running' || front.status === 'queued';
  if (!claimed || herdr.statusOf(rec, live)) return { front, stale: false };
  const status = store.prRefs(front).length ? 'pr-open' : 'triaged';
  return { front: { ...front, status }, stale: true };
}

function taskView(rec, live, stack) {
  const front = rec.front ?? {};
  const refs = (front.refs ?? []).map(refView);
  return {
    id: rec.id,
    title: front.title || rec.id,
    status: front.status ?? null,
    lane: store.laneOf(rec.front, stack),
    urgency: store.urgencyOf(rec.front, stack),
    reasons: [
      ...(rec.staleClaim ? ["its agent's tab is gone"] : []),
      ...store.reasonsOf(rec.front, stack, { beyondRows: true }),
    ],
    stack: stackView(rec, stack),
    ...store.rollup(front),
    confidence: front.confidence ?? null,
    note: front.note ?? null,
    branch: front.branch ?? null,
    worktree: front.worktree ?? null,
    session: front.session ?? null,
    sessionUrl: front.sessionUrl ?? null,
    agent: front.agent ?? null,
    request: front.request ?? null,
    held: Boolean(store.holdOf(rec.front)),
    job: herdr.jobFor(rec.front),
    herdr: herdrView(rec, live),
    startedAt: front.startedAt ?? null,
    created: front.created ?? null,
    updated: front.updated ?? null,
    issues: refs.filter((r) => r.kind === 'issue'),
    prs: refs.filter((r) => r.kind === 'pr'),
    body: (rec.body ?? '').trim(),
    broken: Boolean(rec.broken),
    file: rec.file,
  };
}

/**
 * A task's agent, with its status read live rather than from the record.
 *
 * A stored status would be a lie within seconds, and `null` is meaningful on
 * its own — the pane is gone, so whatever that agent was doing stopped.
 */
function herdrView(rec, live) {
  const block = herdr.blockOf(rec);
  if (!block) return null;
  return { ...block, status: live ? herdr.statusOf(rec, live) : null };
}

/** What this task sits on, what sits on it, and how deep it is in its column. */
function stackView(rec, stack) {
  const bare = (ref) => String(ref).replace(/^github:/, '');
  const on = (stack?.parentsOf.get(rec.id) ?? []).map((p) => ({
    id: p.task,
    title: p.title,
    label: bare(p.ref),
  }));
  const under = (stack?.childrenOf.get(rec.id) ?? []).map((c) => ({
    id: c.task,
    title: c.title,
    label: bare(c.ref),
  }));
  if (!on.length && !under.length) return null;
  return { on, under, depth: rec.stackDepth ?? 0 };
}

function board({ scan = null, actions = [], herdrUp = false } = {}) {
  // One `herdr agent list` per board build, not one per task.
  const live = herdrUp ? herdr.agents() : null;
  // Judge every record before grouping, so the column a card lands in and the
  // lane its own view reports cannot disagree.
  const records = store.list({ includeDone: true }).map((rec) => {
    const judged = effectiveFront(rec, live);
    return { ...rec, front: judged.front, staleClaim: judged.stale };
  });
  const stack = store.stackIndex(records);
  const grouped = store.lanes(records, stack);
  const groups = Object.fromEntries(
    store.LANES.map((lane) => [
      lane,
      grouped[lane].map((rec) => taskView(rec, live, stack)),
    ])
  );
  return {
    generatedAt: new Date().toISOString(),
    dir: store.TASKS,
    lanes: store.LANES,
    statuses: store.STATUSES,
    actions,
    scan,
    herdr: { available: Boolean(herdrUp) },
    counts: Object.fromEntries(
      store.LANES.map((lane) => [lane, groups[lane].length])
    ),
    groups,
  };
}

module.exports = { refView, taskView, board };
