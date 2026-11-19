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
    unresolved: Boolean(r.unresolved),
  };
}

function taskView(rec, live) {
  const front = rec.front ?? {};
  const refs = (front.refs ?? []).map(refView);
  return {
    id: rec.id,
    title: front.title || rec.id,
    status: front.status ?? null,
    lane: store.laneOf(rec.front),
    urgency: store.urgencyOf(rec.front),
    reasons: store.reasonsOf(rec.front),
    confidence: front.confidence ?? null,
    note: front.note ?? null,
    branch: front.branch ?? null,
    worktree: front.worktree ?? null,
    session: front.session ?? null,
    sessionUrl: front.sessionUrl ?? null,
    agent: front.agent ?? null,
    request: front.request ?? null,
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

function board({ scan = null, actions = [], herdrUp = false } = {}) {
  // One `herdr agent list` per board build, not one per task.
  const live = herdrUp ? herdr.agents() : null;
  const grouped = store.lanes(store.list({ includeDone: true }));
  const groups = Object.fromEntries(
    store.LANES.map((lane) => [
      lane,
      grouped[lane].map((rec) => taskView(rec, live)),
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
