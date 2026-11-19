'use strict';

/**
 * Folding a scan into the store.
 *
 * A scan sees refs and the provider's records linking them; the store already
 * holds tasks with ids an agent may be mid-flight against. Reconciling the two
 * is the part that must not churn: a task's id is assigned once and never
 * recomputed, because a branch, a worktree and a Polygraph session are all named
 * after it.
 */

const { sameRef, taskIdOf, anchorRef } = require('./refs');

/**
 * What to do with each scanned component.
 *
 * A component overlapping two existing tasks is the interesting case. It means
 * the provider has since recorded a link that was not there when both were
 * filed — the exact situation that produced four overlapping tasks for one job
 * before anything could see it. The older task wins, because that is the id
 * anything already in flight is using.
 */
function plan(components, existing) {
  const create = [];
  const update = [];
  const merge = [];

  const liveTasks = existing.filter((t) => t.front);

  for (const refs of components) {
    const keys = refs.map((r) => r.ref);
    const hits = liveTasks.filter((t) =>
      (t.front.refs ?? []).some((m) => keys.some((k) => sameRef(k, m.ref)))
    );

    if (hits.length === 0) {
      create.push({ id: taskIdOf(refs), refs });
      continue;
    }

    const ordered = [...hits].sort(
      (a, b) =>
        String(a.front.created ?? '').localeCompare(
          String(b.front.created ?? '')
        ) || a.id.localeCompare(b.id)
    );
    const keep = ordered[0];
    const folded = ordered.slice(1);

    update.push({ id: keep.id, refs, existing: keep });
    for (const loser of folded)
      merge.push({ into: keep.id, from: loser.id, loser });
  }

  return { create, update, merge };
}

/**
 * The ref list a task should carry after a scan.
 *
 * Scanned facts win on state, because they came from the provider this minute.
 * Everything the store knows and the scan does not — a ref an agent attached by
 * hand, a PR the search did not cover — is kept rather than dropped, so a
 * narrower scan never erases a wider one.
 */
function mergeRefs(stored = [], scanned = []) {
  const out = [];
  const seen = new Set();

  for (const s of scanned) {
    const prior = stored.find((p) => sameRef(p.ref, s.ref));
    out.push(prior ? { ...prior, ...s } : { ...s });
    seen.add(s.ref.toLowerCase());
  }
  for (const p of stored) {
    if (!seen.has(p.ref.toLowerCase())) out.push(p);
  }

  return out.sort(
    (a, b) =>
      (a.kind === b.kind ? 0 : a.kind === 'issue' ? -1 : 1) ||
      a.ref.localeCompare(b.ref)
  );
}

module.exports = { plan, mergeRefs, anchorRef };
