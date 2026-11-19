'use strict';

/**
 * Refs and correlation — the half of the store with real logic.
 *
 * A ref is `<adapter>:<id>`, e.g. `github:nrwl/nx#36629` or `linear:NXC-4730`.
 * The id grammar belongs to the provider, so `nrwl/nx#36629` addresses an issue
 * and a pull request identically and nothing in the string says which. Kind is
 * derived from the URL and never from the ref.
 */

const GH_URL =
  /github\.com\/([\w.-]+)\/([\w.-]+)\/(issues|pull|discussions)\/(\d+)/i;
const LINEAR_URL = /linear\.app\/[\w-]+\/issue\/([A-Za-z][A-Za-z0-9]*-\d+)/i;

const KINDS = ['issue', 'pr'];

/**
 * The ref a URL addresses, with its kind. `/pull/` is the only thing that
 * distinguishes a PR from an issue, which is why a bare number is never
 * classified.
 */
function refOfUrl(url) {
  if (typeof url !== 'string') return null;
  const lin = url.match(LINEAR_URL);
  if (lin) {
    return {
      ref: `linear:${lin[1].toUpperCase()}`,
      kind: 'issue',
      url,
    };
  }
  const gh = url.match(GH_URL);
  if (gh) {
    const [, owner, repo, segment, number] = gh;
    if (segment.toLowerCase() === 'discussions') return null;
    return {
      ref: `github:${owner}/${repo}#${number}`,
      kind: segment.toLowerCase() === 'pull' ? 'pr' : 'issue',
      url,
    };
  }
  return null;
}

/** Split a ref into its adapter and provider id. Null if it is not a ref. */
function parseRef(ref) {
  if (typeof ref !== 'string') return null;
  const at = ref.indexOf(':');
  if (at <= 0) return null;
  const adapter = ref.slice(0, at);
  const id = ref.slice(at + 1);
  if (!id) return null;
  if (adapter !== 'github' && adapter !== 'linear') return null;
  return { adapter, id };
}

/** Compare refs case-insensitively — Linear uppercases, GitHub does not. */
function sameRef(a, b) {
  return typeof a === 'string' && typeof b === 'string'
    ? a.toLowerCase() === b.toLowerCase()
    : false;
}

/** A filesystem-safe slug for a ref, used to build a task id. */
function slugOfRef(ref) {
  return String(ref)
    .replace(/^[a-z]+:/i, '')
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-+|-+$/g, '');
}

/**
 * The ref a task is named after. An issue beats a pull request, because the
 * issue is the thing that outlives the attempts at it; within a kind the
 * lowest-sorting ref wins so the choice does not depend on scan order.
 */
function anchorRef(refs) {
  const live = refs.filter((r) => r && r.ref);
  if (!live.length) return null;
  const issues = live.filter((r) => r.kind === 'issue');
  const pool = issues.length ? issues : live;
  return [...pool].sort((a, b) => a.ref.localeCompare(b.ref))[0].ref;
}

function taskIdOf(refs) {
  const anchor = anchorRef(refs);
  return anchor ? `t-${slugOfRef(anchor)}` : null;
}

/** A PR that still speaks for the issues it says it fixes. A closed one does not. */
const CLAIMS = ['open', 'draft', 'merged'];

/**
 * Sort scanned items into pieces of work.
 *
 * A pull request is always its own piece of work. Two PRs are never joined,
 * however many issues or tickets they share. An issue or ticket stands alone
 * until a PR claims to fix it; from then on it is a reference on that PR's
 * task, and on every other PR's task that claims it too.
 *
 * `edges` are pairs the provider itself recorded (`closingIssuesReferences`, a
 * Linear attachment), never a guess from a body. A closed, unmerged PR claims
 * nothing and stays as history on the issue it was for. A ref an edge names that the
 * scan never fetched rides along as a reference and links nothing further;
 * `beyond` holds what a lookup learned about those, so they can be shown as what
 * they are.
 */
function groupWork(items, edges, beyond = []) {
  const key = (r) => r.toLowerCase();
  const byKey = new Map();
  for (const it of items) byKey.set(key(it.ref), it);
  // Looked up only to say what they are. They are not yours, so they are
  // never work by themselves and link nothing further.
  const known = new Map();
  for (const it of beyond) if (!byKey.has(key(it.ref))) known.set(key(it.ref), it);

  const named = new Map();
  const next = new Map();
  const link = (a, b) => {
    if (!next.has(key(a))) next.set(key(a), new Set());
    next.get(key(a)).add(key(b));
    if (!named.has(key(a))) named.set(key(a), a);
  };
  for (const [a, b] of edges) {
    link(a, b);
    link(b, a);
  }

  const isPr = (k) => byKey.get(k)?.kind === 'pr';
  const itemOf = (k) =>
    byKey.get(k) ??
    (known.has(k) ? { ...known.get(k), beyond: true } : null) ?? {
      ref: named.get(k),
      // Never fetched, so its kind is only what the linking record implied.
      kind: named.get(k).includes('#') ? 'pr' : 'issue',
      unresolved: true,
    };

  /** Everything reachable from `start` without passing through a pull request. */
  const reach = (start) => {
    const seen = new Set([start]);
    const queue = [start];
    while (queue.length) {
      const at = queue.shift();
      // Only a fetched issue or ticket carries the walk onward.
      if (at !== start && (!byKey.has(at) || isPr(at))) continue;
      for (const k of next.get(at) ?? []) {
        if (seen.has(k) || (byKey.has(k) && isPr(k))) continue;
        seen.add(k);
        queue.push(k);
      }
    }
    return seen;
  };

  const groups = [];
  const claimed = new Set();
  const spent = [];
  for (const [k, it] of byKey) {
    if (it.kind !== 'pr') continue;
    if (!CLAIMS.includes(it.state)) {
      spent.push(k);
      continue;
    }
    // Another PR is never a reference on this one, even one the sweep only
    // looked up: a ticket listing two PRs does not make one part of the other.
    const members = [...reach(k)].filter((m) => m === k || known.get(m)?.kind !== 'pr');
    for (const m of members) if (m !== k) claimed.add(m);
    groups.push(members);
  }

  // What no PR claims: issues and tickets, joined only to each other.
  const placed = new Set();
  for (const [k, it] of byKey) {
    if (it.kind === 'pr' || claimed.has(k) || placed.has(k)) continue;
    const members = [...reach(k)].filter((m) => !claimed.has(m));
    for (const m of members) placed.add(m);
    groups.push(members);
  }

  // A closed PR is history. It stays on whatever holds the issue it was for,
  // and is only a piece of work by itself when nothing does.
  for (const k of spent) {
    const homes = groups.filter((g) => g.some((m) => next.get(k)?.has(m) && byKey.has(m)));
    if (homes.length) for (const g of homes) g.push(k);
    else groups.push([k]);
  }

  return groups
    .map((members) => members.map(itemOf).sort((x, y) => x.ref.localeCompare(y.ref)))
    .sort((x, y) => x[0].ref.localeCompare(y[0].ref));
}

module.exports = {
  KINDS,
  refOfUrl,
  parseRef,
  sameRef,
  slugOfRef,
  anchorRef,
  taskIdOf,
  groupWork,
};
