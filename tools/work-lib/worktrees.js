'use strict';

/**
 * Where a task's work happens on disk, and tidying it away afterwards.
 *
 * A worker gets its own git worktree, cut from the remote base, so it never
 * touches the checkout a person is working in. The worktree is worth keeping
 * while the PR is open, for review feedback and rebases, and is removed once
 * the task is done.
 */

const fs = require('fs');
const path = require('path');
const os = require('os');
const { execFileSync } = require('child_process');

const store = require('./store');

const DEFAULT_REPO = process.env.WORK_DEFAULT_REPO ?? 'nrwl/nx';

/**
 * The main checkout of a task's repo. `WORK_CHECKOUTS` maps `owner/repo` to a
 * path; the fallback is `~/repos/<repo>`. Null when there is none.
 */
function checkoutOf(front) {
  const ref = (front?.refs ?? []).map((r) => r.ref).find((r) => r.startsWith('github:'));
  const slug = ref ? ref.slice('github:'.length).split('#')[0] : DEFAULT_REPO;
  let configured = {};
  try {
    configured = JSON.parse(process.env.WORK_CHECKOUTS ?? '{}');
  } catch {
    return { slug, dir: null, problem: 'WORK_CHECKOUTS is not valid JSON' };
  }
  const dir =
    configured[slug] ??
    path.join(process.env.WORK_REPOS_DIR ?? path.join(os.homedir(), 'repos'), slug.split('/')[1]);
  if (!fs.existsSync(path.join(dir, '.git'))) {
    return {
      slug,
      dir: null,
      problem: `no checkout of ${slug} at ${dir} — set WORK_CHECKOUTS='{"${slug}":"/path"}'`,
    };
  }
  return { slug, dir, problem: null };
}

const git = (cwd, args) =>
  execFileSync('git', args, { cwd, encoding: 'utf-8', stdio: ['ignore', 'pipe', 'pipe'] }).trim();

const tryGit = (cwd, args) => {
  try {
    return { ok: true, out: git(cwd, args) };
  } catch (err) {
    return { ok: false, out: String(err.stderr ?? err.message).trim() };
  }
};

/**
 * A worktree for one issue, cut from the remote base, ready to work in.
 *
 * It branches from the remote base and never from local HEAD, which would
 * carry whatever the checkout happens to be on into the PR. A worktree left by
 * an earlier attempt is reused when it is still on the issue's branch.
 */
function provision({ checkout, worktree, branch, base }) {
  const fetched = tryGit(checkout, ['fetch', 'origin', base.replace(/^origin\//, '')]);
  if (!fetched.ok) return { problem: `git fetch failed: ${fetched.out}` };

  if (fs.existsSync(worktree)) {
    const head = tryGit(worktree, ['rev-parse', '--abbrev-ref', 'HEAD']);
    if (head.ok && head.out === branch) return { worktree, reused: true };
    return { problem: `${worktree} exists but is not on ${branch}` };
  }

  fs.mkdirSync(path.dirname(worktree), { recursive: true });
  const added = tryGit(checkout, ['worktree', 'add', '-b', branch, worktree, base]);
  if (!added.ok) return { problem: `git worktree add failed: ${added.out}` };

  // A fresh worktree has no node_modules, so nothing in it can run. Link the
  // checkout's in rather than installing a second copy.
  for (const rel of ['node_modules', path.join('packages', 'nx', 'node_modules')]) {
    const donor = path.join(checkout, rel);
    const link = path.join(worktree, rel);
    if (!fs.existsSync(donor) || fs.existsSync(link)) continue;
    fs.mkdirSync(path.dirname(link), { recursive: true });
    fs.symlinkSync(donor, link, 'dir');
  }
  return { worktree, reused: false };
}

/** The branch a repo's PRs target: its remote HEAD, or master when that is unset. */
function baseOf(checkout) {
  if (process.env.ISSUE_BASE_REF) return process.env.ISSUE_BASE_REF;
  const head = tryGit(checkout, ['symbolic-ref', '--short', 'refs/remotes/origin/HEAD']);
  return head.ok ? head.out : 'origin/master';
}

/** The linked worktrees git knows about for a checkout, never the main one. */
function linkedWorktrees(checkout) {
  const blocks = git(checkout, ['worktree', 'list', '--porcelain']).split('\n\n');
  return blocks
    .slice(1)
    .map((b) => b.match(/^worktree (.+)$/m)?.[1])
    .filter(Boolean)
    // Git keeps listing a worktree whose directory was deleted by hand until it
    // is pruned. There is nothing to resolve for one of those.
    .map((p) => (fs.existsSync(p) ? fs.realpathSync(p) : p));
}

/** Tasks that are finished and still have a worktree recorded. */
function finished(records) {
  return records.filter(
    (rec) => rec.front?.worktree && store.laneOf(rec.front) === 'done'
  );
}

/**
 * Remove one finished task's worktree, and its branch when that is safe.
 *
 * Nothing here is forced. A worktree with uncommitted or untracked work is
 * left alone and reported, because the only copy of that work is in it. The
 * path has to be one git itself lists as a linked worktree of the task's
 * checkout, so a hand-edited record cannot point this at the main checkout or
 * at an arbitrary directory.
 */
function cleanup(rec, { dryRun = false } = {}) {
  const front = rec.front;
  const wt = front.worktree;
  const { dir: checkout, problem } = checkoutOf(front);
  if (!checkout) return { id: rec.id, worktree: wt, removed: false, why: problem };

  if (!fs.existsSync(wt)) {
    if (!dryRun) tryGit(checkout, ['worktree', 'prune']);
    return { id: rec.id, worktree: wt, removed: true, why: 'already gone', forget: true };
  }

  const real = fs.realpathSync(wt);
  if (!linkedWorktrees(checkout).includes(real)) {
    return { id: rec.id, worktree: wt, removed: false, why: 'not a linked worktree of its checkout' };
  }

  // The driver links node_modules in from the main checkout. They are not the
  // worker's files, and they would make the tree look unclean.
  const links = ['node_modules', path.join('packages', 'nx', 'node_modules')]
    .map((rel) => path.join(real, rel))
    .filter((p) => fs.existsSync(p) && fs.lstatSync(p).isSymbolicLink());

  const dirty = git(real, ['status', '--porcelain'])
    .split('\n')
    .filter((line) => line && !links.some((l) => line.slice(3).replace(/\/$/, '') === path.relative(real, l)));
  if (dirty.length) {
    return {
      id: rec.id,
      worktree: wt,
      removed: false,
      why: `${dirty.length} uncommitted change(s) left in it`,
    };
  }
  if (dryRun) return { id: rec.id, worktree: wt, removed: false, why: 'would remove', would: true };

  for (const link of links) fs.unlinkSync(link);
  const gone = tryGit(checkout, ['worktree', 'remove', real]);
  if (!gone.ok) return { id: rec.id, worktree: wt, removed: false, why: gone.out };

  // `-d` only deletes a branch git can see is merged. A squash merge is not
  // visible that way, so a branch whose PR GitHub reports merged is deleted
  // outright; anything else that `-d` refuses is kept.
  let branch = null;
  if (front.branch) {
    const merged = store.prRefs(front).some((r) => r.state === 'merged');
    const soft = tryGit(checkout, ['branch', '-d', front.branch]);
    if (soft.ok) branch = 'deleted';
    else if (merged && tryGit(checkout, ['branch', '-D', front.branch]).ok) branch = 'deleted';
    else branch = 'kept';
  }
  return { id: rec.id, worktree: wt, removed: true, branch, forget: true };
}

/** Clean every finished task, and drop the worktree from records that lost it. */
function sweep({ dryRun = false } = {}) {
  const results = [];
  for (const rec of finished(store.list({ includeDone: true }))) {
    // One record that cannot be cleaned up must not stop the rest.
    let result;
    try {
      result = cleanup(rec, { dryRun });
    } catch (err) {
      result = { id: rec.id, worktree: rec.front.worktree, removed: false, why: err.message };
    }
    results.push(result);
    if (result.forget && !dryRun) {
      const front = { ...rec.front };
      delete front.worktree;
      front.updated = store.now();
      store.write(rec.id, front, rec.body);
    }
  }
  return results;
}

module.exports = { provision, baseOf, checkoutOf, linkedWorktrees, finished, cleanup, sweep };
