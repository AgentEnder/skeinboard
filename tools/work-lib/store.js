'use strict';

/**
 * The on-disk task store.
 *
 * One markdown file per task. Frontmatter holds the refs and the lifecycle; the
 * body holds the selection rationale and then whatever an agent reported. A
 * record stays readable with `cat` and editable by hand, which is the point of
 * files over a database — the skills write it, the UI reads it, and neither owns
 * it.
 */

const fs = require('fs');
const path = require('path');
const os = require('os');
const YAML = require('yaml');

const { taskIdOf, sameRef } = require('./refs');

const DIR = process.env.NX_WORK_DIR ?? path.join(os.homedir(), '.nx-work');
const TASKS = path.join(DIR, 'tasks');
const DONE = path.join(TASKS, '.done');
const EVENTS = path.join(DIR, 'events.jsonl');

/** Live means it can still want something from you. */
const LIVE = [
  'triaged',
  'queued',
  'running',
  'needs-input',
  'reproduced',
  'pr-open',
  'failed',
];
const TERMINAL = ['not-reproducible', 'done', 'dismissed'];
const STATUSES = [...LIVE, ...TERMINAL];

const now = () => new Date().toISOString();

function ensureDirs() {
  fs.mkdirSync(TASKS, { recursive: true });
  fs.mkdirSync(DONE, { recursive: true });
}

function filePath(id, archived = false) {
  return path.join(archived ? DONE : TASKS, `${id}.md`);
}

function findFile(id) {
  for (const archived of [false, true]) {
    const p = filePath(id, archived);
    if (fs.existsSync(p)) return { file: p, archived };
  }
  return null;
}

function parse(raw) {
  const m = raw.match(/^---\n([\s\S]*?)\n---\n?([\s\S]*)$/);
  if (!m) return { front: {}, body: raw };
  let front;
  try {
    front = YAML.parse(m[1]) ?? {};
  } catch {
    // A hand-edit that breaks the YAML must not take the whole board down. The
    // record reads as unparseable rather than as absent, so it can be reported.
    return { front: null, body: m[2], broken: true };
  }
  if (!Array.isArray(front.refs)) front.refs = [];
  return { front, body: m[2] };
}

function render(front, body) {
  const yaml = YAML.stringify(front, { lineWidth: 0 }).trimEnd();
  return `---\n${yaml}\n---\n\n${(body ?? '').trimStart()}`;
}

function journal(entry) {
  try {
    fs.mkdirSync(DIR, { recursive: true });
    fs.appendFileSync(EVENTS, JSON.stringify({ at: now(), ...entry }) + '\n');
  } catch {
    // A record write must never fail because the journal is unwritable.
  }
}

function read(id) {
  const found = findFile(id);
  if (!found) return null;
  const r = parse(fs.readFileSync(found.file, 'utf-8'));
  return { ...r, id, file: found.file, archived: found.archived };
}

/**
 * Write a record, moving it between live and archived to match its status.
 *
 * Writes only when the rendered bytes actually change. An unconditional write
 * would wake the UI's file watcher on every scan, which turns a no-op sweep
 * into a full re-render.
 */
function write(id, front, body) {
  ensureDirs();
  const archived = TERMINAL.includes(front.status);
  const target = filePath(id, archived);
  const stale = filePath(id, !archived);
  const next = render(front, body);

  let changed = true;
  if (fs.existsSync(target))
    changed = fs.readFileSync(target, 'utf-8') !== next;
  if (changed) fs.writeFileSync(target, next);
  if (fs.existsSync(stale)) fs.rmSync(stale);

  if (changed)
    journal({ task: id, status: front.status, refs: refKeys(front) });
  return { changed, file: target, archived };
}

const refKeys = (front) => (front.refs ?? []).map((r) => r.ref);

function list({ includeDone = false } = {}) {
  ensureDirs();
  const out = [];
  const dirs = includeDone ? [TASKS, DONE] : [TASKS];
  for (const dir of dirs) {
    if (!fs.existsSync(dir)) continue;
    for (const name of fs.readdirSync(dir)) {
      if (!name.endsWith('.md')) continue;
      const id = name.slice(0, -3);
      const rec = read(id);
      if (rec) out.push(rec);
    }
  }
  return out.sort((a, b) =>
    String(b.front?.updated ?? '').localeCompare(String(a.front?.updated ?? ''))
  );
}

/** The task already holding any of these refs, so a rescan updates in place. */
function findByRefs(refs, records = list({ includeDone: true })) {
  const hits = [];
  for (const rec of records) {
    if (!rec.front) continue;
    const mine = refKeys(rec.front);
    if (refs.some((r) => mine.some((m) => sameRef(r, m)))) hits.push(rec);
  }
  return hits;
}

function blankTask(refs, fields = {}) {
  const id = taskIdOf(refs);
  return {
    id,
    front: {
      id,
      title: fields.title ?? '',
      status: fields.status ?? 'triaged',
      created: now(),
      updated: now(),
      ...fields,
      refs,
    },
  };
}

// ---------------------------------------------------------------------------
// Derived state. Pure functions of a record, so the board's columns are
// testable without a browser and the CLI and the UI cannot disagree.
// ---------------------------------------------------------------------------

const prRefs = (front) => (front.refs ?? []).filter((r) => r.kind === 'pr');
const issueRefs = (front) =>
  (front.refs ?? []).filter((r) => r.kind === 'issue');

/**
 * An issue or ticket nobody will work again.
 *
 * GitHub says `closed`. Linear has its own state names per team, so its state
 * type is what counts: completed, canceled, or marked a duplicate.
 */
const FINISHED_ISSUE = (r) =>
  r.ref?.startsWith('linear:')
    ? ['completed', 'canceled', 'duplicate'].includes(r.stateType)
    : r.state === 'closed';

/** A task that is nothing but duplicate Linear tickets is not work at all. */
const onlyDuplicates = (front) =>
  Boolean(front?.refs?.length) &&
  front.refs.every((r) => r.ref?.startsWith('linear:') && r.stateType === 'duplicate');

const OPEN_PR = (r) => r.state === 'open' || r.state === 'draft';

/**
 * The board's columns, left to right, then the two lanes that are not columns.
 *
 * A lane is computed from the refs, never stored, so a card cannot be dragged
 * from one to another — the column is a readout of PR and agent state. Moving a
 * card means changing that state, which the per-card actions do.
 */
const LANES = ['todo', 'community', 'active', 'mine', 'review', 'ready', 'done', 'broken'];

/**
 * A problem on somebody else's PR is theirs to fix first. It is shown on the
 * card, and the rebase is still one click away, but it does not put the task
 * in your column the way your own red check does.
 */
const BLOCKED_PR = (r) =>
  !r.theirs &&
  (
  r.mergeable === 'CONFLICTING' ||
  r.mergeStateStatus === 'DIRTY' ||
  r.mergeStateStatus === 'BEHIND' ||
  r.ci === 'failing' ||
  (r.reviewDecision === 'CHANGES_REQUESTED' && !r.pushedSinceReview));

/**
 * Somebody else's PR that has come back to you: you asked for changes and
 * they have pushed since. Their turn ended with that push.
 */
const REREVIEW_PR = (r) =>
  r.theirs &&
  r.reviewDecision === 'CHANGES_REQUESTED' &&
  r.pushedSinceReview &&
  r.changesRequestedByMe;

/**
 * Which column a task belongs in.
 *
 * `mine` is the only lane that is a to-do list. The split matters because a PR
 * sitting on a red check and a PR sitting on a reviewer look identical in a flat
 * table and need opposite things from you.
 */
/**
 * Which PRs sit on top of which.
 *
 * A PR is stacked when its base branch is the head branch of another open PR
 * in the same repo. It cannot land until the one under it does, whatever its
 * own reviews say, so the lanes need to know. One pass over every record,
 * because the parent usually lives in a different task.
 */
function stackIndex(records) {
  const byHead = new Map();
  const open = [];
  for (const rec of records) {
    for (const r of prRefs(rec.front ?? {}).filter(OPEN_PR)) {
      open.push({ task: rec.id, title: rec.front.title ?? '', ref: r });
      if (r.headRefName) byHead.set(`${r.ref.split('#')[0]}|${r.headRefName}`, open.at(-1));
    }
  }

  const baseOf = new Map();
  const parentsOf = new Map();
  const childrenOf = new Map();
  const push = (map, key, value) => map.set(key, [...(map.get(key) ?? []), value]);
  for (const child of open) {
    const parent = byHead.get(`${child.ref.ref.split('#')[0]}|${child.ref.baseRefName}`);
    if (!parent || parent.ref.ref === child.ref.ref) continue;
    baseOf.set(child.ref.ref, parent.ref.ref);
    if (parent.task === child.task) continue;
    push(parentsOf, child.task, { task: parent.task, title: parent.title, ref: parent.ref.ref, of: child.ref.ref });
    push(childrenOf, parent.task, { task: child.task, title: child.title, ref: child.ref.ref });
  }
  return { baseOf, parentsOf, childrenOf };
}

const NO_STACK = { baseOf: new Map(), parentsOf: new Map(), childrenOf: new Map() };

/** Approved and with nothing under it still waiting to merge. */
const BROKEN_PR = (r) =>
  r.mergeable === 'CONFLICTING' || r.mergeStateStatus === 'DIRTY' || r.ci === 'failing';

/**
 * Approved, clean, and with nothing under it still waiting to merge.
 *
 * Approval alone is not enough. An approved PR with conflicts or a red check
 * cannot be merged, and on somebody else's PR that is not yours to fix, so
 * calling it landable would put a card in your column with nothing to do.
 */
const landable = (r, stack) =>
  r.reviewDecision === 'APPROVED' &&
  !BROKEN_PR(r) &&
  r.ci !== 'pending' &&
  !stack.baseOf.has(r.ref);

/**
 * Whether a manual hold still stands.
 *
 * A hold says "I looked, this is waiting on somebody else" — a judgement the
 * refs cannot make. It records each open PR's last commit when it is placed
 * and lapses the moment one of them moves, so a held card comes back on its
 * own when the other person acts instead of staying parked forever.
 */
function holdOf(front) {
  const hold = front?.hold;
  if (!hold) return null;
  const moved = prRefs(front)
    .filter(OPEN_PR)
    .some((r) => (hold.commits?.[r.ref] ?? null) !== (r.lastCommitAt ?? null));
  return moved ? null : hold;
}

/** The snapshot a new hold is measured against. */
function holdFor(front, note) {
  const commits = {};
  for (const r of prRefs(front).filter(OPEN_PR)) commits[r.ref] = r.lastCommitAt ?? null;
  return { on: 'community', at: now(), commits, ...(note ? { note } : {}) };
}

/**
 * A PR GitHub would merge right now.
 *
 * Stricter than `landable`: the checks have to have actually passed, not merely
 * not failed, and GitHub has to report the branch mergeable and up to date. A
 * draft never qualifies, and neither does a PR stacked on an unmerged one.
 */
const mergeReady = (r, stack) =>
  r.state === 'open' &&
  r.reviewDecision === 'APPROVED' &&
  r.ci === 'passing' &&
  r.mergeable === 'MERGEABLE' &&
  r.mergeStateStatus !== 'BEHIND' &&
  r.mergeStateStatus !== 'DIRTY' &&
  r.mergeStateStatus !== 'BLOCKED' &&
  !stack.baseOf.has(r.ref);

function laneOf(front, stack = NO_STACK) {
  if (!front) return 'broken';
  if (TERMINAL.includes(front.status)) return 'done';
  // An agent that stopped to ask outranks a hold; nothing else does.
  if (front.status !== 'needs-input' && front.status !== 'failed' && holdOf(front)) {
    return 'community';
  }

  const prs = prRefs(front);
  const open = prs.filter(OPEN_PR);

  if (front.status === 'needs-input' || front.status === 'failed')
    return 'mine';
  // An agent on the task outranks the task's problems. A rebase is started
  // because the PR is stale, so checking staleness first would pin the card in
  // `mine` for exactly as long as the work to fix it is running.
  if (front.status === 'running' || front.status === 'queued') return 'active';
  if (open.some(BLOCKED_PR) || open.some(REREVIEW_PR)) return 'mine';

  if (open.some((r) => !r.theirs && r.ci === 'pending')) return 'active';

  // Approved beats unreviewed. An approved PR is yours to land, and a sibling
  // still waiting on a reviewer must not hide that from you. An approved PR
  // stacked on an unmerged one is not landable, so it does not count.
  // Nothing left but the merge button: approved, green and mergeable. It gets a
  // column of its own so it cannot be lost among cards that still need work.
  if (open.some((r) => mergeReady(r, stack))) return 'ready';
  if (open.some((r) => landable(r, stack))) return 'mine';
  // Only other people's PRs, and none of them waiting on you: the work is in
  // progress in somebody else's hands. One PR of your own makes it `review`.
  if (open.length) return open.every((r) => r.theirs) ? 'community' : 'review';

  // Nothing open is left: every PR is merged or closed and every issue or
  // ticket is finished. An issue closed with no PR at all counts too.
  // An issue that is not yours does not hold your task open.
  const issues = issueRefs(front).filter((r) => !r.beyond && !r.unresolved);
  if (!open.length && (prs.length || issues.length) && issues.every(FINISHED_ISSUE)) {
    return 'done';
  }
  return 'todo';
}

/**
 * Position inside `mine`: the cheapest move that unblocks the most, first.
 *
 * An idling agent outranks everything because it is burning a session waiting
 * for an answer. An approved PR outranks a conflict because landing it takes
 * one command and releases whoever is waiting on it.
 */
function urgencyOf(front, stack = NO_STACK) {
  if (!front) return 9;
  if (front.status === 'needs-input') return 0;
  if (front.status === 'failed') return 1;
  const open = prRefs(front).filter(OPEN_PR);
  if (open.some((r) => landable(r, stack))) return 2;
  if (open.some(REREVIEW_PR)) return 3;
  if (
    open.some(
      (r) => !r.theirs && r.reviewDecision === 'CHANGES_REQUESTED' && !r.pushedSinceReview
    )
  )
    return 3;
  if (open.some((r) => !r.theirs && r.ci === 'failing')) return 4;
  if (
    open.some(
      (r) => r.mergeable === 'CONFLICTING' || r.mergeStateStatus === 'DIRTY'
    )
  )
    return 5;
  if (open.some((r) => r.mergeStateStatus === 'BEHIND')) return 6;
  return 7;
}

const CONFIDENCE = { high: 0, medium: 1, low: 2 };
const confidenceOf = (front) => CONFIDENCE[front?.confidence] ?? 3;

const stampOf = (rec) =>
  Date.parse(rec.front?.updated ?? rec.front?.created ?? '') || 0;

/**
 * Order one column's cards.
 *
 * Each column answers a different question, so each takes a different key.
 * `review` deliberately sorts oldest-first: a record the scan has not changed
 * in nine days is a PR where nothing has happened, and that is the one needing
 * a nudge. Newest-first would bury it.
 */
function sortLane(lane, rows, stack = NO_STACK) {
  const out = [...rows];
  if (lane === 'mine') {
    out.sort(
      (a, b) =>
        urgencyOf(a.front, stack) - urgencyOf(b.front, stack) ||
        stampOf(b) - stampOf(a)
    );
  } else if (lane === 'review' || lane === 'community') {
    out.sort((a, b) => stampOf(a) - stampOf(b));
  } else if (lane === 'todo') {
    out.sort(
      (a, b) =>
        confidenceOf(a.front) - confidenceOf(b.front) || stampOf(b) - stampOf(a)
    );
  } else {
    out.sort((a, b) => stampOf(b) - stampOf(a));
  }
  return out;
}

/** Every task grouped into its lane, each column already in reading order. */
function lanes(rows, stack = stackIndex(rows)) {
  const out = Object.fromEntries(LANES.map((l) => [l, []]));
  for (const rec of rows) {
    if (onlyDuplicates(rec.front)) continue;
    (out[laneOf(rec.front, stack)] ??= []).push(rec);
  }
  for (const lane of LANES) {
    out[lane] = nestStacks(sortLane(lane, out[lane], stack), stack);
  }
  return out;
}

/**
 * Pull each stacked task up beneath the task it sits on, when both are in the
 * same column, and record how deep it is.
 *
 * A stack reads bottom-up: the card at depth 0 is the one to deal with first.
 * A child whose parent is in another column stays where the sort put it.
 */
function nestStacks(rows, stack) {
  const here = new Map(rows.map((r) => [r.id, r]));
  const parentHere = (id) =>
    (stack.parentsOf.get(id) ?? []).map((p) => p.task).find((t) => here.has(t));
  const out = [];
  const placed = new Set();
  const place = (rec, depth) => {
    if (placed.has(rec.id)) return;
    placed.add(rec.id);
    rec.stackDepth = depth;
    out.push(rec);
    for (const child of stack.childrenOf.get(rec.id) ?? []) {
      if (here.has(child.task)) place(here.get(child.task), depth + 1);
    }
  };
  for (const rec of rows) if (!parentHere(rec.id)) place(rec, 0);
  // A cycle cannot happen on GitHub, but a hand-edited record could fake one.
  for (const rec of rows) place(rec, 0);
  return out;
}

/** Every reason this task is in the `mine` column, for the card's badges. */
const PRIORITY_NAMES = ['urgent', 'high', 'medium', 'low'];
const PRIORITY_LABEL = /^priority:\s*(critical|urgent|high|medium|low)$/i;

/**
 * What a task's refs say about it as a whole.
 *
 * Priority is the most pressing one any ref carries: Linear's own field, or a
 * GitHub `priority:` label. Labels are everything else, from both, once each.
 * Projects are Linear's.
 */
function rollup(front) {
  let rank = 0;
  const labels = new Map();
  const projects = new Set();
  for (const r of front?.refs ?? []) {
    // What somebody else's issue is labelled says nothing about this task.
    if (r.beyond || r.unresolved) continue;
    if (r.priority >= 1 && r.priority <= 4) rank = rank ? Math.min(rank, r.priority) : r.priority;
    if (r.project) projects.add(r.project);
    for (const name of r.labels ?? []) {
      const p = PRIORITY_LABEL.exec(name);
      if (p) {
        const word = p[1].toLowerCase() === 'critical' ? 'urgent' : p[1].toLowerCase();
        const at = PRIORITY_NAMES.indexOf(word) + 1;
        rank = rank ? Math.min(rank, at) : at;
      } else if (!labels.has(name.toLowerCase())) {
        labels.set(name.toLowerCase(), name);
      }
    }
  }
  return {
    priority: rank ? { rank, name: PRIORITY_NAMES[rank - 1] } : null,
    projects: [...projects].sort(),
    labels: [...labels.values()].sort((a, b) => a.localeCompare(b)),
  };
}

/**
 * Why a task is where it is, as short lines.
 *
 * The terminal wants all of them. The board does not: each PR row there already
 * shows that PR's CI, review and merge state as chips, so repeating them as
 * badges says everything twice. `beyondRows` keeps only what a row cannot show.
 */
function reasonsOf(front, stack = NO_STACK, { beyondRows = false } = {}) {
  const out = [];
  if (!front) return ['unparseable record'];
  const hold = holdOf(front);
  if (hold) out.push(`held: waiting on the community${hold.note ? ` — ${hold.note}` : ''}`);
  else if (front.hold) out.push('the hold lapsed: the branch moved');
  if (front.status === 'needs-input') out.push('agent is waiting on you');
  if (front.status === 'failed')
    out.push(`agent failed${front.note ? ` — ${front.note}` : ''}`);
  for (const r of prRefs(front).filter(OPEN_PR)) {
    const at = r.ref.replace(/^github:/, '') + (r.theirs && r.author ? ` (@${r.author})` : '');
    if (beyondRows) {
      // A row shows "changes · pushed" but not whose review it was. That it was
      // yours is the whole reason the card came back to you.
      if (REREVIEW_PR(r)) out.push(`${at} pushed since your review — look again`);
      continue;
    }
    const under = stack.baseOf.get(r.ref)?.replace(/^github:/, '');
    if (r.mergeable === 'CONFLICTING' || r.mergeStateStatus === 'DIRTY') {
      out.push(`${at} conflicts with ${under ?? 'its base'}`);
    } else if (r.mergeStateStatus === 'BEHIND') {
      out.push(under ? `${at} needs restacking on ${under}` : `${at} is behind its base`);
    }
    if (r.ci === 'failing') out.push(`${at} CI failed`);
    if (r.reviewDecision === 'CHANGES_REQUESTED') {
      // Before a push the request is the author's to answer. After one it is
      // the reviewer's to look again, and the card should say which.
      if (!r.pushedSinceReview) out.push(`${at} has changes requested`);
      else if (!r.theirs) out.push(`${at} changes pushed, waiting on a re-review`);
      else if (r.changesRequestedByMe) out.push(`${at} pushed since your review — look again`);
      else out.push(`${at} pushed since review, waiting on the reviewer`);
    }
    if (r.reviewDecision === 'APPROVED') {
      out.push(
        under
          ? `${at} is approved, waiting on ${under} under it`
          : BROKEN_PR(r)
            ? `${at} is approved but cannot land yet`
            : r.ci === 'pending'
              ? `${at} is approved, waiting on CI`
            : `${at} is approved and can land`
      );
    }
  }
  return out;
}

module.exports = {
  DIR,
  TASKS,
  DONE,
  EVENTS,
  LIVE,
  TERMINAL,
  STATUSES,
  ensureDirs,
  filePath,
  findFile,
  parse,
  render,
  journal,
  read,
  write,
  list,
  findByRefs,
  blankTask,
  refKeys,
  prRefs,
  issueRefs,
  LANES,
  laneOf,
  holdOf,
  holdFor,
  stackIndex,
  urgencyOf,
  sortLane,
  lanes,
  reasonsOf,
  rollup,
  now,
};
