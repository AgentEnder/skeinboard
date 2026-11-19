/**
 * select — the deterministic half of candidate selection.
 *
 * One GraphQL call for every open issue assigned to the viewer, then the filters
 * that need no judgment. Emits a compact candidate file for the scoring pass;
 * it deliberately does NOT decide tractability, because no label encodes that.
 */

import { execFile } from 'node:child_process';
import * as fs from 'node:fs';
import * as os from 'node:os';
import * as path from 'node:path';

const REPO_OWNER = process.env.ISSUE_REPO_OWNER ?? 'nrwl';
const REPO_NAME = process.env.ISSUE_REPO_NAME ?? 'nx';
const ASSIGNEE = process.env.ISSUE_ASSIGNEE ?? '@me';

/** Enough of the report to judge the bug, bounded so scoring 60+ stays affordable. */
const BODY_BUDGET = int(process.env.BODY_BUDGET, 1200);

export interface RawIssue {
  number: number;
  title: string;
  createdAt: string;
  bodyText: string;
  labels: { nodes: Array<{ name: string }> };
  closedByPullRequestsReferences: {
    nodes: Array<{ number: number; state: string }>;
  };
  comments: { totalCount: number };
}

export interface Candidate {
  number: number;
  title: string;
  url: string;
  createdAt: string;
  labels: string[];
  scopes: string[];
  comments: number;
  hasReproLink: boolean;
  community: boolean;
  body: string;
}

export interface Rejection {
  number: number;
  title: string;
  reason: string;
}

function int(v: string | undefined, fallback: number): number {
  const n = v == null ? NaN : Number(v);
  return Number.isFinite(n) ? n : fallback;
}

function run(cmd: string, args: string[], input?: string): Promise<string> {
  return new Promise((resolve, reject) => {
    const child = execFile(
      cmd,
      args,
      { maxBuffer: 64 * 1024 * 1024 },
      (err, stdout, stderr) => {
        if (err) reject(new Error(stderr?.trim() || err.message));
        else resolve(stdout);
      }
    );
    if (input != null) {
      child.stdin!.end(input);
    }
  });
}

const labelsOf = (i: RawIssue) => i.labels.nodes.map((l) => l.name);

/**
 * The `nx report` block lists every installed plugin, so it implicates
 * everything and identifies nothing. Strip it before anything reads the body.
 */
export function stripReport(body: string): string {
  return body
    .replace(/Node\s*:[\s\S]*?(?=\n\s*\n|$)/i, '')
    .replace(/^\s*(NX\s+)?Report complete[\s\S]*$/im, '')
    .replace(/Registered Plugins:[\s\S]*?(?=\n\s*\n|$)/i, '')
    .replace(/Community plugins:[\s\S]*?(?=\n\s*\n|$)/i, '')
    .replace(/<!--[\s\S]*?-->/g, '')
    .trim();
}

/** A link to any repo other than nrwl/nx is a plausible reproduction. */
export function hasReproLink(body: string): boolean {
  const matches = body.match(/github\.com\/[\w.-]+\/[\w.-]+/gi) ?? [];
  return matches.some((m) => !/github\.com\/nrwl\/nx\b/i.test(m));
}

export function scopesOf(labels: string[]): string[] {
  return labels
    .filter((l) => l.startsWith('scope:'))
    .map((l) => l.slice('scope:'.length).trim());
}

/**
 * Scopes whose code does not live in this repo. A worker here cannot fix them,
 * and a draft PR against nrwl/nx would be noise on someone else's bug.
 */
export const FOREIGN_SCOPES = new Set(['nx-cloud', 'console']);

/**
 * The filters that need no judgment, in the order that makes a rejection most
 * informative. Returns a rejection reason, or null to keep the issue.
 */
export function hardReject(i: RawIssue): string | null {
  const labels = labelsOf(i);
  const openPrs = i.closedByPullRequestsReferences.nodes.filter(
    (p) => p.state === 'OPEN'
  );
  if (openPrs.length) {
    return `PR #${openPrs[0].number} is already open`;
  }
  const blocked = labels.find((l) => l.startsWith('blocked:'));
  if (blocked) return `${blocked} — waiting on someone else`;
  if (labels.includes('stale')) return 'stale — the bot countdown owns it';
  if (labels.includes('type: question / discussion')) {
    return 'question, not a defect';
  }
  const scopes = scopesOf(labels);
  const foreign = scopes.filter((s) => FOREIGN_SCOPES.has(s));
  if (scopes.length > 0 && foreign.length === scopes.length) {
    return `scope: ${foreign.join(', ')} lives in another repo`;
  }
  const body = stripReport(i.bodyText ?? '');
  if (body.length < 120) return 'body too thin to act on';
  return null;
}

export function toCandidate(i: RawIssue): Candidate {
  const labels = labelsOf(i);
  const body = stripReport(i.bodyText ?? '');
  return {
    number: i.number,
    title: i.title,
    url: `https://github.com/${REPO_OWNER}/${REPO_NAME}/issues/${i.number}`,
    createdAt: i.createdAt,
    labels,
    scopes: scopesOf(labels),
    comments: i.comments.totalCount,
    hasReproLink: hasReproLink(i.bodyText ?? ''),
    community: labels.includes('community'),
    body: body.slice(0, BODY_BUDGET),
  };
}

async function assignedNumbers(): Promise<number[]> {
  const out = await run('gh', [
    'issue',
    'list',
    '--repo',
    `${REPO_OWNER}/${REPO_NAME}`,
    '--assignee',
    ASSIGNEE,
    '--state',
    'open',
    '--limit',
    '500',
    '--json',
    'number',
  ]);
  return (JSON.parse(out) as Array<{ number: number }>).map((i) => i.number);
}

/**
 * One aliased query for the whole queue. The REST path needed three calls per
 * issue for the same fields, which is ~190 secreq consent prompts on this queue.
 */
async function fetchIssues(numbers: number[]): Promise<RawIssue[]> {
  if (!numbers.length) return [];
  const query = [
    `query { repository(owner: "${REPO_OWNER}", name: "${REPO_NAME}") {`,
    ...numbers.map((n) => `  i${n}: issue(number: ${n}) { ...F }`),
    '} }',
    `fragment F on Issue {
      number title createdAt bodyText
      labels(first: 20) { nodes { name } }
      closedByPullRequestsReferences(first: 10, includeClosedPrs: false) {
        nodes { number state }
      }
      comments { totalCount }
    }`,
  ].join('\n');

  const tmp = path.join(os.tmpdir(), `issue-select-${process.pid}.graphql`);
  fs.writeFileSync(tmp, query);
  try {
    const out = await run('gh', ['api', 'graphql', '-F', `query=@${tmp}`]);
    const data = JSON.parse(out).data?.repository ?? {};
    return Object.values(data).filter(Boolean) as RawIssue[];
  } finally {
    fs.rmSync(tmp, { force: true });
  }
}

async function main() {
  const outFile =
    process.argv[2] ?? path.join(os.tmpdir(), 'issue-candidates.json');

  const numbers = await assignedNumbers();
  const issues = await fetchIssues(numbers);

  const candidates: Candidate[] = [];
  const rejected: Rejection[] = [];
  for (const i of issues) {
    const reason = hardReject(i);
    if (reason) rejected.push({ number: i.number, title: i.title, reason });
    else candidates.push(toCandidate(i));
  }

  candidates.sort((a, b) => {
    if (a.community !== b.community) return a.community ? -1 : 1;
    if (a.hasReproLink !== b.hasReproLink) return a.hasReproLink ? -1 : 1;
    return b.number - a.number;
  });

  fs.writeFileSync(
    outFile,
    JSON.stringify(
      {
        repo: `${REPO_OWNER}/${REPO_NAME}`,
        assignee: ASSIGNEE,
        generatedAt: new Date().toISOString(),
        assigned: numbers.length,
        candidates,
        rejected,
      },
      null,
      2
    )
  );

  const tally = rejected.reduce<Record<string, number>>((acc, r) => {
    const key = r.reason.replace(/#\d+/, '#N').replace(/scope: .*/, 'scope: …');
    acc[key] = (acc[key] ?? 0) + 1;
    return acc;
  }, {});

  console.log(`assigned open issues : ${numbers.length}`);
  for (const [reason, n] of Object.entries(tally).sort((a, b) => b[1] - a[1])) {
    console.log(`  rejected ${String(n).padStart(3)}  ${reason}`);
  }
  console.log(`candidates for scoring: ${candidates.length}`);
  console.log(
    `  with a repro link    : ${candidates.filter((c) => c.hasReproLink).length}`
  );
  console.log(
    `  labelled community   : ${candidates.filter((c) => c.community).length}`
  );
  console.log(`\nwrote ${outFile}`);
}

if (require.main === module) {
  main().catch((err) => {
    console.error(`select: ${err.message}`);
    process.exit(1);
  });
}
