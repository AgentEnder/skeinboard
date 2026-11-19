/**
 * Unit tests for the work store's real logic: ref classification, correlation,
 * reconciliation, and the derived board lanes.
 * Run: npx tsx .claude/tools/work-lib/work-lib.spec.ts
 */
const refs = require('./refs');
const store = require('./store');
const reconcile = require('./reconcile');

let failures = 0;
function check(label: string, actual: unknown, expected: unknown) {
  const a = JSON.stringify(actual);
  const e = JSON.stringify(expected);
  if (a !== e) {
    failures++;
    console.log(`  FAIL ${label}\n    expected ${e}\n    actual   ${a}`);
  } else console.log(`  ok   ${label}`);
}

const pr = (ref: string, over: Record<string, unknown> = {}) => ({
  ref,
  kind: 'pr',
  state: 'open',
  ...over,
});
const issue = (ref: string, over: Record<string, unknown> = {}) => ({
  ref,
  kind: 'issue',
  state: 'open',
  ...over,
});
const front = (over: Record<string, unknown> = {}) => ({
  id: 't-x',
  status: 'pr-open',
  refs: [],
  ...over,
});

console.log('refOfUrl');
check(
  'a pull URL is a pr',
  refs.refOfUrl('https://github.com/nrwl/nx/pull/37730'),
  {
    ref: 'github:nrwl/nx#37730',
    kind: 'pr',
    url: 'https://github.com/nrwl/nx/pull/37730',
  }
);
check(
  'an issues URL is an issue',
  refs.refOfUrl('https://github.com/nrwl/nx/issues/36629')?.kind,
  'issue'
);
check(
  'a linear URL uppercases the key',
  refs.refOfUrl('https://linear.app/nxdev/issue/nxc-4730/some-slug')?.ref,
  'linear:NXC-4730'
);
check(
  'a discussion is not a ref',
  refs.refOfUrl('https://github.com/nrwl/nx/discussions/12'),
  null
);
check(
  'a random URL is not a ref',
  refs.refOfUrl('https://example.com/x'),
  null
);
check('a non-string is not a ref', refs.refOfUrl(undefined), null);

console.log('\nparseRef');
check('splits adapter and id', refs.parseRef('github:nrwl/nx#36629'), {
  adapter: 'github',
  id: 'nrwl/nx#36629',
});
check('rejects an unknown adapter', refs.parseRef('jira:ABC-1'), null);
check('rejects a bare id', refs.parseRef('nrwl/nx#1'), null);

console.log('\nanchorRef and taskIdOf');
check(
  'an issue anchors over a pr',
  refs.anchorRef([pr('github:nrwl/nx#37730'), issue('github:nrwl/nx#36629')]),
  'github:nrwl/nx#36629'
);
check(
  'order does not change the anchor',
  refs.anchorRef([issue('linear:NXC-4730'), issue('github:nrwl/nx#36629')]),
  refs.anchorRef([issue('github:nrwl/nx#36629'), issue('linear:NXC-4730')])
);
check(
  'a pr-only task still anchors',
  refs.anchorRef([pr('github:nrwl/nx#37730')]),
  'github:nrwl/nx#37730'
);
check(
  'task id slugs the anchor',
  refs.taskIdOf([issue('github:nrwl/nx#36629')]),
  't-nrwl-nx-36629'
);
check(
  'linear task id',
  refs.taskIdOf([issue('linear:NXC-4730')]),
  't-nxc-4730'
);

console.log('\ngroupWork');
{
  const refsOf = (groups: any[][]) => groups.map((g) => g.map((r) => r.ref));
  const I = (ref: string) => issue(ref);
  const P = (ref: string, over = {}) => pr(ref, over);
  check(
    'unlinked items are each their own work',
    refsOf(refs.groupWork([I('github:o/r#1'), I('github:o/r#2')], [])),
    [['github:o/r#1'], ['github:o/r#2']]
  );
  check(
    'an issue a pr claims is only a reference on the pr',
    refsOf(refs.groupWork([I('github:o/r#1'), P('github:o/r#2')], [['github:o/r#2', 'github:o/r#1']])),
    [['github:o/r#1', 'github:o/r#2']]
  );
  check(
    'two prs sharing a ticket are never joined; each carries the ticket',
    refsOf(
      refs.groupWork(
        [I('linear:A-1'), P('github:o/r#2'), P('github:o/r#3')],
        [
          ['linear:A-1', 'github:o/r#2'],
          ['linear:A-1', 'github:o/r#3'],
        ]
      )
    ),
    [
      ['github:o/r#2', 'linear:A-1'],
      ['github:o/r#3', 'linear:A-1'],
    ]
  );
  check(
    'a ticket on a claimed issue follows the issue onto the pr',
    refsOf(
      refs.groupWork(
        [I('linear:A-1'), I('github:o/r#1'), P('github:o/r#2')],
        [
          ['linear:A-1', 'github:o/r#1'],
          ['github:o/r#2', 'github:o/r#1'],
        ]
      )
    ),
    [['github:o/r#1', 'github:o/r#2', 'linear:A-1']]
  );
  check(
    'an issue and its ticket with no pr are one piece of work',
    refsOf(refs.groupWork([I('linear:A-1'), I('github:o/r#1')], [['linear:A-1', 'github:o/r#1']])),
    [['github:o/r#1', 'linear:A-1']]
  );
  check(
    'a closed pr claims nothing; it stays as history on its issue',
    refsOf(
      refs.groupWork(
        [I('github:o/r#1'), P('github:o/r#2', { state: 'closed' })],
        [['github:o/r#2', 'github:o/r#1']]
      )
    ),
    [['github:o/r#1', 'github:o/r#2']]
  );
  check(
    'and never joins an open pr to that issue by itself',
    refsOf(
      refs.groupWork(
        [I('github:o/r#1'), P('github:o/r#2', { state: 'closed' }), P('github:o/r#3')],
        [
          ['github:o/r#2', 'github:o/r#1'],
          ['github:o/r#3', 'github:o/r#1'],
        ]
      )
    ),
    [['github:o/r#1', 'github:o/r#2', 'github:o/r#3']]
  );
  const unseen = refs.groupWork([P('github:o/r#1')], [['github:o/r#1', 'github:o/r#99']]);
  check('a ref the scan never fetched rides along', refsOf(unseen), [['github:o/r#1', 'github:o/r#99']]);
  check('and is marked unresolved', unseen[0][1].unresolved, true);
  const lookedUp = refs.groupWork(
    [P('github:o/r#1'), P('github:o/r#2')],
    [
      ['github:o/r#1', 'github:o/r#99'],
      ['github:o/r#2', 'github:o/r#99'],
    ],
    [I('github:o/r#99')]
  );
  check('a looked-up ref shows as what it is', [lookedUp[0][1].kind, lookedUp[0][1].beyond], ['issue', true]);
  check('and is not work by itself, nor a reason to join two prs', lookedUp.length, 2);
  check(
    'a looked-up pr is never a reference on another pr',
    refsOf(
      refs.groupWork(
        [P('github:o/r#1'), I('linear:A-1')],
        [
          ['linear:A-1', 'github:o/r#1'],
          ['linear:A-1', 'github:o/r#50'],
        ],
        [P('github:o/r#50', { state: 'merged' })]
      )
    ),
    [['github:o/r#1', 'linear:A-1']]
  );
  check(
    'case differences do not split work',
    refs.groupWork([I('linear:NXC-1'), P('github:o/r#5')], [['linear:nxc-1', 'github:o/r#5']]).length,
    1
  );
}

console.log('\nlaneOf');
check(
  'a conflicting pr is yours',
  store.laneOf(
    front({ refs: [pr('github:o/r#1', { mergeable: 'CONFLICTING' })] })
  ),
  'mine'
);
check(
  'a behind pr is yours',
  store.laneOf(
    front({ refs: [pr('github:o/r#1', { mergeStateStatus: 'BEHIND' })] })
  ),
  'mine'
);
check(
  'a red pr is yours',
  store.laneOf(front({ refs: [pr('github:o/r#1', { ci: 'failing' })] })),
  'mine'
);
check(
  'changes requested is yours',
  store.laneOf(
    front({
      refs: [pr('github:o/r#1', { reviewDecision: 'CHANGES_REQUESTED' })],
    })
  ),
  'mine'
);
check(
  'an approved pr is yours to land',
  store.laneOf(
    front({ refs: [pr('github:o/r#1', { reviewDecision: 'APPROVED' })] })
  ),
  'mine'
);
check(
  'needs-input is yours',
  store.laneOf(front({ status: 'needs-input' })),
  'mine'
);
check(
  'a failed agent is yours',
  store.laneOf(front({ status: 'failed' })),
  'mine'
);
check(
  'pending ci is in flight',
  store.laneOf(front({ refs: [pr('github:o/r#1', { ci: 'pending' })] })),
  'active'
);
check(
  'a running agent is in flight',
  store.laneOf(front({ status: 'running' })),
  'active'
);
check(
  'a green unreviewed pr waits on a reviewer',
  store.laneOf(front({ refs: [pr('github:o/r#1', { ci: 'passing' })] })),
  'review'
);
check(
  'a triaged task with no pr is a todo',
  store.laneOf(front({ status: 'triaged' })),
  'todo'
);
check(
  'a terminal status is done',
  store.laneOf(front({ status: 'done' })),
  'done'
);
check(
  'a merged pr with a closed issue is done',
  store.laneOf(
    front({
      refs: [
        pr('github:o/r#1', { state: 'merged' }),
        issue('github:o/r#2', { state: 'closed' }),
      ],
    })
  ),
  'done'
);
check(
  'red beats pending — the worst answer wins',
  store.laneOf(
    front({
      refs: [
        pr('github:o/r#1', { ci: 'pending' }),
        pr('github:o/r#2', { ci: 'failing' }),
      ],
    })
  ),
  'mine'
);
check('a broken record is its own lane', store.laneOf(null), 'broken');

console.log('\nurgencyOf and sortLane');
check(
  'an idling agent outranks an approved pr',
  store.urgencyOf(front({ status: 'needs-input' })) <
    store.urgencyOf(
      front({ refs: [pr('github:o/r#1', { reviewDecision: 'APPROVED' })] })
    ),
  true
);
check(
  'an approved pr outranks a conflict',
  store.urgencyOf(
    front({ refs: [pr('github:o/r#1', { reviewDecision: 'APPROVED' })] })
  ) <
    store.urgencyOf(
      front({ refs: [pr('github:o/r#2', { mergeable: 'CONFLICTING' })] })
    ),
  true
);
check(
  'mine sorts by urgency, not by recency',
  store
    .sortLane('mine', [
      {
        id: 'stale-conflict',
        front: front({
          updated: '2026-11-18T00:00:00Z',
          refs: [pr('github:o/r#1', { mergeable: 'CONFLICTING' })],
        }),
      },
      {
        id: 'old-idle',
        front: front({
          status: 'needs-input',
          updated: '2026-01-01T00:00:00Z',
        }),
      },
    ])
    .map((r: any) => r.id)
    .join(','),
  'old-idle,stale-conflict'
);
check(
  'review sorts oldest first — the ignored pr rises',
  store
    .sortLane('review', [
      { id: 'fresh', front: front({ updated: '2026-11-18T00:00:00Z' }) },
      { id: 'ignored', front: front({ updated: '2026-10-01T00:00:00Z' }) },
    ])
    .map((r: any) => r.id)
    .join(','),
  'ignored,fresh'
);
check(
  'todo leads with the clearest fix',
  store
    .sortLane('todo', [
      { id: 'low', front: front({ confidence: 'low' }) },
      { id: 'high', front: front({ confidence: 'high' }) },
    ])
    .map((r: any) => r.id)
    .join(','),
  'high,low'
);
check(
  'lanes groups every record and keeps every lane present',
  Object.keys(
    store.lanes([
      { id: 'a', front: front({ status: 'triaged' }) },
      { id: 'b', front: front({ status: 'running' }) },
    ])
  ).join(','),
  store.LANES.join(',')
);

console.log('\nan agent on the task outranks its problems');
check(
  'a stale pr being rebased is in flight, not still yours',
  store.laneOf(
    front({ status: 'running', refs: [pr('github:o/r#1', { mergeStateStatus: 'BEHIND' })] })
  ),
  'active'
);
check(
  'a conflicting pr with a queued agent is in flight',
  store.laneOf(
    front({ status: 'queued', refs: [pr('github:o/r#1', { mergeable: 'CONFLICTING' })] })
  ),
  'active'
);
check(
  'but an agent that stopped to ask is still yours',
  store.laneOf(
    front({ status: 'needs-input', refs: [pr('github:o/r#1', { mergeStateStatus: 'BEHIND' })] })
  ),
  'mine'
);

console.log('\nstacks');
{
  const rec = (id: string, refs: unknown[], over = {}) => ({
    id,
    front: front({ id, title: id, refs, updated: '2026-11-01T00:00:00Z', ...over }),
  });
  const bottom = rec('t-bottom', [
    pr('github:o/r#1', { headRefName: 'a', baseRefName: 'main', reviewDecision: 'APPROVED' }),
  ]);
  const middle = rec('t-middle', [
    pr('github:o/r#2', { headRefName: 'b', baseRefName: 'a', reviewDecision: 'APPROVED' }),
  ]);
  const top = rec('t-top', [pr('github:o/r#3', { headRefName: 'c', baseRefName: 'b' })]);
  const other = rec('t-other', [pr('github:x/y#2', { headRefName: 'z', baseRefName: 'a' })]);
  const all = [top, other, middle, bottom];
  const stack = store.stackIndex(all);

  check('a pr based on another open pr is stacked on it', stack.baseOf.get('github:o/r#2'), 'github:o/r#1');
  check('the stack is followed across tasks', stack.parentsOf.get('t-top')[0].task, 't-middle');
  check('and read from below', stack.childrenOf.get('t-bottom')[0].task, 't-middle');
  check('the same branch name in another repo is not a stack', stack.baseOf.has('github:x/y#2'), false);
  check('the bottom of the stack has no parent', stack.parentsOf.has('t-bottom'), false);

  check('an approved pr at the bottom can land, so it is yours', store.laneOf(bottom.front, stack), 'mine');
  check('an approved pr above it cannot, so it is not', store.laneOf(middle.front, stack), 'review');
  check(
    'and its badge says what it waits on',
    store.reasonsOf(middle.front, stack),
    ['o/r#2 is approved, waiting on o/r#1 under it']
  );
  check(
    'a stale stacked pr names what to restack on',
    store.reasonsOf(
      front({ refs: [pr('github:o/r#2', { headRefName: 'b', baseRefName: 'a', mergeStateStatus: 'BEHIND' })] }),
      stack
    ),
    ['o/r#2 needs restacking on o/r#1']
  );
  check(
    'once the parent merges the child is no longer stacked',
    store
      .stackIndex([
        rec('t-bottom', [pr('github:o/r#1', { headRefName: 'a', baseRefName: 'main', state: 'merged' })]),
        middle,
      ])
      .baseOf.has('github:o/r#2'),
    false
  );

  const grouped = store.lanes(all, stack);
  check(
    'in a column a child sits directly under its parent',
    grouped.review.map((r: any) => `${r.id}:${r.stackDepth}`).join(' '),
    't-other:0 t-middle:0 t-top:1'
  );
}

console.log('\nsomebody else\'s pr');
{
  const theirs = (over = {}) =>
    pr('github:o/r#9', { theirs: true, author: 'contributor', ...over });
  const withIssue = (p: unknown) =>
    front({ status: 'triaged', refs: [issue('github:o/r#1', { state: 'open' }), p] });

  check(
    'an assigned issue with a community pr open is not a todo',
    store.laneOf(withIssue(theirs({ ci: 'passing' }))),
    'community'
  );
  check(
    'their red ci is theirs to fix, so it is still not your move',
    store.laneOf(withIssue(theirs({ ci: 'failing' }))),
    'community'
  );
  check(
    'nor are their conflicts',
    store.laneOf(withIssue(theirs({ mergeable: 'CONFLICTING' }))),
    'community'
  );
  check(
    'but the card still says what is wrong, and whose it is',
    store.reasonsOf(withIssue(theirs({ ci: 'failing' }))),
    ['o/r#9 (@contributor) CI failed']
  );
  check(
    'an approved community pr is yours to land',
    store.laneOf(withIssue(theirs({ reviewDecision: 'APPROVED' }))),
    'mine'
  );
  check(
    'an approved community pr that conflicts is not, since you cannot land it',
    store.laneOf(withIssue(theirs({ reviewDecision: 'APPROVED', mergeable: 'CONFLICTING' }))),
    'community'
  );
  check(
    'and its badge does not claim it can land',
    store.reasonsOf(withIssue(theirs({ reviewDecision: 'APPROVED', ci: 'failing' }))),
    ['o/r#9 (@contributor) CI failed', 'o/r#9 (@contributor) is approved but cannot land yet']
  );
  check(
    'an approved pr whose ci is still running is not landable yet',
    store.laneOf(withIssue(theirs({ reviewDecision: 'APPROVED', ci: 'pending' }))),
    'community'
  );
  check(
    'and says it is waiting on ci rather than that it can land',
    store.reasonsOf(withIssue(theirs({ reviewDecision: 'APPROVED', ci: 'pending' }))),
    ['o/r#9 (@contributor) is approved, waiting on CI']
  );
  check(
    'once their pr closes unmerged the issue is a todo again',
    store.laneOf(withIssue(theirs({ state: 'closed' }))),
    'todo'
  );
  check(
    'your own pr beside theirs keeps the task in review, not with the community',
    store.laneOf(
      front({ refs: [theirs({ ci: 'passing' }), pr('github:o/r#10', { ci: 'passing' })] })
    ),
    'review'
  );
  check(
    'your own red ci is still your move',
    store.laneOf(withIssue(pr('github:o/r#9', { ci: 'failing' }))),
    'mine'
  );
}

console.log('\nchanges requested: whose turn');
{
  const scan = require('../work-scan');
  const cr = (over = {}) => pr('github:o/r#4', { reviewDecision: 'CHANGES_REQUESTED', ...over });
  check('on your pr with nothing pushed since, it is yours', store.laneOf(front({ refs: [cr({ pushedSinceReview: false })] })), 'mine');
  check('once you have pushed, it is the reviewer\'s', store.laneOf(front({ refs: [cr({ pushedSinceReview: true })] })), 'review');
  check(
    'and the badge says so',
    store.reasonsOf(front({ refs: [cr({ pushedSinceReview: true })] })),
    ['o/r#4 changes pushed, waiting on a re-review']
  );
  const theirs = (over = {}) => cr({ theirs: true, author: 'c', ...over });
  check('on their pr with nothing pushed, it is with them', store.laneOf(front({ refs: [theirs({ pushedSinceReview: false })] })), 'community');
  check(
    'they pushed after your review, so it is back with you',
    store.laneOf(front({ refs: [theirs({ pushedSinceReview: true, changesRequestedByMe: true })] })),
    'mine'
  );
  check(
    'they pushed after somebody else\'s review, so it is not',
    store.laneOf(front({ refs: [theirs({ pushedSinceReview: true, changesRequestedByMe: false })] })),
    'community'
  );
  check(
    'a scan that could not tell is treated as not pushed',
    store.laneOf(front({ refs: [cr({ pushedSinceReview: null })] })),
    'mine'
  );

  const timing = (reviewAt: string, commitAt: string, by = 'me') =>
    scan.reviewTiming(
      {
        reviewDecision: 'CHANGES_REQUESTED',
        latestReviews: { nodes: [{ state: 'CHANGES_REQUESTED', submittedAt: reviewAt, author: { login: by } }] },
        commits: { nodes: [{ commit: { committedDate: commitAt } }] },
      },
      'me'
    );
  check('a commit after the review is a push since', timing('2026-11-01T00:00:00Z', '2026-11-02T00:00:00Z').pushedSinceReview, true);
  check('a commit before it is not', timing('2026-11-02T00:00:00Z', '2026-11-01T00:00:00Z').pushedSinceReview, false);
  check('your own review is recognised', timing('2026-11-01T00:00:00Z', '2026-11-02T00:00:00Z', 'Me').changesRequestedByMe, true);
  check('somebody else\'s is not', timing('2026-11-01T00:00:00Z', '2026-11-02T00:00:00Z', 'other').changesRequestedByMe, false);
  check(
    'a pr without changes requested carries no timing',
    scan.reviewTiming({ reviewDecision: 'APPROVED' }, 'me').pushedSinceReview,
    null
  );
  check(
    'the newest request is the one that counts',
    scan.reviewTiming(
      {
        reviewDecision: 'CHANGES_REQUESTED',
        latestReviews: {
          nodes: [
            { state: 'CHANGES_REQUESTED', submittedAt: '2026-11-01T00:00:00Z', author: { login: 'a' } },
            { state: 'CHANGES_REQUESTED', submittedAt: '2026-11-05T00:00:00Z', author: { login: 'b' } },
          ],
        },
        commits: { nodes: [{ commit: { committedDate: '2026-11-03T00:00:00Z' } }] },
      },
      'me'
    ).pushedSinceReview,
    false
  );
}

console.log('\nrolling refs up onto the task');
{
  const roll = store.rollup({
    refs: [
      { ref: 'github:o/r#1', kind: 'issue', labels: ['type: bug', 'scope: core', 'priority: medium'] },
      { ref: 'linear:A-1', kind: 'issue', priority: 2, project: 'Caching', labels: ['Scope: Core', 'customer'] },
      { ref: 'github:o/r#9', kind: 'issue', beyond: true, labels: ['priority: critical', 'not-mine'] },
    ],
  });
  check('priority is the most pressing any ref carries', roll.priority, { rank: 2, name: 'high' });
  check('a priority label is not repeated as a label', roll.labels, ['customer', 'scope: core', 'type: bug']);
  check('projects come from linear', roll.projects, ['Caching']);
  check('a task with nothing to say has no priority', store.rollup({ refs: [] }).priority, null);
  check(
    'a github priority label counts when linear says nothing',
    store.rollup({ refs: [{ ref: 'github:o/r#1', labels: ['priority: low'] }] }).priority,
    { rank: 4, name: 'low' }
  );
}

console.log('\nfinished issues');
{
  const gh = (state: string) => ({ ref: 'github:o/r#9', kind: 'issue', state });
  const lin = (stateType: string) => ({ ref: 'linear:NXC-1', kind: 'issue', state: 'x', stateType });
  check('a closed issue with no pr is done', store.laneOf(front({ refs: [gh('closed')] })), 'done');
  check('an open one is still to start', store.laneOf(front({ refs: [gh('open')] })), 'todo');
  check('a duplicate ticket is finished', store.laneOf(front({ refs: [lin('duplicate')] })), 'done');
  check('a backlog ticket is not', store.laneOf(front({ refs: [lin('backlog')] })), 'todo');
  check(
    'a closed issue beside a live ticket keeps the task open',
    store.laneOf(front({ refs: [gh('closed'), lin('started')] })),
    'todo'
  );
  check(
    'a task that is only duplicate tickets is left off the board',
    Object.values(store.lanes([{ id: 't-x', front: front({ refs: [lin('duplicate')] }) }])).flat().length,
    0
  );
}

console.log('\nready to merge');
{
  const ready = (over = {}) =>
    pr('github:o/r#1', { reviewDecision: 'APPROVED', ci: 'passing', mergeable: 'MERGEABLE', mergeStateStatus: 'CLEAN', ...over });
  check('approved, green and mergeable is ready to merge', store.laneOf(front({ refs: [ready()] })), 'ready');
  check('checks still running is not', store.laneOf(front({ refs: [ready({ ci: 'pending' })] })), 'active');
  check('no checks at all is not: nothing has passed', store.laneOf(front({ refs: [ready({ ci: 'none' })] })), 'mine');
  check('a branch behind its base is not', store.laneOf(front({ refs: [ready({ mergeStateStatus: 'BEHIND' })] })), 'mine');
  check('one GitHub will not merge yet is not', store.laneOf(front({ refs: [ready({ mergeStateStatus: 'BLOCKED' })] })), 'mine');
  check('unknown mergeability is not', store.laneOf(front({ refs: [ready({ mergeable: 'UNKNOWN' })] })), 'mine');
  check('a draft is not', store.laneOf(front({ refs: [ready({ state: 'draft' })] })), 'mine');
  check('not yet approved is not', store.laneOf(front({ refs: [ready({ reviewDecision: 'REVIEW_REQUIRED' })] })), 'review');
  check(
    'somebody else\'s pr that is ready is ready too',
    store.laneOf(front({ refs: [ready({ theirs: true, author: 'c' })] })),
    'ready'
  );
  check(
    'a ready pr beside one of yours that is failing is still your move',
    store.laneOf(front({ refs: [ready(), pr('github:o/r#2', { ci: 'failing' })] })),
    'mine'
  );
  check('an agent still working on it keeps it in motion', store.laneOf(front({ status: 'running', refs: [ready()] })), 'active');
}

console.log('\nbadges the board shows');
{
  const brief = (f: unknown) => store.reasonsOf(f, undefined, { beyondRows: true });
  check(
    'a pr\'s ci and review state are left to its row',
    brief(front({ refs: [pr('github:o/r#1', { ci: 'failing', reviewDecision: 'APPROVED' })] })),
    []
  );
  check(
    'so are conflicts',
    brief(front({ refs: [pr('github:o/r#1', { mergeable: 'CONFLICTING' })] })),
    []
  );
  check('an agent waiting on you still gets a badge', brief(front({ status: 'needs-input' })), ['agent is waiting on you']);
  check(
    'so does a pr that came back after your review',
    brief(
      front({
        refs: [
          pr('github:o/r#1', {
            theirs: true,
            author: 'c',
            reviewDecision: 'CHANGES_REQUESTED',
            pushedSinceReview: true,
            changesRequestedByMe: true,
          }),
        ],
      })
    ),
    ['o/r#1 (@c) pushed since your review — look again']
  );
  check(
    'the terminal still gets every line',
    store.reasonsOf(front({ refs: [pr('github:o/r#1', { ci: 'failing' })] })),
    ['o/r#1 CI failed']
  );
}

console.log('\na manual hold');
{
  const mine = front({ refs: [pr('github:o/r#1', { ci: 'failing', lastCommitAt: '2026-11-01T00:00:00Z' })] });
  check('before a hold it is yours', store.laneOf(mine), 'mine');
  const held = { ...mine, hold: store.holdFor(mine, 'asked for a repro') };
  check('a held task waits with the community', store.laneOf(held), 'community');
  check('and says why', store.reasonsOf(held)[0], 'held: waiting on the community — asked for a repro');
  const moved = { ...held, refs: [pr('github:o/r#1', { ci: 'failing', lastCommitAt: '2026-11-09T00:00:00Z' })] };
  check('the hold lapses when the branch moves', store.laneOf(moved), 'mine');
  check('and the card says it lapsed', store.reasonsOf(moved)[0], 'the hold lapsed: the branch moved');
  check(
    'an agent that stopped to ask outranks a hold',
    store.laneOf({ ...held, status: 'needs-input' }),
    'mine'
  );
  check('a finished task is done whatever was held', store.laneOf({ ...held, status: 'done' }), 'done');
}

console.log('\nreasonsOf');
check(
  'names the pr and the problem',
  store.reasonsOf(
    front({
      refs: [
        pr('github:nrwl/nx#37730', {
          mergeStateStatus: 'BEHIND',
          ci: 'failing',
        }),
      ],
    })
  ),
  ['nrwl/nx#37730 is behind its base', 'nrwl/nx#37730 CI failed']
);

console.log('\nreconcile.plan');
const existing = [
  {
    id: 't-a',
    front: { id: 't-a', created: '2026-01-01', refs: [issue('github:o/r#1')] },
  },
  {
    id: 't-b',
    front: { id: 't-b', created: '2026-02-01', refs: [pr('github:o/r#2')] },
  },
];
check(
  'an unseen component is created',
  reconcile
    .plan([[issue('github:o/r#9')]], existing)
    .create.map((c: any) => c.id),
  ['t-nrwl-nx-9'.replace('nrwl-nx', 'o-r')]
);
check(
  'a known component updates in place and keeps its id',
  reconcile
    .plan([[issue('github:o/r#1'), pr('github:o/r#3')]], existing)
    .update.map((u: any) => u.id),
  ['t-a']
);
{
  const at = (id: string, created: string, refs: any[], over = {}) => ({
    id,
    front: { id, created, status: 'triaged', refs, ...over },
  });
  const ids = (xs: any[]) => xs.map((x) => x.id);

  const claimedLater = reconcile.plan(
    [[issue('github:o/r#1'), pr('github:o/r#2')]],
    [at('t-o-r-1', '2026-01-01', [issue('github:o/r#1')])]
  );
  check('an issue task becomes its pr task and keeps its id', ids(claimedLater.update), ['t-o-r-1']);

  const twoPrs = reconcile.plan(
    [
      [issue('github:o/r#1'), pr('github:o/r#2')],
      [issue('github:o/r#1'), pr('github:o/r#3')],
    ],
    [at('t-o-r-1', '2026-01-01', [issue('github:o/r#1'), pr('github:o/r#2'), pr('github:o/r#3')])]
  );
  check('two prs that shared a task: one keeps it', ids(twoPrs.update), ['t-o-r-1']);
  check('and the other gets a task named after itself', ids(twoPrs.create), ['t-o-r-3']);
  check('nothing is folded', twoPrs.merge, []);

  const folded = at('t-o-r-3', '2026-02-01', [pr('github:o/r#3')], {
    status: 'dismissed',
    note: 'merged into t-o-r-2',
  });
  const revived = reconcile.plan(
    [[pr('github:o/r#2')], [pr('github:o/r#3')]],
    [at('t-o-r-2', '2026-01-01', [pr('github:o/r#2'), pr('github:o/r#3')]), folded]
  );
  check('a pr folded away by an earlier sweep gets its own task back', ids(revived.update), ['t-o-r-2', 't-o-r-3']);
  check('and is marked for revival', revived.update[1].revive, true);

  const byHand = reconcile.plan(
    [[pr('github:o/r#3')]],
    [at('t-o-r-3', '2026-02-01', [pr('github:o/r#3')], { status: 'dismissed' })]
  );
  check('a task a person dismissed is not revived', byHand.update[0].revive, false);

  const absorbed = reconcile.plan(
    [[issue('github:o/r#1'), issue('linear:A-1'), pr('github:o/r#2')]],
    [
      at('t-o-r-1', '2026-01-01', [issue('github:o/r#1')]),
      at('t-a-1', '2026-02-01', [issue('linear:A-1')]),
    ]
  );
  check('a ticket task whose ticket a pr claimed is folded into the pr task', absorbed.merge.map((m: any) => `${m.from}->${m.into}`), ['t-a-1->t-o-r-1']);

  check(
    'a stored ref the sweep placed elsewhere is let go',
    reconcile
      .releaseRefs(
        [pr('github:o/r#2'), pr('github:o/r#3'), issue('github:o/r#77')],
        [pr('github:o/r#2')],
        new Set(['github:o/r#2', 'github:o/r#3'])
      )
      .map((r: any) => r.ref),
    ['github:o/r#2', 'github:o/r#77']
  );
}

console.log('\nreconcile.mergeRefs');
check(
  'scanned state wins over stored',
  reconcile.mergeRefs(
    [pr('github:o/r#1', { ci: 'passing' })],
    [pr('github:o/r#1', { ci: 'failing' })]
  )[0].ci,
  'failing'
);
check(
  'stored fields the scan omits survive',
  reconcile.mergeRefs(
    [pr('github:o/r#1', { title: 'kept' })],
    [pr('github:o/r#1', { ci: 'failing' })]
  )[0].title,
  'kept'
);
check(
  'a stored ref the scan never saw is not dropped',
  reconcile
    .mergeRefs([pr('github:o/r#8')], [issue('github:o/r#1')])
    .map((r: any) => r.ref),
  ['github:o/r#1', 'github:o/r#8']
);
check(
  'issues sort before prs',
  reconcile
    .mergeRefs([], [pr('github:o/r#2'), issue('github:o/r#1')])
    .map((r: any) => r.kind),
  ['issue', 'pr']
);

// --- provider response shapes -------------------------------------------
// These cover the parsing without a token or a round trip, which is the only
// way the Linear half gets exercised on a machine with no LINEAR_TOKEN.
const scan = require('../work-scan');

console.log('\nparseGithub');
const ghFixture = {
  issues: {
    nodes: [
      {
        url: 'https://github.com/nrwl/nx/issues/36629',
        title: 'a bug',
        state: 'OPEN',
        labels: { nodes: [{ name: 'type: bug' }] },
      },
      null,
      { title: 'no url, skipped' },
    ],
  },
  prs: {
    nodes: [
      {
        url: 'https://github.com/nrwl/nx/pull/37730',
        title: 'the fix',
        state: 'OPEN',
        isDraft: true,
        mergeable: 'MERGEABLE',
        mergeStateStatus: 'BEHIND',
        reviewDecision: 'REVIEW_REQUIRED',
        headRefName: 'fix/x',
        baseRefName: 'master',
        closingIssuesReferences: {
          nodes: [{ url: 'https://github.com/nrwl/nx/issues/36629' }],
        },
        commits: {
          nodes: [{ commit: { statusCheckRollup: { state: 'FAILURE' } } }],
        },
      },
    ],
  },
};
const gh = scan.parseGithub(ghFixture);
check('skips null and url-less nodes', gh.items.length, 2);
check('a draft pr reads as draft, not open', gh.items[1].state, 'draft');
check('carries mergeStateStatus', gh.items[1].mergeStateStatus, 'BEHIND');
check('maps FAILURE to failing', gh.items[1].ci, 'failing');
check('a closing reference becomes an edge', gh.edges, [
  ['github:nrwl/nx#37730', 'github:nrwl/nx#36629'],
]);
check('an empty response yields nothing', scan.parseGithub({}), {
  items: [],
  edges: [],
});
check(
  'a pr with no checks is none, not failing',
  scan.parseGithub({
    prs: {
      nodes: [{ url: 'https://github.com/o/r/pull/1', commits: { nodes: [] } }],
    },
  }).items[0].ci,
  'none'
);

console.log('\nparseLinear');
const linFixture = {
  data: {
    viewer: {
      assignedIssues: {
        nodes: [
          {
            identifier: 'NXC-4730',
            title: 'ticket title',
            url: 'https://linear.app/nxdev/issue/NXC-4730/slug',
            state: { name: 'In Review', type: 'started' },
            attachments: {
              nodes: [
                { url: 'https://github.com/nrwl/nx/pull/37730' },
                { url: 'https://nrwl.slack.com/archives/C123/p456' },
                null,
              ],
            },
          },
          { identifier: null },
        ],
      },
    },
  },
};
const lin = scan.parseLinear(linFixture);
check('reads the ticket', lin.items.length, 1);
check('ref is the linear key', lin.items[0].ref, 'linear:NXC-4730');
check('state is the human name', lin.items[0].state, 'In Review');
check('an attached pr becomes an edge', lin.edges, [
  ['linear:NXC-4730', 'github:nrwl/nx#37730'],
]);
check('a slack attachment is not an edge', lin.edges.length, 1);
console.log('\nwhat counts as a change');
{
  const base = { title: 't', status: 'triaged', refs: [{ ref: 'linear:A-1', kind: 'issue', state: 'Todo' }] };
  const withField = (over: object) => ({ ...base, refs: [{ ...base.refs[0], ...over }] });
  check('nothing new is no change', scan.changedFront(base, withField({})), false);
  check('a new priority is written', scan.changedFront(base, withField({ priority: 2 })), true);
  check('a new project is written', scan.changedFront(base, withField({ project: 'P' })), true);
  check('new labels are written', scan.changedFront(base, withField({ labels: ['x'] })), true);
}

console.log('\nfolding two tasks together');
{
  const loser = { status: 'running', herdr: { paneId: 'p1' }, worktree: '/w', refs: [] };
  const kept = scan.carryClaim({ status: 'pr-open', refs: [] }, loser);
  check('the agent follows the work onto the task that stays', kept.herdr, { paneId: 'p1' });
  check('and so does its worktree', kept.worktree, '/w');
  check('a task being worked stays being worked', kept.status, 'running');
  check(
    'the keeper keeps its own agent',
    scan.carryClaim({ status: 'running', herdr: { paneId: 'p2' }, refs: [] }, loser).herdr,
    { paneId: 'p2' }
  );
}

check(
  'the query asks for every field the parser reads',
  ['assignedIssues', 'identifier', 'title', 'url', 'updatedAt', 'state', 'attachments'].filter(
    (f) => !scan.LINEAR_QUERY.includes(f)
  ),
  []
);
check('an empty response yields nothing', scan.parseLinear({}), {
  items: [],
  edges: [],
});

console.log('\nlinearToken');
check('no variable is absent', scan.linearToken({}).state, 'absent');
check(
  'an unresolved ref is its own state',
  scan.linearToken({ LINEAR_TOKEN: 'secret://op/x' }).state,
  'unresolved'
);
check(
  'a real value is present',
  scan.linearToken({ LINEAR_TOKEN: 'lin_api_x' }).state,
  'present'
);

console.log('\nchangedFront');
const refA = { ref: 'github:o/r#1', kind: 'pr', state: 'open', ci: 'passing' };
check(
  'an identical sweep is not a change',
  scan.changedFront(
    { title: 'x', refs: [refA] },
    { title: 'x', refs: [{ ...refA }] }
  ),
  false
);
check(
  'a ci flip is a change',
  scan.changedFront(
    { title: 'x', refs: [refA] },
    { title: 'x', refs: [{ ...refA, ci: 'failing' }] }
  ),
  true
);
check(
  'a new ref is a change',
  scan.changedFront(
    { title: 'x', refs: [refA] },
    { title: 'x', refs: [refA, { ref: 'linear:A-1', kind: 'issue' }] }
  ),
  true
);
check(
  'a title arriving is a change',
  scan.changedFront({ title: '', refs: [] }, { title: 'now known', refs: [] }),
  true
);
check(
  'an unrelated field is not',
  scan.changedFront(
    { title: 'x', refs: [], confidence: 'high' },
    { title: 'x', refs: [], confidence: 'high' }
  ),
  false
);
check(
  'a status move is a change, or the record never gets written',
  scan.changedFront(
    { title: 'x', refs: [], status: 'triaged' },
    { title: 'x', refs: [], status: 'pr-open' }
  ),
  true
);

console.log('\nprs linked from an assigned issue');
{
  const linked = scan.parseGithub({
    viewer: { login: 'me' },
    issues: {
      nodes: [
        {
          url: 'https://github.com/o/r/issues/1',
          title: 'a bug',
          state: 'OPEN',
          closedByPullRequestsReferences: {
            nodes: [
              {
                url: 'https://github.com/o/r/pull/9',
                title: 'fix it',
                state: 'OPEN',
                author: { login: 'contributor' },
                headRefName: 'fix',
                baseRefName: 'main',
              },
              {
                url: 'https://github.com/o/r/pull/5',
                title: 'mine',
                state: 'OPEN',
                author: { login: 'Me' },
              },
            ],
          },
        },
      ],
    },
    prs: {
      nodes: [{ url: 'https://github.com/o/r/pull/5', title: 'mine', state: 'OPEN', author: { login: 'me' } }],
    },
  });
  const by = (ref: string) => linked.items.find((i: any) => i.ref === ref);
  check('a community pr against the issue is picked up', Boolean(by('github:o/r#9')), true);
  check('and marked as somebody else\'s', by('github:o/r#9').theirs, true);
  check('with its author', by('github:o/r#9').author, 'contributor');
  check('your own pr is not, whatever the login\'s case', by('github:o/r#5').theirs, false);
  check('a pr seen from both sides appears once', linked.items.filter((i: any) => i.ref === 'github:o/r#5').length, 1);
  check(
    'and the pr is tied to the issue it closes',
    linked.edges.some((e: string[]) => e[0] === 'github:o/r#9' && e[1] === 'github:o/r#1'),
    true
  );
}

console.log('\na draft that was closed');
{
  const one = (node: unknown) =>
    scan.parseGithub({ viewer: { login: 'me' }, issues: { nodes: [] }, prs: { nodes: [node] } }).items[0];
  const node = (state: string, isDraft: boolean) => ({ url: 'https://github.com/o/r/pull/3', state, isDraft, author: { login: 'me' } });
  check('an open draft is a draft', one(node('OPEN', true)).state, 'draft');
  check('a closed draft is closed, not still a draft', one(node('CLOSED', true)).state, 'closed');
  check('a merged draft is merged', one(node('MERGED', true)).state, 'merged');
  check('an open pr that is not a draft is open', one(node('OPEN', false)).state, 'open');
}

console.log('\nrefs that left the sweep');
{
  const held = [
    { front: { refs: [{ ref: 'github:o/r#1', kind: 'pr', state: 'open' }, { ref: 'github:o/r#2', kind: 'issue', state: 'open' }] } },
    { front: { refs: [{ ref: 'github:o/r#3', kind: 'pr', state: 'merged' }, { ref: 'linear:A-1', kind: 'issue', state: 'open' }] } },
  ];
  check(
    'an open pr the sweep no longer returns is asked about by name',
    scan.strays(held, ['github:o/r#2']),
    ['github:o/r#1']
  );
  check('a ref the sweep did return is not', scan.strays(held, ['github:O/R#1', 'github:o/r#2']), []);
  check('an already-merged pr is not rechecked forever', scan.strays(held, []).includes('github:o/r#3'), false);
  check('linear refs are not GitHub\'s to answer for', scan.strays(held, []).includes('linear:A-1'), false);
  check(
    'the refetch query takes only well-formed GitHub refs',
    (scan.refetchQuery(['github:o/r#7', 'linear:A-1', 'github:o"/x#1']).match(/issueOrPullRequest/g) ?? []).length,
    1
  );
  check('and is null when there is nothing to ask', scan.refetchQuery(['linear:A-1']), null);
  check(
    'a refetch response folds into the sweep\'s shape',
    Object.keys(
      scan.foldRefetch({
        viewer: { login: 'me' },
        r0: { issueOrPullRequest: { __typename: 'PullRequest', url: 'u' } },
        r1: { issueOrPullRequest: { __typename: 'Issue', url: 'v' } },
        r2: { issueOrPullRequest: null },
      })
    ).join(','),
    'viewer,issues,prs'
  );
}

console.log('\nimpliedStatus');
const openPr = { ref: 'github:o/r#1', kind: 'pr', state: 'open' };
check(
  'a new task with an open pr is pr-open, not triaged',
  scan.impliedStatus(null, [openPr]),
  'pr-open'
);
check(
  'a new task with only an issue stays triaged',
  scan.impliedStatus(null, [
    { ref: 'github:o/r#2', kind: 'issue', state: 'open' },
  ]),
  'triaged'
);
check(
  'an unclaimed record advances when a pr shows up',
  scan.impliedStatus({ status: 'triaged' }, [openPr]),
  'pr-open'
);
check(
  'a lifecycle an agent owns is never overwritten',
  scan.impliedStatus({ status: 'running' }, [openPr]),
  'running'
);
check(
  'nor is a terminal one',
  scan.impliedStatus({ status: 'dismissed' }, [openPr]),
  'dismissed'
);
check(
  'a task whose only pr closed unmerged is untouched again',
  scan.impliedStatus({ status: 'pr-open' }, [{ ...openPr, state: 'closed' }]),
  'triaged'
);
check(
  'a merged pr keeps pr-open rather than sending the task back to the start',
  scan.impliedStatus({ status: 'pr-open' }, [{ ...openPr, state: 'merged' }]),
  'pr-open'
);
check(
  'a merged pr does not imply anything — closing is a human call',
  scan.impliedStatus({ status: 'triaged' }, [{ ...openPr, state: 'merged' }]),
  'triaged'
);

console.log('\nend to end: a ticket, two issues and a pr become one task');
const all = {
  items: [
    ...scan.parseGithub(ghFixture).items,
    ...scan.parseLinear(linFixture).items,
  ],
  edges: [
    ...scan.parseGithub(ghFixture).edges,
    ...scan.parseLinear(linFixture).edges,
  ],
};
check('three refs, one piece of work', refs.groupWork(all.items, all.edges).length, 1);

console.log('\ntheme packs');
{
  const themes = require('./themes');
  const fs = require('node:fs');
  const os = require('node:os');
  const path = require('node:path');

  const builtin = themes.discover([themes.BUILTIN]);
  check('four packs ship', builtin.map((p: any) => p.id).join(','), 'banjo,mario64,metroid,oot');
  check(
    'and every one validates',
    builtin.filter((p: any) => p.problems.length).map((p: any) => p.id),
    []
  );

  const oot = path.join(themes.BUILTIN, 'oot');
  check('an asset inside the pack resolves', Boolean(themes.resolveAsset(oot, 'icons/rupee.svg')), true);
  check('a path that climbs out does not', themes.resolveAsset(oot, '../../package.json'), null);
  check('nor does an absolute one', themes.resolveAsset(oot, '/etc/passwd'), null);
  check('nor a sibling pack', themes.resolveAsset(oot, '../banjo/icons/jiggy.svg'), null);
  check('nor a file type a pack has no business serving', themes.resolveAsset(oot, 'theme.json'), null);

  const good = JSON.parse(fs.readFileSync(path.join(oot, 'theme.json'), 'utf-8'));
  check('the shipped manifest has no problems', themes.validate(good, oot), []);
  check(
    'a token that could break out of its declaration is refused',
    themes.validate({ ...good, tokens: { '--bg': 'red; } body { display: none' } }, oot).length > 0,
    true
  );
  check(
    'a missing icon slot is named',
    themes.validate({ ...good, icons: { ...good.icons, mine: undefined } }, oot),
    ['icons.mine is required']
  );
  check(
    'an icon outside the pack is refused',
    themes.validate({ ...good, icons: { ...good.icons, logo: '../../secret.png' } }, oot).length,
    1
  );
  check(
    'a pack may not reorder the columns',
    themes.validate({ ...good, layout: { columns: ['mine', 'active', 'review', 'todo'] } }, oot),
    ['layout.columns is not supported: column order is fixed']
  );
  check(
    'a pack may carry several backdrops, images and videos',
    themes.validate(
      { ...good, backdrops: ['icons/rupee.svg', { src: 'icons/x.mp4', loop: false, then: 'icons/rupee.svg' }] },
      null
    ),
    []
  );
  check(
    'a backdrop has to be an image or a video',
    themes.validate({ ...good, backdrops: ['sfx/act.wav'] }, oot),
    ['backdrops[0].src: sfx/act.wav is not one of .svg .png .webp .gif .jpg .jpeg .mp4 .webm']
  );
  check(
    'what a video settles on has to be a still',
    themes.validate({ ...good, backdrops: [{ src: 'icons/rupee.svg', then: 'icons/x.mp4' }] }, null),
    ['backdrops[0].then: icons/x.mp4 is not one of .svg .png .webp .gif .jpg .jpeg']
  );
  check(
    'the old single backdrop key is refused with a pointer to the new one',
    themes.validate({ ...good, backdrop: 'icons/rupee.svg' }, oot),
    ['backdrop is now a list: use backdrops']
  );
  check(
    'a pack may carry several music tracks, with titles',
    themes.validate({ ...good, music: ['sfx/act.wav', { src: 'sfx/move.wav', title: 'Menu' }] }, oot),
    []
  );
  check(
    'music has to be audio',
    themes.validate({ ...good, music: ['icons/rupee.svg'] }, oot),
    ['music[0].src: icons/rupee.svg is not one of .wav .mp3 .ogg']
  );
  check(
    'and has to be a list',
    themes.validate({ ...good, music: 'sfx/act.wav' }, oot),
    ['music must be a list of tracks']
  );
  check(
    'an unknown sound slot is refused',
    themes.validate({ ...good, sfx: { fanfare: 'sfx/act.wav' } }, oot),
    ['sfx.fanfare is not a known sound']
  );

  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'themes-spec-'));
  const src = path.join(tmp, 'src', 'oot');
  fs.cpSync(oot, src, { recursive: true });
  fs.writeFileSync(
    path.join(src, 'theme.json'),
    JSON.stringify({ ...good, name: 'My Ocarina' })
  );
  const user = path.join(tmp, 'user');
  check('a valid pack installs', themes.install(src, user).problems, []);
  check(
    'and a user pack replaces the built-in one with its id',
    themes.discover([themes.BUILTIN, user]).find((p: any) => p.id === 'oot').manifest.name,
    'My Ocarina'
  );
  fs.rmSync(path.join(src, 'icons', 'rupee.svg'));
  check(
    'a pack missing a file it names is not installed',
    themes.install(src, path.join(tmp, 'user2')).problems,
    ['icons.todo: icons/rupee.svg does not exist']
  );
  check('and nothing was copied', fs.existsSync(path.join(tmp, 'user2', 'oot')), false);
  fs.rmSync(tmp, { recursive: true, force: true });
}

console.log('\nslack review message');
{
  const slack = require('./ui/slack');
  const prs = [
    { label: 'nrwl/nx#37880', title: 'fix(core): a <fast> graph', url: 'https://github.com/nrwl/nx/pull/37880' },
    { label: 'nrwl/nx#37881', title: null, url: 'https://github.com/nrwl/nx/pull/37881' },
  ];
  check(
    'one anchor per PR under the ask, with the title escaped',
    slack.reviewHtml(prs),
    '<div>Could I get some eyes on these PRs?</div>' +
      '<div>• <a href="https://github.com/nrwl/nx/pull/37880">#37880</a> fix(core): a &lt;fast&gt; graph</div>' +
      '<div>• <a href="https://github.com/nrwl/nx/pull/37881">#37881</a></div>'
  );
  check(
    'a single PR is asked for as one',
    slack.reviewHtml([prs[1]]).startsWith('<div>Could I get some eyes on this PR?</div>'),
    true
  );
  check(
    'a url is escaped inside its href',
    slack.reviewHtml([{ label: 'a/b#1', title: null, url: 'https://x/1?a=1&b="2"' }]).includes(
      'href="https://x/1?a=1&amp;b=&quot;2&quot;"'
    ),
    true
  );
}

console.log('\nworktree cleanup');
{
  const worktrees = require('./worktrees');
  const fs = require('node:fs');
  const os = require('node:os');
  const path = require('node:path');
  const { execFileSync } = require('node:child_process');

  const tmp = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'wt-spec-')));
  const repo = path.join(tmp, 'demo');
  fs.mkdirSync(repo);
  const git = (cwd: string, ...args: string[]) =>
    execFileSync('git', ['-c', 'user.name=t', '-c', 'user.email=t@t', ...args], {
      cwd,
      encoding: 'utf-8',
      stdio: ['ignore', 'pipe', 'pipe'],
    });
  git(repo, 'init', '-q', '-b', 'main');
  fs.writeFileSync(path.join(repo, 'a.txt'), 'a');
  fs.writeFileSync(path.join(repo, '.gitignore'), 'node_modules\n');
  git(repo, 'add', '.');
  git(repo, 'commit', '-q', '-m', 'init');
  // somebody's work in progress in the main checkout, which must survive all of this
  fs.writeFileSync(path.join(repo, 'wip.txt'), 'mine');

  const saved = process.env.WORK_CHECKOUTS;
  process.env.WORK_CHECKOUTS = JSON.stringify({ 'o/demo': repo });

  const make = (name: string) => {
    const wt = path.join(tmp, name);
    git(repo, 'worktree', 'add', '-q', '-b', name, wt, 'main');
    fs.writeFileSync(path.join(wt, 'fix.txt'), 'fix');
    git(wt, 'add', '.');
    git(wt, 'commit', '-q', '-m', 'fix');
    return wt;
  };
  const task = (name: string, wt: string, prState: string, over = {}) => ({
    id: `t-${name}`,
    front: front({
      status: 'pr-open',
      branch: name,
      worktree: wt,
      refs: [pr('github:o/demo#1', { state: prState })],
      ...over,
    }),
  });
  const branches = () => git(repo, 'branch', '--format=%(refname:short)').split('\n');

  const merged = make('merged-fix');
  fs.mkdirSync(path.join(repo, 'node_modules'));
  fs.symlinkSync(path.join(repo, 'node_modules'), path.join(merged, 'node_modules'), 'dir');
  const done = worktrees.cleanup(task('merged-fix', merged, 'merged'));
  check('a finished task\'s worktree is removed', done.removed, true);
  check('and is gone from disk', fs.existsSync(merged), false);
  check('a squash-merged branch is deleted because GitHub says it merged', branches().includes('merged-fix'), false);

  const dirty = make('dirty-fix');
  fs.writeFileSync(path.join(dirty, 'unsaved.txt'), 'only copy');
  const kept = worktrees.cleanup(task('dirty-fix', dirty, 'merged'));
  check('a worktree with work left in it is kept', kept.removed, false);
  check('and says why', kept.why, '1 uncommitted change(s) left in it');
  check('with the work still there', fs.existsSync(path.join(dirty, 'unsaved.txt')), true);

  const closed = make('closed-fix');
  const dropped = worktrees.cleanup(task('closed-fix', closed, 'closed'));
  check('a closed pr\'s worktree is removed too', dropped.removed, true);
  check('but its unmerged branch is kept', dropped.branch, 'kept');

  check(
    'a record pointing at the main checkout is refused',
    worktrees.cleanup(task('evil', repo, 'merged')).why,
    'not a linked worktree of its checkout'
  );
  check('and the main checkout\'s uncommitted work is untouched', fs.readFileSync(path.join(repo, 'wip.txt'), 'utf-8'), 'mine');
  check(
    'a dry run removes nothing',
    (worktrees.cleanup(task('dirty-fix', closed, 'merged'), { dryRun: true }).removed, fs.existsSync(dirty)),
    true
  );
  check(
    'only finished tasks with a worktree are candidates',
    worktrees
      .finished([
        task('a', '/x', 'merged'),
        task('b', '/y', 'open'),
        { id: 't-c', front: front({ status: 'done' }) },
      ])
      .map((r: any) => r.id),
    ['t-a']
  );

  // provisioning: one worktree per issue, cut from the base, never from HEAD
  git(repo, 'checkout', '-q', '-b', 'somebody-elses-branch');
  fs.writeFileSync(path.join(repo, 'b.txt'), 'not for the pr');
  git(repo, 'add', 'b.txt');
  git(repo, 'commit', '-q', '-m', 'local only');
  const origin = path.join(tmp, 'origin.git');
  git(tmp, 'clone', '-q', '--bare', repo, origin);
  git(repo, 'remote', 'add', 'origin', origin);
  git(repo, 'fetch', '-q', 'origin');
  const issueWt = path.join(tmp, 'wts', 'issue-7');
  const made = worktrees.provision({ checkout: repo, worktree: issueWt, branch: 'fix/issue-7', base: 'origin/main' });
  check('a worktree is made for the issue', made.problem ?? fs.existsSync(issueWt), true);
  check('on its own branch', git(issueWt, 'rev-parse', '--abbrev-ref', 'HEAD').trim(), 'fix/issue-7');
  check('cut from the base, not from whatever the checkout is on', fs.existsSync(path.join(issueWt, 'b.txt')), false);
  check('with node_modules linked in', fs.lstatSync(path.join(issueWt, 'node_modules')).isSymbolicLink(), true);
  check('the checkout itself did not move', git(repo, 'rev-parse', '--abbrev-ref', 'HEAD').trim(), 'somebody-elses-branch');
  check('and its uncommitted work is still there', fs.readFileSync(path.join(repo, 'wip.txt'), 'utf-8'), 'mine');
  check(
    'a second launch reuses the worktree',
    worktrees.provision({ checkout: repo, worktree: issueWt, branch: 'fix/issue-7', base: 'origin/main' }).reused,
    true
  );
  check(
    'but not one sitting on a different branch',
    Boolean(worktrees.provision({ checkout: repo, worktree: issueWt, branch: 'fix/issue-8', base: 'origin/main' }).problem),
    true
  );

  if (saved === undefined) delete process.env.WORK_CHECKOUTS;
  else process.env.WORK_CHECKOUTS = saved;
  fs.rmSync(tmp, { recursive: true, force: true });
}

console.log(failures ? `\n${failures} FAILURE(S)` : '\nall green');
process.exit(failures ? 1 : 0);
