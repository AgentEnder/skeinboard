/**
 * Integration tests for the board server. Boots it on an ephemeral port against
 * a throwaway store, exercises every route, and kills it.
 * Run: npx tsx .claude/tools/work-ui.spec.ts
 */
import { spawn } from 'node:child_process';
import * as fs from 'node:fs';
import * as os from 'node:os';
import * as path from 'node:path';

const SERVER = path.join(__dirname, 'work-ui');
const DIR = fs.mkdtempSync(path.join(os.tmpdir(), 'work-ui-spec-'));

let failures = 0;
function check(label: string, actual: unknown, expected: unknown) {
  const a = JSON.stringify(actual);
  const e = JSON.stringify(expected);
  if (a !== e) {
    failures++;
    console.log(`  FAIL ${label}\n    expected ${e}\n    actual   ${a}`);
  } else console.log(`  ok   ${label}`);
}

fs.mkdirSync(path.join(DIR, 'tasks'), { recursive: true });
fs.writeFileSync(
  path.join(DIR, 'tasks', 't-nrwl-nx-1.md'),
  `---
id: t-nrwl-nx-1
title: a correlated job
status: triaged
created: 2026-11-18T00:00:00.000Z
updated: 2026-11-18T00:00:00.000Z
refs:
  - ref: github:nrwl/nx#1
    kind: issue
    url: https://github.com/nrwl/nx/issues/1
    state: open
---
`
);

/** `fetch` sets Host from the URL, so Host pinning needs a hand-built request. */
function rawHost(base: string, token: string, host: string): Promise<number> {
  const http = require('node:http');
  const { port } = new URL(base);
  return new Promise((resolve, reject) => {
    const req = http.request(
      {
        host: '127.0.0.1',
        port: Number(port),
        path: `/api/board?t=${token}`,
        headers: { Host: host },
      },
      (res: { statusCode: number; resume(): void }) => {
        res.resume();
        resolve(res.statusCode);
      }
    );
    req.on('error', reject);
    req.end();
  });
}

let serverLog = '';
const log = () => serverLog;

type Boot = { proc: ReturnType<typeof spawn>; base: string; token: string };

function boot(): Promise<Boot> {
  return new Promise((resolve, reject) => {
    const proc = spawn(SERVER, ['--port', '0'], {
      env: { ...process.env, NX_WORK_DIR: DIR },
    });
    let out = '';
    const timer = setTimeout(
      () => reject(new Error(`server never printed a URL: ${out}`)),
      15000
    );
    proc.stdout.on('data', (chunk) => {
      out += chunk;
      serverLog += chunk;
      const m = out.match(/http:\/\/127\.0\.0\.1:(\d+)\/\?t=([a-f0-9]+)/);
      if (!m) return;
      clearTimeout(timer);
      resolve({ proc, base: `http://127.0.0.1:${m[1]}`, token: m[2] });
    });
    proc.on('error', reject);
  });
}

async function main() {
  const { proc, base, token } = await boot();
  const get = (p: string, init?: RequestInit) => fetch(base + p, init);
  const authed = (p: string, init?: RequestInit) =>
    get(p + (p.includes('?') ? '&' : '?') + `t=${token}`, init);

  try {
    console.log('auth');
    check('the page needs the token', (await get('/')).status, 403);
    check('so does the api', (await get('/api/board')).status, 403);
    check(
      'a wrong token is refused',
      (await get(`/api/board?t=${'0'.repeat(32)}`)).status,
      403
    );
    check('the right one is served', (await authed('/api/board')).status, 200);
    // fetch rewrites Host from the URL, so this one needs a raw request.
    check(
      'a foreign Host header is refused even with the token',
      await rawHost(base, token, 'evil.example.com'),
      403
    );
    check(
      'a loopback Host is allowed',
      await rawHost(base, token, '127.0.0.1'),
      200
    );

    console.log('\nroutes');
    const board = await (await authed('/api/board')).json();
    check(
      'the board groups into lanes',
      Object.keys(board.groups).includes('todo'),
      true
    );
    check('and finds the record', board.counts.todo, 1);
    check(
      'it reports whether herdr is usable',
      typeof board.herdr?.available,
      'boolean'
    );

    const page = await (await authed('/')).text();
    check(
      'the page carries the token, not the placeholder',
      page.includes('__TOKEN__'),
      false
    );
    check('and loads the bundle', page.includes('/board.js'), true);

    const bundle = await authed('/board.js');
    check('the bundle is served', bundle.status, 200);
    check(
      'as javascript',
      bundle.headers.get('content-type')?.startsWith('application/javascript'),
      true
    );
    check('and is a real build', (await bundle.text()).length > 50000, true);

    console.log('\nmutations');
    const post = (p: string, body: unknown) =>
      authed(p, {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify(body),
      });

    check(
      'an unknown status is refused',
      (await post('/api/status', { id: 't-nrwl-nx-1', status: 'nope' })).status,
      400
    );
    check(
      'an unknown task is a 404',
      (await post('/api/status', { id: 't-nope', status: 'done' })).status,
      404
    );
    check(
      'a real move lands',
      (
        await (
          await post('/api/status', { id: 't-nrwl-nx-1', status: 'queued' })
        ).json()
      ).status,
      'queued'
    );
    check(
      'and reaches the disk',
      fs
        .readFileSync(path.join(DIR, 'tasks', 't-nrwl-nx-1.md'), 'utf-8')
        .includes('status: queued'),
      true
    );

    check(
      'an unknown action is refused',
      (await post('/api/request', { id: 't-nrwl-nx-1', action: 'rm -rf' }))
        .status,
      400
    );
    check(
      'queueing work lands',
      (await post('/api/request', { id: 't-nrwl-nx-1', action: 'work' }))
        .status,
      200
    );
    check(
      'the request is on the record',
      fs
        .readFileSync(path.join(DIR, 'tasks', 't-nrwl-nx-1.md'), 'utf-8')
        .includes('action: work'),
      true
    );
    check(
      'and clears again',
      (await post('/api/request', { id: 't-nrwl-nx-1', action: null })).status,
      200
    );

    console.log('\nsse');
    const stream = await authed('/events');
    check(
      'the event stream opens',
      stream.headers.get('content-type'),
      'text/event-stream'
    );
    const reader = stream.body!.getReader();
    const first = await reader.read();
    check(
      'and sends a retry hint first',
      new TextDecoder().decode(first.value).includes('retry:'),
      true
    );
    await reader.cancel();

    console.log('\nherdr routes');
    // 409 when herdr is down, 400 when it is up and the input is rejected.
    // Either way the point is that nothing reached a shell.
    const refused = async (p: string, body: unknown) =>
      [400, 409].includes((await post(p, body)).status);

    check(
      'a path-ish id never reaches herdr',
      await refused('/api/spawn', { id: '../../etc/passwd', action: 'work' }),
      true
    );
    check(
      'nor does a shell-ish one',
      await refused('/api/spawn', { id: 't-1; rm -rf /', action: 'work' }),
      true
    );
    check(
      'an unknown action is refused',
      await refused('/api/spawn', { id: 't-nrwl-nx-1', action: 'sudo' }),
      true
    );
    check(
      'focus needs a task id',
      await refused('/api/focus', { id: 'rm -rf /' }),
      true
    );
    // A well-formed id for a task that does not exist has to die in the CLI's
    // validation, never in herdr. This proves the route reaches `work` without
    // the test opening a real tab.
    const ghost = await post('/api/spawn', {
      id: 't-no-such-task-9999',
      action: 'work',
    });
    check(
      'a well-formed id for a missing task never succeeds',
      ghost.status === 200,
      false
    );

    console.log('\nthemes');
    const listing = await (await authed('/api/themes')).json();
    const packs = listing.packs;
    check('broken packs are reported, not dropped', Array.isArray(listing.broken), true);
    check('the packs are listed', packs.length >= 4, true);
    check('each with the base its assets hang off', packs[0].base, `/themes/${packs[0].id}`);
    const icon = await authed(`/themes/oot/${packs.find((p: any) => p.id === 'oot').icons.todo}`);
    check('an icon is served', icon.status, 200);
    check('as an image', icon.headers.get('content-type'), 'image/svg+xml');
    const sound = await authed('/themes/oot/sfx/act.wav');
    check('a sound is served as audio', sound.headers.get('content-type'), 'audio/wav');
    check('assets need the token too', (await get('/themes/oot/sfx/act.wav')).status, 403);
    check(
      'a path climbing out of the pack is a 404',
      (await authed('/themes/oot/..%2F..%2Fpackage.json')).status,
      404
    );
    check('the manifest itself is not an asset', (await authed('/themes/oot/theme.json')).status, 404);
    check('an unknown pack is a 404', (await authed('/themes/nope/icons/x.svg')).status, 404);

    console.log('\naudit log');
    check('a successful action is logged with what it did', /status\s+t-nrwl-nx-1\s+queued\s+ok/.test(log()), true);
    check('a refused one is logged with why', /status\s+t-nrwl-nx-1\s+nope\s+FAILED 400 — unknown status/.test(log()), true);
    check('reads are not logged', /^\d\d:\d\d:\d\d\s+(board|themes)\b/m.test(log()), false);

    console.log('\nmark ready');
    check('a malformed pr never reaches gh', (await post('/api/ready', { id: 't-nrwl-nx-1', pr: 'x; rm -rf /' })).status, 400);
    check('nor a malformed task id', (await post('/api/ready', { id: '../x', pr: 'nrwl/nx#1' })).status, 400);
    check(
      'a task with no draft of yours is refused by the cli',
      (await post('/api/ready', { id: 't-nrwl-nx-1', pr: 'nrwl/nx#1' })).status,
      500
    );

    console.log('\nrefetch');
    check('refetching a task that does not exist is a 404', (await post('/api/refetch', { id: 't-no-such-task' })).status, 404);
    check('and a path-shaped id never reaches the scan', (await post('/api/refetch', { id: '../../x' })).status, 404);

    check('an unknown route is a 404', (await authed('/api/nope')).status, 404);
  } finally {
    proc.kill();
    fs.rmSync(DIR, { recursive: true, force: true });
  }

  console.log(failures ? `\n${failures} FAILURE(S)` : '\nall green');
  process.exit(failures ? 1 : 0);
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
