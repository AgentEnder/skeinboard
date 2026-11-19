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

const TERMINAL = ['not-reproducible', 'done', 'dismissed'];

const FOLD_NOTE = 'merged into ';

/** A record an earlier sweep folded away, as opposed to one a person closed. */
const wasFolded = (t) =>
  t.front.status === 'dismissed' && String(t.front.note ?? '').startsWith(FOLD_NOTE);

/**
 * Match each piece of scanned work to the task that already holds it.
 *
 * Pieces of work can share an issue now, so more than one may want the same
 * task. Every (work, task) pair that shares a ref is scored and the best pairs
 * are taken first, one task per piece of work:
 *
 *   - the task is named after this work's anchor ref (its issue, if it has one)
 *   - the task is named after this work's own PR
 *   - the task already holds this work's PR
 *   - the PR is yours; then the older task
 *
 * Work left without a task gets a new one. A live task left without work, whose
 * refs all moved onto other tasks, is folded into the one that took the most.
 */
function plan(components, existing) {
  const create = [];
  const update = [];
  const merge = [];

  const tasks = existing.filter((t) => t.front);
  const holds = (t, ref) => (t.front.refs ?? []).some((m) => sameRef(m.ref, ref));
  const prOf = (refs) => refs.find((r) => r.kind === 'pr' && !r.unresolved);

  const pairs = [];
  components.forEach((refs, c) => {
    const pr = prOf(refs);
    const anchorId = taskIdOf(refs);
    const prId = pr ? taskIdOf([pr]) : null;
    for (const t of tasks) {
      const shared = refs.filter((r) => holds(t, r.ref)).length;
      if (!shared) continue;
      let score = shared / 100;
      if (t.id === anchorId) score += 8;
      if (prId && t.id === prId) score += 6;
      if (pr && holds(t, pr.ref)) score += 2;
      if (pr && !pr.theirs) score += 0.5;
      pairs.push({ c, t, score });
    }
  });
  pairs.sort(
    (a, b) =>
      b.score - a.score ||
      String(a.t.front.created ?? '').localeCompare(String(b.t.front.created ?? '')) ||
      a.t.id.localeCompare(b.t.id) ||
      a.c - b.c
  );

  const homeOf = new Map();
  const taken = new Map();
  for (const { c, t } of pairs) {
    if (homeOf.has(c) || taken.has(t.id)) continue;
    homeOf.set(c, t);
    taken.set(t.id, c);
  }

  const used = new Set(existing.map((t) => t.id));
  components.forEach((refs, c) => {
    const home = homeOf.get(c);
    if (home) {
      update.push({ id: home.id, refs, existing: home, revive: wasFolded(home) });
      return;
    }
    const pr = prOf(refs);
    const id = [taskIdOf(refs), pr && taskIdOf([pr])].find((x) => x && !used.has(x));
    if (!id) return;
    used.add(id);
    create.push({ id, refs });
    homeOf.set(c, { id });
  });

  const scanned = new Set(components.flat().map((r) => r.ref.toLowerCase()));
  for (const t of tasks) {
    if (taken.has(t.id) || TERMINAL.includes(t.front.status)) continue;
    const mine = t.front.refs ?? [];
    if (!mine.length || !mine.every((m) => scanned.has(m.ref.toLowerCase()))) continue;
    const best = pairs.find((p) => p.t.id === t.id);
    const into = best && homeOf.get(best.c)?.id;
    if (into && into !== t.id) merge.push({ into, from: t.id, loser: t });
  }

  return { create, update, merge };
}

/**
 * Stored refs a task should let go of.
 *
 * A ref this sweep saw and placed on other work no longer belongs here: a
 * second PR that used to share the task, or an issue a PR has since claimed.
 * A ref the sweep did not see is kept, because a narrower scan must never
 * erase what a wider one, or a person, attached.
 */
function releaseRefs(stored = [], component = [], scannedRefs = new Set()) {
  const here = new Set(component.map((r) => r.ref.toLowerCase()));
  return stored.filter((r) => here.has(r.ref.toLowerCase()) || !scannedRefs.has(r.ref.toLowerCase()));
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

module.exports = { plan, mergeRefs, releaseRefs, anchorRef };
