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

const OPEN_PR = (r) => r.state === 'open' || r.state === 'draft';

/**
 * The board's columns, left to right, then the two lanes that are not columns.
 *
 * A lane is computed from the refs, never stored, so a card cannot be dragged
 * from one to another — the column is a readout of PR and agent state. Moving a
 * card means changing that state, which the per-card actions do.
 */
const LANES = ['todo', 'active', 'mine', 'review', 'done', 'broken'];

const BLOCKED_PR = (r) =>
  r.mergeable === 'CONFLICTING' ||
  r.mergeStateStatus === 'DIRTY' ||
  r.mergeStateStatus === 'BEHIND' ||
  r.ci === 'failing' ||
  r.reviewDecision === 'CHANGES_REQUESTED';

/**
 * Which column a task belongs in.
 *
 * `mine` is the only lane that is a to-do list. The split matters because a PR
 * sitting on a red check and a PR sitting on a reviewer look identical in a flat
 * table and need opposite things from you.
 */
function laneOf(front) {
  if (!front) return 'broken';
  if (TERMINAL.includes(front.status)) return 'done';

  const prs = prRefs(front);
  const open = prs.filter(OPEN_PR);

  if (front.status === 'needs-input' || front.status === 'failed')
    return 'mine';
  if (open.some(BLOCKED_PR)) return 'mine';

  if (open.some((r) => r.ci === 'pending')) return 'active';
  if (front.status === 'running' || front.status === 'queued') return 'active';

  // Approved beats unreviewed. An approved PR is yours to land, and a sibling
  // still waiting on a reviewer must not hide that from you.
  if (open.some((r) => r.reviewDecision === 'APPROVED')) return 'mine';
  if (open.length) return 'review';

  if (
    prs.length &&
    !open.length &&
    issueRefs(front).every((r) => r.state !== 'open')
  ) {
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
function urgencyOf(front) {
  if (!front) return 9;
  if (front.status === 'needs-input') return 0;
  if (front.status === 'failed') return 1;
  const open = prRefs(front).filter(OPEN_PR);
  if (open.some((r) => r.reviewDecision === 'APPROVED')) return 2;
  if (open.some((r) => r.reviewDecision === 'CHANGES_REQUESTED')) return 3;
  if (open.some((r) => r.ci === 'failing')) return 4;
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
function sortLane(lane, rows) {
  const out = [...rows];
  if (lane === 'mine') {
    out.sort(
      (a, b) =>
        urgencyOf(a.front) - urgencyOf(b.front) || stampOf(b) - stampOf(a)
    );
  } else if (lane === 'review') {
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
function lanes(rows) {
  const out = Object.fromEntries(LANES.map((l) => [l, []]));
  for (const rec of rows) (out[laneOf(rec.front)] ??= []).push(rec);
  for (const lane of LANES) out[lane] = sortLane(lane, out[lane]);
  return out;
}

/** Every reason this task is in the `mine` column, for the card's badges. */
function reasonsOf(front) {
  const out = [];
  if (!front) return ['unparseable record'];
  if (front.status === 'needs-input') out.push('agent is waiting on you');
  if (front.status === 'failed')
    out.push(`agent failed${front.note ? ` — ${front.note}` : ''}`);
  for (const r of prRefs(front).filter(OPEN_PR)) {
    const at = r.ref.replace(/^github:/, '');
    if (r.mergeable === 'CONFLICTING' || r.mergeStateStatus === 'DIRTY') {
      out.push(`${at} conflicts with its base`);
    } else if (r.mergeStateStatus === 'BEHIND') {
      out.push(`${at} is behind its base`);
    }
    if (r.ci === 'failing') out.push(`${at} CI is red`);
    if (r.reviewDecision === 'CHANGES_REQUESTED')
      out.push(`${at} has changes requested`);
    if (r.reviewDecision === 'APPROVED')
      out.push(`${at} is approved and can land`);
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
  urgencyOf,
  sortLane,
  lanes,
  reasonsOf,
  now,
};
