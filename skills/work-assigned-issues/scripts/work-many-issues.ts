/**
 * work-many-issues — fan issue-fixing workers out across herdr tabs under a slot budget.
 *
 * Run with: tsx ~/.claude/skills/work-assigned-issues/scripts/work-many-issues.ts [flags]
 *
 * Scheduling follows review-many-prs' model: FIFO slots,
 * a startup floor before any terminal-looking status is believed, and a DURABLE
 * record as the authoritative completion signal instead of multiplexer state.
 * What differs is the signal itself. A worker reports its own outcome through
 * `skbd set`, because only the worker knows whether the bug reproduced.
 */
import { execFile, spawnSync } from 'node:child_process';
import * as fs from 'node:fs';
import * as os from 'node:os';
import * as path from 'node:path';

import { SlotPool, startupGrace } from './scheduling';

const REPO = process.env.NX_REPO_PATH ?? path.join(os.homedir(), 'repos', 'nx');
const WORKTREE_ROOT =
  process.env.ISSUE_WORKTREE_ROOT ??
  path.join(os.homedir(), 'repos', 'worktrees', 'nx');
const CONCURRENCY = int(process.env.CONCURRENCY, 3);
const BATCH_LIMIT = int(process.env.BATCH_LIMIT, 10);
const MIN_CONFIDENCE = num(process.env.MIN_CONFIDENCE, 0.6);
const TICK_MS = int(process.env.TICK_SECS, 30) * 1000;
const SETTLE_TIMEOUT_MS = int(process.env.SETTLE_TIMEOUT_MS, 90 * 60 * 1000);
const RESUME_TIMEOUT_MS = int(
  process.env.RESUME_TIMEOUT_MS,
  24 * 60 * 60 * 1000
);
const MIN_RUN_SECS = int(process.env.MIN_RUN_SECS, 90);
const BASE_REF = process.env.ISSUE_BASE_REF ?? 'origin/master';

// `skbd` lives in its own repo, symlinked into ~/.local/bin. SKBD_CLI overrides
// it for a checkout that is not installed.
const SKBD_CLI = process.env.SKBD_CLI ?? 'work';
// Beside this script, wherever the skill is installed.
const PROMPT_TEMPLATE = path.join(__dirname, '..', 'references', 'worker-prompt.md');

/** Statuses a worker sets to say it is finished with the expensive part. */
const DONE_STATUSES = new Set([
  'pr-open',
  'not-reproducible',
  'failed',
  'done',
  'dismissed',
]);

type WorkState =
  | 'queued'
  | 'running'
  | 'needs-input'
  | 'pr-open'
  | 'not-reproducible'
  | 'failed'
  | 'skipped';

interface Issue {
  number: number;
  title: string;
  confidence: number;
  state: WorkState;
  note: string;
  branch: string;
  worktree: string;
  agent: string;
  pane?: string;
  tab?: string;
  startedAt: number;
  sawWorking: boolean;
}

function int(v: string | undefined, fallback: number): number {
  const n = v == null ? NaN : Number(v);
  return Number.isFinite(n) ? n : fallback;
}

function num(v: string | undefined, fallback: number): number {
  const n = v == null ? NaN : Number(v);
  return Number.isFinite(n) ? n : fallback;
}

const sleep = (ms: number) => new Promise<void>((r) => setTimeout(r, ms));
const log = (msg: string) =>
  console.log(`[${new Date().toTimeString().slice(0, 8)}] ${msg}`);

interface Ran {
  code: number;
  stdout: string;
  stderr: string;
}

function run(cmd: string, args: string[], cwd = REPO): Promise<Ran> {
  return new Promise((resolve) => {
    execFile(
      cmd,
      args,
      { cwd, maxBuffer: 32 * 1024 * 1024 },
      (err, stdout, stderr) => {
        const code = err
          ? typeof (err as any).code === 'number'
            ? (err as any).code
            : 1
          : 0;
        resolve({ code, stdout: stdout ?? '', stderr: stderr ?? '' });
      }
    );
  });
}

/** herdr answers with JSON on stdout and reports errors as JSON on STDERR with exit 1. */
async function herdr(args: string[]) {
  const { code, stdout, stderr } = await run('herdr', args);
  let json: any = null;
  try {
    json = JSON.parse(stdout || stderr || 'null');
  } catch {
    /* non-JSON output stays null */
  }
  return { ok: code === 0, json, errCode: json?.error?.code ?? '' };
}

function cli(args: string[]): Ran {
  const r = spawnSync(SKBD_CLI, args, { encoding: 'utf-8' });
  return {
    code: r.status ?? 1,
    stdout: r.stdout ?? '',
    stderr: r.stderr ?? '',
  };
}

/** Fire-and-forget: a record write must never fail a batch that is otherwise fine. */
function record(args: string[]) {
  const r = cli(args);
  if (r.code !== 0 && r.stderr) log(`skbd: ${r.stderr.trim()}`);
}

function recordStatus(n: number): string | null {
  const r = cli(['list', '--all', '--json']);
  if (r.code !== 0) return null;
  try {
    const rows = JSON.parse(r.stdout) as Array<{
      refs: Array<{ ref: string; kind: string }>;
      status: string;
    }>;
    return toStagedRows(rows).find((x) => x.issue === n)?.status ?? null;
  } catch {
    return null;
  }
}

/**
 * The status out of `herdr agent get`, which nests it under `result.agent`.
 *
 * Reading the wrong key returns `unknown` for a live agent, which silently
 * disables every branch below that watches for one — a blocked child then looks
 * exactly like a healthy one.
 */
export function statusOfAgentGet(json: unknown): string {
  const agent = (json as { result?: { agent?: { agent_status?: unknown } } })
    ?.result?.agent;
  return typeof agent?.agent_status === 'string'
    ? agent.agent_status
    : 'unknown';
}

async function agentStatus(name: string): Promise<string> {
  const got = await herdr(['agent', 'get', name]);
  if (!got.ok) return got.errCode === 'not_found' ? 'gone' : 'unknown';
  return statusOfAgentGet(got.json);
}

function promptAndWait(name: string, text: string) {
  return herdr([
    'agent',
    'prompt',
    name,
    text,
    '--wait',
    '--timeout',
    String(SETTLE_TIMEOUT_MS),
  ]);
}

function waitWorking(name: string) {
  return herdr([
    'agent',
    'wait',
    name,
    '--until',
    'working',
    '--timeout',
    String(RESUME_TIMEOUT_MS),
  ]);
}

// --------------------------------------------------------------- preconditions

/**
 * What has to be true before any worker starts.
 *
 * A dirty host checkout is not one of them. Every worker gets its own worktree
 * cut from the remote base, and `git worktree add` reads neither the host's
 * files nor its index, so uncommitted work there is not at risk and is no
 * reason to refuse. The hazard that is real, a polygraph session binding to
 * the host path and resetting its branch (2026-09-09, 12 commits lost), is
 * checked by each worker against its own session before it does anything.
 */
async function preflight(): Promise<string[]> {
  const problems: string[] = [];

  if (process.env.HERDR_ENV !== '1') {
    problems.push(
      'HERDR_ENV is not 1 — this driver creates herdr tabs for its children'
    );
  }
  if (!process.env.HERDR_WORKSPACE_ID) {
    problems.push('HERDR_WORKSPACE_ID is unset — cannot place child tabs');
  }
  // SKBD_CLI is a bare command resolved from PATH, so asking the filesystem
  // about it would always say missing. Ask it whether it runs instead.
  if (spawnSync(SKBD_CLI, ['--help'], { encoding: 'utf-8' }).status !== 0) {
    problems.push(
      `${SKBD_CLI} does not run — install skeinboard, or set SKBD_CLI to its path`
    );
  }
  if (!fs.existsSync(PROMPT_TEMPLATE)) {
    problems.push(`missing ${PROMPT_TEMPLATE}`);
  }

  const auth = await run('gh', ['auth', 'status']);
  if (auth.code !== 0) problems.push('gh is not authenticated');

  const who = await run('polygraph', ['whoami', '--json']);
  if (who.code !== 0) {
    problems.push(
      'polygraph is not authenticated — run `polygraph auth login`'
    );
  }

  return problems;
}

// ---------------------------------------------------------------- the worktree

/**
 * Branch from the remote base explicitly. A session worktree created from local
 * HEAD silently carries the current branch's unmerged commits into the PR —
 * measured on PR #35945, which shipped 6 foreign commits.
 */
async function makeWorktree(issue: Issue): Promise<string | null> {
  fs.mkdirSync(WORKTREE_ROOT, { recursive: true });

  const fetched = await run('git', ['fetch', 'origin', 'master']);
  if (fetched.code !== 0) return `git fetch failed: ${fetched.stderr.trim()}`;

  // A relaunch finds the worktree from the last attempt. If it is still on this
  // issue's branch it is the same work and is picked up where it stopped.
  if (fs.existsSync(issue.worktree)) {
    const head = await run('git', ['rev-parse', '--abbrev-ref', 'HEAD'], issue.worktree);
    if (head.code === 0 && head.stdout.trim() === issue.branch) return null;
    return `${issue.worktree} exists but is not on ${issue.branch} — remove it or pass a different root`;
  }

  const added = await run('git', [
    'worktree',
    'add',
    '-b',
    issue.branch,
    issue.worktree,
    BASE_REF,
  ]);
  if (added.code !== 0)
    return `git worktree add failed: ${added.stderr.trim()}`;

  // A session worktree ships no node_modules, so vitest cannot resolve
  // vitest/config. Both levels are required: the root resolves vitest, the
  // package one resolves nx's own deps.
  for (const rel of [
    'node_modules',
    path.join('packages', 'nx', 'node_modules'),
  ]) {
    const donor = path.join(REPO, rel);
    if (!fs.existsSync(donor)) continue;
    const link = path.join(issue.worktree, rel);
    fs.mkdirSync(path.dirname(link), { recursive: true });
    try {
      fs.symlinkSync(donor, link, 'dir');
    } catch (err: any) {
      if (err.code !== 'EEXIST') return `symlink ${rel} failed: ${err.message}`;
    }
  }

  return null;
}

// -------------------------------------------------------------------- launching

function workerPrompt(issue: Issue): string {
  const template = fs.readFileSync(PROMPT_TEMPLATE, 'utf-8');
  const body = template.replace(/^---\n[\s\S]*?\n---\n/, '');
  return body
    .replaceAll('{{ISSUE}}', String(issue.number))
    .replaceAll('{{TITLE}}', issue.title)
    .replaceAll('{{BRANCH}}', issue.branch)
    .replaceAll('{{WORKTREE}}', issue.worktree)
    .replaceAll('{{BASE_REF}}', BASE_REF)
    .trim();
}

async function launch(issue: Issue): Promise<boolean> {
  const existing = await herdr(['agent', 'get', issue.agent]);
  if (existing.ok) {
    issue.note = `agent ${issue.agent} already live — close that tab first`;
    return false;
  }

  const wtErr = await makeWorktree(issue);
  if (wtErr) {
    issue.note = wtErr;
    return false;
  }

  const created = await herdr([
    'tab',
    'create',
    '--workspace',
    process.env.HERDR_WORKSPACE_ID!,
    '--cwd',
    issue.worktree,
    '--label',
    issue.agent,
    '--no-focus',
  ]);
  const pane: string | undefined = created.json?.result?.root_pane?.pane_id;
  if (!pane) {
    issue.note = `tab create failed: ${created.errCode || 'unknown'}`;
    return false;
  }
  issue.pane = pane;
  issue.tab = created.json?.result?.tab?.tab_id;

  // A freshly created pane is not always at its shell prompt on the first ask.
  for (let attempt = 1; ; attempt++) {
    const started = await herdr([
      'agent',
      'start',
      issue.agent,
      '--kind',
      'claude',
      '--pane',
      pane,
      '--timeout',
      '120000',
    ]);
    if (started.ok) break;
    if (attempt >= 3) {
      issue.note = `agent start failed in ${pane} after ${attempt} tries`;
      return false;
    }
    await sleep(3000);
  }

  issue.startedAt = Date.now() / 1000;
  record([
    'field',
    String(issue.number),
    '--agent',
    issue.agent,
    '--branch',
    issue.branch,
    '--worktree',
    issue.worktree,
  ]);
  return true;
}

// --------------------------------------------------------------------- watching

/**
 * The worker's own record is authoritative, and multiplexer state only
 * corroborates it. herdr classifies terminal UI, so `blocked` cannot tell a
 * permission dialog from real work, and secreq's out-of-band gh consent never
 * reaches `blocked` at all.
 */
async function watch(issue: Issue, board: Board): Promise<WorkState> {
  const name = issue.agent;
  let settled = promptAndWait(name, workerPrompt(issue));

  for (;;) {
    const ticker = sleep(TICK_MS).then(() => 'tick' as const);
    const winner = await Promise.race([
      settled.then(() => 'settled' as const),
      ticker,
    ]);

    const status = await agentStatus(name);
    if (status === 'working') issue.sawWorking = true;

    const recorded = recordStatus(issue.number);
    if (recorded && DONE_STATUSES.has(recorded)) {
      return recorded === 'pr-open'
        ? 'pr-open'
        : recorded === 'not-reproducible'
          ? 'not-reproducible'
          : 'failed';
    }

    if (status === 'blocked') {
      const age = Math.round(Date.now() / 1000 - issue.startedAt);
      board.set(issue, 'needs-input', `waiting on input (${age}s in)`);
      log(`#${issue.number} NEEDS INPUT — herdr agent focus ${name}`);
      await waitWorking(name);
      issue.sawWorking = true;
      board.set(issue, 'running');
      settled = promptAndWait(name, '');
      continue;
    }

    const terminalLooking =
      status === 'gone' || status === 'idle' || status === 'done';
    if (terminalLooking) {
      const owed = startupGrace(issue, Date.now(), MIN_RUN_SECS);
      if (owed > 0) {
        await sleep(Math.min(owed, TICK_MS));
        continue;
      }
      // Claude Code ends its turn while its own background shells keep running,
      // and the harness re-invokes it when one exits. Only a child with no
      // recorded progress and no live agent is actually dead.
      if (!recorded || recorded === 'queued' || recorded === 'running') {
        issue.note = `child settled at "${recorded ?? 'no record'}" without reporting an outcome`;
        return 'failed';
      }
    }

    if (winner === 'settled' && !terminalLooking) {
      settled = promptAndWait(name, '');
    }
  }
}

// ----------------------------------------------------------------------- board

class Board {
  readonly issues: Issue[] = [];

  count(...states: WorkState[]) {
    return this.issues.filter((i) => states.includes(i.state)).length;
  }

  set(issue: Issue, state: WorkState, note = '') {
    issue.state = state;
    issue.note = note;
    if (state === 'skipped') return;
    record([
      'set',
      String(issue.number),
      state,
      ...(note ? ['--note', note] : []),
    ]);
  }
}

async function workOne(issue: Issue, pool: SlotPool, board: Board) {
  const slot = await pool.acquire();
  try {
    board.set(issue, 'running');
    log(`#${issue.number} launching (${issue.title.slice(0, 60)})`);
    if (!(await launch(issue))) {
      board.set(issue, 'failed', issue.note);
      log(`#${issue.number} FAILED TO LAUNCH — ${issue.note}`);
      return;
    }
    const outcome = await watch(issue, board);
    board.set(issue, outcome, issue.note);
    log(`#${issue.number} ${outcome}${issue.note ? ` — ${issue.note}` : ''}`);
  } catch (err: any) {
    board.set(issue, 'failed', err.message);
    log(`#${issue.number} errored — ${err.message}`);
  } finally {
    slot.release();
  }
}

// ------------------------------------------------------------------ scheduling

interface StoreRow {
  id: string;
  status: string;
  title: string;
  confidence: string | null;
  refs: Array<{ ref: string; kind: string }>;
}

/**
 * The GitHub issue a task is about. A task can hold several refs, so the driver
 * takes the lowest-numbered GitHub issue — the one the branch and worktree are
 * named after — and skips a task that has no GitHub issue at all, because there
 * is nothing for `/reproduce-issue` to read.
 */
export function issueOfRow(row: StoreRow): number | null {
  const numbers = (row.refs ?? [])
    .filter((r) => r.kind === 'issue' && r.ref.startsWith('github:'))
    .map((r) => Number(r.ref.split('#')[1]))
    .filter((n) => Number.isFinite(n));
  return numbers.length ? Math.min(...numbers) : null;
}

export function toStagedRows(rows: StoreRow[]): StagedRow[] {
  return rows.flatMap((r) => {
    const issue = issueOfRow(r);
    return issue
      ? [
          {
            issue,
            task: r.id,
            status: r.status,
            title: r.title ?? '',
            confidence: r.confidence ?? '',
          },
        ]
      : [];
  });
}

interface StagedRow {
  issue: number;
  task: string;
  status: string;
  title: string;
  confidence: string;
}

/**
 * The queue is whatever the scoring pass staged, filtered by confidence and
 * capped. Only `triaged` rows are eligible: anything further along either ran
 * already or is running now.
 *
 * Named tasks skip both filters. `skbd spawn` sets the task `running` before the
 * agent it starts gets here, so a status filter would hand that agent an empty
 * queue, and an explicit id is the gate the confidence floor stands in for.
 */
export function pickQueue(
  rows: StagedRow[],
  minConfidence: number,
  limit: number,
  tasks: string[] = []
): StagedRow[] {
  const wanted = new Set(tasks);
  const eligible = wanted.size
    ? rows.filter((r) => wanted.has(r.task))
    : rows.filter(
        (r) => r.status === 'triaged' && Number(r.confidence) >= minConfidence
      );
  return eligible
    .sort((a, b) => Number(b.confidence) - Number(a.confidence))
    .slice(0, limit);
}

export function parseFlags(argv: string[]) {
  const get = (name: string, fallback: number) => {
    const i = argv.indexOf(`--${name}`);
    if (i >= 0 && argv[i + 1] != null) return Number(argv[i + 1]);
    const eq = argv.find((a) => a.startsWith(`--${name}=`));
    return eq ? Number(eq.slice(name.length + 3)) : fallback;
  };
  const tasks: string[] = [];
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (
      a === '--task' &&
      argv[i + 1] != null &&
      !argv[i + 1].startsWith('--')
    ) {
      tasks.push(argv[++i]);
    } else if (a.startsWith('--task=')) {
      tasks.push(a.slice('--task='.length));
    }
  }
  return {
    dryRun: argv.includes('--dry-run'),
    limit: get('limit', BATCH_LIMIT),
    concurrency: get('concurrency', CONCURRENCY),
    minConfidence: get('min-confidence', MIN_CONFIDENCE),
    tasks,
  };
}

async function main() {
  const flags = parseFlags(process.argv.slice(2));

  const listed = cli(['list', '--json']);
  if (listed.code !== 0) {
    throw new Error(`skbd list failed: ${listed.stderr.trim()}`);
  }
  const rows = toStagedRows(JSON.parse(listed.stdout || '[]') as StoreRow[]);
  const queue = pickQueue(rows, flags.minConfidence, flags.limit, flags.tasks);

  if (!queue.length) {
    console.log(
      flags.tasks.length
        ? `nothing to do: ${flags.tasks.join(', ')} ${flags.tasks.length > 1 ? 'hold' : 'holds'} no workable GitHub issue.`
        : `nothing to do: no "triaged" tasks at or above confidence ${flags.minConfidence}.\n` +
            'Run the selection and scoring pass first (see SKILL.md).'
    );
    return;
  }

  console.log(
    flags.tasks.length
      ? `queue: ${queue.length} issue(s) from ${flags.tasks.join(', ')}, concurrency ${flags.concurrency}`
      : `queue: ${queue.length} issue(s), concurrency ${flags.concurrency}, ` +
          `min confidence ${flags.minConfidence}`
  );
  for (const r of queue) {
    console.log(`  #${r.issue}  ${r.confidence}  ${r.title.slice(0, 70)}`);
  }

  if (flags.dryRun) {
    const problems = await preflight();
    console.log(
      problems.length
        ? `\npreflight would BLOCK:\n${problems.map((p) => `  - ${p}`).join('\n')}`
        : '\npreflight clean — rerun without --dry-run to launch'
    );
    return;
  }

  const problems = await preflight();
  if (problems.length) {
    console.error(
      `refusing to launch:\n${problems.map((p) => `  - ${p}`).join('\n')}`
    );
    process.exit(1);
  }

  const board = new Board();
  for (const r of queue) {
    board.issues.push({
      number: r.issue,
      title: r.title,
      confidence: Number(r.confidence),
      state: 'queued',
      note: '',
      branch: `fix/issue-${r.issue}`,
      worktree: path.join(WORKTREE_ROOT, `issue-${r.issue}`),
      agent: `issue-${r.issue}`,
      startedAt: Date.now() / 1000,
      sawWorking: false,
    });
    record(['set', String(r.issue), 'queued']);
  }

  const pool = new SlotPool(flags.concurrency);
  await Promise.all(board.issues.map((i) => workOne(i, pool, board)));

  console.log('\n=== batch summary');
  for (const i of board.issues) {
    console.log(
      `#${String(i.number).padEnd(6)} ${i.state.padEnd(18)} ${i.note || ''}`.trimEnd()
    );
  }
  const open = board.count('pr-open');
  console.log(
    `\n${open} draft PR(s) opened. Review them, then mark each task done or dismissed:\n` +
      '  work board'
  );
}

if (require.main === module) {
  main().catch((err) => {
    console.error(`work-many-issues: ${err.message}`);
    process.exit(1);
  });
}
