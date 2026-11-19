/**
 * Unit tests for the parts with real logic: the hard filters, the body
 * sanitizer, and queue selection.
 * Run: npx tsx ~/.claude/skills/work-assigned-issues/scripts/work-assigned-issues.spec.ts
 */
import {
  FOREIGN_SCOPES,
  RawIssue,
  hardReject,
  hasReproLink,
  scopesOf,
  stripReport,
  toCandidate,
} from './select';
import {
  issueOfRow,
  parseFlags,
  pickQueue,
  statusOfAgentGet,
  toStagedRows,
} from './work-many-issues';

let failures = 0;
function check(label: string, actual: unknown, expected: unknown) {
  const a = JSON.stringify(actual);
  const e = JSON.stringify(expected);
  if (a !== e) {
    failures++;
    console.log(`  FAIL ${label}\n    expected ${e}\n    actual   ${a}`);
  } else console.log(`  ok   ${label}`);
}

function issue(over: Partial<RawIssue> = {}): RawIssue {
  return {
    number: 1,
    title: 'something is broken',
    createdAt: '2026-10-01T00:00:00Z',
    bodyText: 'x'.repeat(200),
    labels: { nodes: [{ name: 'type: bug' }] },
    closedByPullRequestsReferences: { nodes: [] },
    comments: { totalCount: 0 },
    ...over,
  };
}

const labels = (...names: string[]) => ({
  nodes: names.map((name) => ({ name })),
});

function main() {
  console.log('stripReport');
  check(
    'drops html comments',
    stripReport('real text <!-- template instructions --> more'),
    'real text  more'
  );
  check(
    'drops the plugin inventory',
    stripReport('bug here\n\nRegistered Plugins:\n@nx/jest\n@nx/vite\n\ntail'),
    'bug here\n\n\n\ntail'
  );

  console.log('\nhasReproLink');
  check(
    'a foreign repo counts',
    hasReproLink('see https://github.com/someone/repro-nx-bug'),
    true
  );
  check(
    'a link back to nrwl/nx does not',
    hasReproLink('related to https://github.com/nrwl/nx/issues/123'),
    false
  );
  check('no link at all', hasReproLink('it just breaks'), false);

  console.log('\nscopesOf');
  check(
    'strips the prefix',
    scopesOf(['scope: core', 'type: bug', 'scope: js']),
    ['core', 'js']
  );

  console.log('\nhardReject');
  check('a clean issue survives', hardReject(issue()), null);
  check(
    'an open linked PR is rejected',
    hardReject(
      issue({
        closedByPullRequestsReferences: {
          nodes: [{ number: 999, state: 'OPEN' }],
        },
      })
    ),
    'PR #999 is already open'
  );
  check(
    'a MERGED linked PR does not reject',
    hardReject(
      issue({
        closedByPullRequestsReferences: {
          nodes: [{ number: 999, state: 'MERGED' }],
        },
      })
    ),
    null
  );
  check(
    'blocked: names the blocker',
    hardReject(issue({ labels: labels('blocked: repro needed') })),
    'blocked: repro needed — waiting on someone else'
  );
  check(
    'stale is left to the bot',
    hardReject(issue({ labels: labels('stale') })),
    'stale — the bot countdown owns it'
  );
  check(
    'a wholly foreign scope is rejected',
    hardReject(issue({ labels: labels('scope: nx-cloud') })),
    'scope: nx-cloud lives in another repo'
  );
  check(
    'a foreign scope alongside a local one survives',
    hardReject(issue({ labels: labels('scope: nx-cloud', 'scope: core') })),
    null
  );
  check(
    'a thin body is rejected',
    hardReject(issue({ bodyText: 'broken' })),
    'body too thin to act on'
  );
  check(
    'a body that is only an nx report reads as thin',
    hardReject(issue({ bodyText: 'Registered Plugins:\n@nx/jest\n@nx/vite' })),
    'body too thin to act on'
  );
  check(
    'nx-cloud and console are the foreign set',
    [...FOREIGN_SCOPES],
    ['nx-cloud', 'console']
  );

  console.log('\ntoCandidate');
  const c = toCandidate(
    issue({
      number: 42,
      labels: labels('community', 'scope: core'),
      bodyText: `repro at https://github.com/someone/bug ${'y'.repeat(300)}`,
    })
  );
  check('flags community', c.community, true);
  check('flags the repro link', c.hasReproLink, true);
  check('carries scopes', c.scopes, ['core']);
  check('builds the url', c.url, 'https://github.com/nrwl/nx/issues/42');

  console.log('\npickQueue');
  const rows = [
    { issue: 1, status: 'triaged', title: 'a', confidence: '0.9' },
    { issue: 2, status: 'triaged', title: 'b', confidence: '0.5' },
    { issue: 3, status: 'triaged', title: 'c', confidence: '0.7' },
    { issue: 4, status: 'pr-open', title: 'd', confidence: '0.95' },
    { issue: 5, status: 'running', title: 'e', confidence: '0.99' },
  ];
  check(
    'orders by confidence and drops the under-threshold',
    pickQueue(rows, 0.6, 10).map((r) => r.issue),
    [1, 3]
  );
  check(
    'respects the limit',
    pickQueue(rows, 0.6, 1).map((r) => r.issue),
    [1]
  );
  check(
    'ignores anything already past triaged',
    pickQueue(rows, 0.0, 10).map((r) => r.issue),
    [1, 3, 2]
  );

  console.log('\nissueOfRow');
  const row = (refs: Array<{ ref: string; kind: string }>) => ({
    id: 't-x',
    status: 'triaged',
    title: 'x',
    confidence: '0.8',
    refs,
  });
  check(
    'takes the github issue, not the pr',
    issueOfRow(
      row([
        { ref: 'github:nrwl/nx#37883', kind: 'pr' },
        { ref: 'github:nrwl/nx#37815', kind: 'issue' },
      ])
    ),
    37815
  );
  check(
    'takes the lowest issue when a task holds several',
    issueOfRow(
      row([
        { ref: 'github:nrwl/nx#500', kind: 'issue' },
        { ref: 'github:nrwl/nx#400', kind: 'issue' },
      ])
    ),
    400
  );
  check(
    'a linear-only task has no github issue to work',
    issueOfRow(row([{ ref: 'linear:NXC-4730', kind: 'issue' }])),
    null
  );
  check(
    'a task with no workable issue is dropped from the queue',
    toStagedRows([
      row([{ ref: 'linear:NXC-1', kind: 'issue' }]),
      row([{ ref: 'github:nrwl/nx#7', kind: 'issue' }]),
    ]).map((r) => r.issue),
    [7]
  );

  console.log('\npickQueue --task');
  const taskRows = [
    { issue: 1, task: 't-a', status: 'triaged', title: 'a', confidence: '0.9' },
    { issue: 2, task: 't-b', status: 'running', title: 'b', confidence: '0.1' },
    { issue: 3, task: 't-c', status: 'triaged', title: 'c', confidence: '0.8' },
  ];
  check(
    'one named task is the whole queue, whatever its status or score',
    pickQueue(taskRows, 0.6, 10, ['t-b']).map((r) => r.issue),
    [2]
  );
  check(
    'several stay in confidence order',
    pickQueue(taskRows, 0.6, 10, ['t-c', 't-a']).map((r) => r.issue),
    [1, 3]
  );
  check(
    'an unheld id selects nothing',
    pickQueue(taskRows, 0.6, 10, ['t-z']),
    []
  );
  check(
    'no --task keeps the sweep filters',
    pickQueue(taskRows, 0.6, 10).map((r) => r.issue),
    [1, 3]
  );

  console.log('\nstatusOfAgentGet');
  check(
    'reads the status herdr actually nests under result.agent',
    statusOfAgentGet({
      result: { agent: { pane_id: 'w5:p1', agent_status: 'blocked' } },
    }),
    'blocked'
  );
  check(
    'a working agent reads as working',
    statusOfAgentGet({ result: { agent: { agent_status: 'working' } } }),
    'working'
  );
  check(
    'the old flat shape is not where it lives',
    statusOfAgentGet({ result: { state: 'working' } }),
    'unknown'
  );
  check('an empty response is unknown', statusOfAgentGet({}), 'unknown');

  console.log('\nparseFlags');
  check('dry run', parseFlags(['--dry-run']).dryRun, true);
  check('space form', parseFlags(['--limit', '4']).limit, 4);
  check('equals form', parseFlags(['--concurrency=2']).concurrency, 2);
  check(
    'min confidence',
    parseFlags(['--min-confidence', '0.8']).minConfidence,
    0.8
  );
  check('no task is an empty list', parseFlags([]).tasks, []);
  check('a task id', parseFlags(['--task', 't-a']).tasks, ['t-a']);
  check('repeats', parseFlags(['--task', 't-a', '--task', 't-b']).tasks, [
    't-a',
    't-b',
  ]);
  check('equals form', parseFlags(['--task=t-a']).tasks, ['t-a']);
  check(
    'a following flag is not swallowed as an id',
    parseFlags(['--task', '--dry-run']).tasks,
    []
  );
  check(
    'and dry run still reads through',
    parseFlags(['--task', 't-a', '--dry-run']).dryRun,
    true
  );

  console.log(failures ? `\n${failures} FAILURE(S)` : '\nall green');
  process.exit(failures ? 1 : 0);
}

main();
