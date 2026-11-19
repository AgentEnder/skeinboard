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

/**
 * Connected components over refs.
 *
 * `edges` are pairs that name one piece of work — a PR and the issue it closes,
 * a Linear ticket and an attached PR. Every pair comes from a RECORD the
 * provider keeps (`closingIssuesReferences`, a Linear attachment), never from a
 * regex over a body, because a guess here silently fuses two unrelated jobs.
 */
function correlate(refs, edges) {
  const parent = new Map();
  const key = (r) => r.toLowerCase();

  const add = (r) => {
    const k = key(r);
    if (!parent.has(k)) parent.set(k, k);
    return k;
  };
  const find = (k) => {
    let root = k;
    while (parent.get(root) !== root) root = parent.get(root);
    while (parent.get(k) !== root) {
      const next = parent.get(k);
      parent.set(k, root);
      k = next;
    }
    return root;
  };
  const union = (a, b) => {
    const ra = find(add(a));
    const rb = find(add(b));
    if (ra !== rb) parent.set(rb, ra);
  };

  for (const r of refs) add(r);
  for (const [a, b] of edges) {
    // An edge to a ref the scan never saw still joins: it is evidence of work
    // that exists, and dropping it would split a task on a pagination boundary.
    union(a, b);
  }

  const groups = new Map();
  for (const k of parent.keys()) {
    const root = find(k);
    if (!groups.has(root)) groups.set(root, []);
    groups.get(root).push(k);
  }

  const original = new Map();
  for (const r of refs) if (!original.has(key(r))) original.set(key(r), r);
  for (const [a, b] of edges) {
    if (!original.has(key(a))) original.set(key(a), a);
    if (!original.has(key(b))) original.set(key(b), b);
  }

  return [...groups.values()]
    .map((members) => members.map((k) => original.get(k)).sort())
    .sort((a, b) => a[0].localeCompare(b[0]));
}

module.exports = {
  KINDS,
  refOfUrl,
  parseRef,
  sameRef,
  slugOfRef,
  anchorRef,
  taskIdOf,
  correlate,
};
