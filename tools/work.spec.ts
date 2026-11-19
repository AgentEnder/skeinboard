/**
 * Integration tests for the work CLI, driven as a subprocess against a throwaway
 * store. Covers the paths an agent or a skill actually takes.
 * Run: npx tsx .claude/tools/work.spec.ts
 */
import { spawnSync } from 'node:child_process';
import * as fs from 'node:fs';
import * as os from 'node:os';
import * as path from 'node:path';

const CLI = path.join(__dirname, 'work');
const DIR = fs.mkdtempSync(path.join(os.tmpdir(), 'work-spec-'));

let failures = 0;
function check(label: string, actual: unknown, expected: unknown) {
  const a = JSON.stringify(actual);
  const e = JSON.stringify(expected);
  if (a !== e) {
    failures++;
    console.log(`  FAIL ${label}\n    expected ${e}\n    actual   ${a}`);
  } else console.log(`  ok   ${label}`);
}

// herdr is pointed at a binary that does not exist, so no test can create a
// real tab and the spawn path is exercised as the refusal it must be.
function work(...args: string[]) {
  const r = spawnSync(CLI, args, {
    encoding: 'utf-8',
    env: {
      ...process.env,
      NX_WORK_DIR: DIR,
      WORK_DEFAULT_REPO: 'nrwl/nx',
      WORK_HERDR_BIN: '/nonexistent/herdr',
    },
  });
  return {
    code: r.status ?? 1,
    out: (r.stdout ?? '').trim(),
    err: (r.stderr ?? '').trim(),
  };
}
const json = (...args: string[]) =>
  JSON.parse(work(...args, '--json').out || 'null');

const ISSUE = 'https://github.com/nrwl/nx/issues/36629';
const PR = 'https://github.com/nrwl/nx/pull/37730';
const TICKET = 'https://linear.app/nxdev/issue/NXC-4730/fix-it';

console.log('new');
check(
  'creates a task from an issue URL',
  work('new', ISSUE, '--title', 'a bug').code,
  0
);
check(
  'the id is derived from the ref',
  json('show', 't-nrwl-nx-36629').id,
  't-nrwl-nx-36629'
);
check(
  'refuses a ref already held',
  work('new', ISSUE).out.includes('already holds'),
  true
);
check('rejects a non-ref URL', work('new', 'https://example.com/x').code, 1);

console.log('\nattach');
check('attaches a linear ticket', work('attach', '36629', TICKET).code, 0);
check('attaches a pr', work('attach', '36629', PR).code, 0);
check('all three refs on one task', json('show', '36629').refs.length, 3);
check(
  'kind comes from the url, not the number',
  json('show', '36629').refs.map((r: any) => r.kind),
  ['issue', 'issue', 'pr']
);

console.log('\nref resolution');
check(
  'bare issue number resolves',
  json('show', '36629').id,
  't-nrwl-nx-36629'
);
check(
  'owner/repo#n resolves',
  json('show', 'nrwl/nx#37730').id,
  't-nrwl-nx-36629'
);
check(
  'a pr url resolves to the issue task',
  json('show', PR).id,
  't-nrwl-nx-36629'
);
check('a linear key resolves', json('show', 'NXC-4730').id, 't-nrwl-nx-36629');
check('an unheld ref is an error', work('show', '99999').code, 1);

console.log('\nstatus and archival');
check(
  'set moves the lifecycle',
  work('set', '36629', 'running').out.includes('running'),
  true
);
check('an unknown status is refused', work('set', '36629', 'bogus').code, 1);
check('live listing finds it', json('list').length, 1);
check(
  'a terminal status archives',
  work('set', '36629', 'done').out.includes('archived'),
  true
);
check('and leaves the live list', json('list').length, 0);
check('but --all still finds it', json('list', '--all').length, 1);
check(
  'the file actually moved',
  fs.existsSync(path.join(DIR, 'tasks', '.done', 't-nrwl-nx-36629.md')),
  true
);
check('reviving it moves it back', work('set', '36629', 'pr-open').code, 0);
check(
  'back in the live dir',
  fs.existsSync(path.join(DIR, 'tasks', 't-nrwl-nx-36629.md')),
  true
);

console.log('\nfields and notes');
check(
  'field sets a known key',
  work('field', '36629', '--branch', 'fix/x').code,
  0
);
check('and it reads back', json('show', '36629').branch, 'fix/x');
check(
  'an unknown field is refused',
  work('field', '36629', '--nope', 'x').code,
  1
);
check(
  'note appends to the body',
  work('note', '36629', 'found', 'the', 'cause').code,
  0
);
check(
  'and the body carries it',
  json('show', '36629').body.includes('found the cause'),
  true
);

console.log('\ndetach');
check('detach drops a ref', work('detach', '36629', 'linear:NXC-4730').code, 0);
check('leaving two', json('show', '36629').refs.length, 2);
check(
  'detaching an unheld ref errors',
  work('detach', '36629', 'linear:NOPE-1').code,
  1
);

console.log('\nlanes');
work('set', '36629', 'needs-input');
check('needs-input is yours', json('show', '36629').lane, 'mine');
check('board groups it', Object.keys(json('board')).includes('mine'), true);
check('board puts it in mine', json('board').mine.length, 1);
check('--lane filters the list', json('list', '--lane', 'mine').length, 1);
check('an unknown lane errors', work('list', '--lane', 'nope').code, 1);

console.log('\nstart and finish');
check(
  'start claims it and records the agent',
  work('start', '36629', '--agent', 'tab-3', '--branch', 'fix/36629').code,
  0
);
check('status is running', json('show', '36629').status, 'running');
check('the agent is recorded', json('show', '36629').agent, 'tab-3');
check('and when it started', Boolean(json('show', '36629').startedAt), true);
check('a running task is in flight', json('show', '36629').lane, 'active');
check(
  'finish attaches the pr it opened',
  work('finish', '36629', '--pr', 'https://github.com/nrwl/nx/pull/37884').code,
  0
);
check('and moves to pr-open', json('show', '36629').status, 'pr-open');
check(
  'the pr is now one of its refs',
  json('show', '36629').refs.some(
    (r: { ref: string }) => r.ref === 'github:nrwl/nx#37884'
  ),
  true
);
check(
  'finish refuses an issue URL where a pr belongs',
  work('finish', '36629', '--pr', 'https://github.com/nrwl/nx/issues/1').code,
  1
);

console.log('\nrequest queue');
check('nothing is queued yet', work('requests').out, 'no requests');
check('queue work on it', work('request', '36629', 'work').code, 0);
check('it shows up', json('requests').length, 1);
check('with the action', json('requests')[0].request.action, 'work');
check(
  'an unknown action is refused',
  work('request', '36629', 'explode').code,
  1
);
check('take claims it', work('take').out.startsWith('work '), true);
check(
  'and clears it so a second drainer sees nothing',
  work('requests').out,
  'no requests'
);
check('taking an empty queue is not an error', work('take').code, 0);
check(
  'start clears a pending request',
  (work('request', '36629', 'work'),
  work('start', '36629'),
  work('requests').out),
  'no requests'
);

console.log('\nwhat "work it" means for a task');
{
  const herdr = require('./work-lib/herdr');
  const openPr = (over = {}) => ({
    ref: 'github:nrwl/nx#9',
    kind: 'pr',
    state: 'open',
    url: 'https://github.com/nrwl/nx/pull/9',
    headRefName: 'fix/nine',
    ...over,
  });
  const issue = { ref: 'github:nrwl/nx#1', kind: 'issue', state: 'open' };
  const prompt = (refs: unknown[]) => herdr.promptFor('work', { id: 't-x', front: { refs } });

  check('an issue with nothing open is an issue job', herdr.jobFor({ refs: [issue] }), 'issue');
  check('a pr with a red check is a CI job', herdr.jobFor({ refs: [openPr({ ci: 'failing' })] }), 'ci');
  check('and is not sent to the issue worker', prompt([openPr({ ci: 'failing' })]).startsWith('/work-assigned-issues'), false);
  check('the CI prompt names the pr', prompt([openPr({ ci: 'failing' })]).includes('https://github.com/nrwl/nx/pull/9'), true);
  check('and sends the agent to a worktree, not the checkout', prompt([openPr({ ci: 'failing' })]).includes('git worktree add ~/repos/worktrees/nx/pr-9 fix/nine'), true);
  check('changes requested is a review job', herdr.jobFor({ refs: [openPr({ reviewDecision: 'CHANGES_REQUESTED' })] }), 'review');
  check('unless they were already answered with a push', herdr.jobFor({ refs: [openPr({ reviewDecision: 'CHANGES_REQUESTED', pushedSinceReview: true })] }), 'pr');
  check('a closed pr leaves the issue as the job', herdr.jobFor({ refs: [issue, openPr({ state: 'closed' })] }), 'issue');
  let refused = '';
  try {
    prompt([openPr({ ci: 'failing', url: 'https://evil.example/x; rm -rf /' })]);
  } catch (err: any) {
    refused = err.message;
  }
  check('a pr url that is not a GitHub pr url never reaches a prompt', refused, 't-x has a pull request with no usable URL');
  check(
    'nor does a branch name that is not one',
    prompt([openPr({ ci: 'failing', headRefName: 'x; rm -rf /' })]).includes('rm -rf'),
    false
  );
}

console.log('\nmark ready');
{
  const bin = path.join(DIR, 'fake-gh');
  const log = path.join(DIR, 'gh-calls.log');
  fs.writeFileSync(bin, `#!/bin/sh\necho "$@" >> "${log}"\n`, { mode: 0o755 });
  const rec = path.join(DIR, 'tasks', 't-nrwl-nx-36629.md');
  const original = fs.readFileSync(rec, 'utf-8');
  const withPr = (extra: string) =>
    fs.writeFileSync(
      rec,
      original.replace(/\nrefs:\n/, `\nrefs:\n  - ref: github:nrwl/nx#777\n    kind: pr\n${extra}`)
    );
  const ready = (...args: string[]) => {
    const r = spawnSync(CLI, ['ready', '36629', ...args], {
      encoding: 'utf-8',
      env: { ...process.env, NX_WORK_DIR: DIR, WORK_DEFAULT_REPO: 'nrwl/nx', WORK_GH_BIN: bin },
    });
    return { code: r.status, out: (r.stdout ?? '').trim(), err: (r.stderr ?? '').trim() };
  };
  const calls = () => (fs.existsSync(log) ? fs.readFileSync(log, 'utf-8').trim() : '');

  withPr('    state: draft\n');
  check('a draft of yours is marked ready', ready('--pr', 'nrwl/nx#777').out, 'nrwl/nx#777 marked ready for review');
  check('by asking gh for exactly that pr', calls(), 'pr ready 777 --repo nrwl/nx');
  check(
    'and the record stops calling it a draft',
    json('show', '36629').refs.find((r: { ref: string }) => r.ref === 'github:nrwl/nx#777').state,
    'open'
  );

  fs.rmSync(log);
  withPr('    state: open\n');
  check('a pr that is not a draft is refused', ready('--pr', 'nrwl/nx#777').code, 1);
  withPr('    state: draft\n    theirs: true\n');
  check('somebody else\'s draft is refused', ready('--pr', 'nrwl/nx#777').code, 1);
  withPr('    state: draft\n');
  check('a pr the task does not hold is refused', ready('--pr', 'nrwl/nx#999').code, 1);
  check('and gh was never called for any of those', calls(), '');
  fs.writeFileSync(rec, original);
}

console.log('\nhold and release');
check('hold parks a task', work('hold', '36629', '--note', 'waiting on a repro').code, 0);
check('it moves to the community lane', json('show', '36629').lane, 'community');
check('release takes it back', work('release', '36629').code, 0);
check('and it leaves that lane', json('show', '36629').lane === 'community', false);
check('releasing something not held is an error', work('release', '36629').code, 1);

console.log('\ncheckout');
{
  const repos = fs.mkdtempSync(path.join(os.tmpdir(), 'work-repos-'));
  fs.mkdirSync(path.join(repos, 'nx', '.git'), { recursive: true });
  const run = (env: Record<string, string>) => {
    const r = spawnSync(CLI, ['checkout', '36629'], {
      encoding: 'utf-8',
      env: { ...process.env, NX_WORK_DIR: DIR, WORK_DEFAULT_REPO: 'nrwl/nx', ...env },
    });
    return { code: r.status, out: (r.stdout ?? '').trim(), err: (r.stderr ?? '').trim() };
  };
  check(
    'an agent starts in the checkout of the repo its task belongs to',
    run({ WORK_REPOS_DIR: repos }).out,
    path.join(repos, 'nx')
  );
  check(
    'a mapping overrides the default location',
    run({ WORK_CHECKOUTS: JSON.stringify({ 'nrwl/nx': path.join(repos, 'nx') }), WORK_REPOS_DIR: '/nope' }).out,
    path.join(repos, 'nx')
  );
  check('a repo with no checkout is an error, not a guess', run({ WORK_REPOS_DIR: '/nope' }).code, 1);
  fs.rmSync(repos, { recursive: true, force: true });
}

console.log('\nneeds-rebase');
check(
  'a clean pr needs nothing',
  work('needs-rebase').out,
  'nothing needs a rebase'
);
const rec = path.join(DIR, 'tasks', 't-nrwl-nx-36629.md');
fs.writeFileSync(
  rec,
  fs
    .readFileSync(rec, 'utf-8')
    .replace(
      '  - ref: github:nrwl/nx#37730',
      '  - ref: github:nrwl/nx#37730\n    mergeStateStatus: BEHIND'
    )
);
check('a behind pr is reported', json('needs-rebase')[0].why, 'behind');
check('and names the pr', json('needs-rebase')[0].pr, 'nrwl/nx#37730');

console.log('\nherdr prompts');
const herdr = require('./work-lib/herdr');
const threw = (fn: () => unknown) => {
  try {
    fn();
    return false;
  } catch {
    return true;
  }
};
check(
  'an issue job no longer goes through the batch skill, which opened a second tab',
  herdr.promptFor('work', { id: 't-nrwl-nx-36629' }).includes('/work-assigned-issues'),
  false
);
check(
  'rebase names every stale pr',
  herdr.promptFor('rebase', {
    id: 't-nrwl-nx-36629',
    prs: ['nrwl/nx#1', 'nrwl/nx#2'],
  }),
  '/rebase-conflicting-prs nrwl/nx#1 nrwl/nx#2'
);
check(
  'an unknown action has no prompt',
  threw(() => herdr.promptFor('deploy', { id: 't-nrwl-nx-36629' })),
  true
);
check(
  'rebase with nothing stale refuses',
  threw(() => herdr.promptFor('rebase', { id: 't-nrwl-nx-36629' })),
  true
);
check(
  'a doctored pr ref never reaches a prompt',
  threw(() =>
    herdr.promptFor('rebase', {
      id: 't-nrwl-nx-36629',
      prs: ['nrwl/nx#1; rm -rf /'],
    })
  ),
  true
);
check(
  'nor does a path-shaped task id',
  threw(() => herdr.promptFor('work', { id: '../../etc/passwd' })),
  true
);

console.log('\ntask ids');
check('a store id passes', herdr.isTaskId('t-nrwl-nx-36629'), true);
check('a bare prefix does not', herdr.isTaskId('t-'), false);
check('nor a slash', herdr.isTaskId('t-a/b'), false);
check('nor a bare number', herdr.isTaskId('36629'), false);
check('nor a space', herdr.isTaskId('t-a b'), false);
check('nor nothing at all', herdr.isTaskId(undefined), false);

console.log('\nagent ordering');
check(
  'blocked leads, then idle, and a gone pane trails',
  ['working', null, 'idle', 'blocked', 'queued']
    .map((s) => ({ s, rank: herdr.rankStatus(s) }))
    .sort((a, b) => a.rank - b.rank)
    .map((x) => x.s),
  ['blocked', 'idle', 'queued', 'working', null]
);

console.log('\nspawn');
check('a bare issue number is not a task id', work('spawn', '36629').code, 1);
check('a path-shaped id is refused', work('spawn', '../../etc/passwd').code, 1);
check('an unknown task is refused', work('spawn', 't-nope').code, 1);
check(
  'an unknown action is refused',
  work('spawn', 't-nrwl-nx-36629', '--action', 'deploy').code,
  1
);
check(
  'it says so when herdr is unreachable',
  work('spawn', 't-nrwl-nx-36629').err.includes('herdr is not reachable'),
  true
);
check('and claims nothing on the way out', json('show', '36629').herdr, null);
work('new', 'https://github.com/nrwl/nx/issues/40001', '--title', 'clean');
check(
  'a rebase spawn stops before herdr when nothing is stale',
  work('spawn', 't-nrwl-nx-40001', '--action', 'rebase').err.includes(
    'no stale pull request'
  ),
  true
);
work('rm', 't-nrwl-nx-40001');

console.log('\nfocus and agents');
check(
  'nothing has an agent yet',
  work('agents').out.includes('no herdr agents'),
  true
);
check('and the json view is empty', json('agents').length, 0);
check(
  'focus says there is no agent',
  work('focus', '36629').err.includes('no herdr agent'),
  true
);

const withAgent = path.join(DIR, 'tasks', 't-nrwl-nx-36629.md');
fs.writeFileSync(
  withAgent,
  fs
    .readFileSync(withAgent, 'utf-8')
    .replace(
      '---\n',
      '---\nherdr:\n  tabId: w5:tZZ\n  paneId: w5:pZZ\n  agent: t-nrwl-nx-36629\n  action: work\n  startedAt: 2026-01-01T00:00:00Z\n'
    )
);
check(
  'show carries the herdr block',
  json('show', '36629').herdr.tabId,
  'w5:tZZ'
);
check('agents lists it', json('agents').length, 1);
check('with no live status', json('agents')[0].status, null);
check('which is not a needs-a-look', json('agents')[0].needsLook, false);
check('and names the action', json('agents')[0].action, 'work');
check(
  'the text view says the status is missing',
  work('agents').out.includes('herdr is not reachable'),
  true
);
check(
  'focus refuses when herdr is unreachable',
  work('focus', '36629').err.includes('herdr is not reachable'),
  true
);

console.log('\nbroken records');
fs.writeFileSync(
  path.join(DIR, 'tasks', 't-broken.md'),
  '---\nid: [unclosed\n---\nbody\n'
);
check('a bad record does not take the board down', work('board').code, 0);
check('it is reported as broken', json('board').broken.length, 1);

console.log('\nrm');
check('rm removes it', work('rm', 't-broken').code, 0);
check('and it is gone', json('list', '--all').length, 1);

fs.rmSync(DIR, { recursive: true, force: true });
console.log(failures ? `\n${failures} FAILURE(S)` : '\nall green');
process.exit(failures ? 1 : 0);
