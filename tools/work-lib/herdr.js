'use strict';

/**
 * The herdr side of the board — one tab per task, one Claude in it.
 *
 * herdr may not be running at all, so every call here reports failure rather
 * than throwing it at the caller, and `available()` is the cheap probe the CLI
 * checks before it promises anything.
 *
 * A spawned agent's prompt is a fixed template in this file, because a board
 * button reaches `work spawn` over a loopback port every process on this
 * machine can talk to. An action name and refs this module has validated are
 * all that crosses into the session.
 */

const { execFileSync } = require('child_process');

const BIN = process.env.WORK_HERDR_BIN ?? 'herdr';

const TASK_ID = /^t-[A-Za-z0-9._-]+$/;
const PR_REF = /^[\w.-]+\/[\w.-]+#\d+$/;

/** Statuses meaning a tab needs a look. Neither says the work finished. */
const NEEDS_LOOK = ['blocked', 'idle'];

const isTaskId = (s) => typeof s === 'string' && TASK_ID.test(s);

const parse = (text) => {
  try {
    return JSON.parse(text || 'null');
  } catch {
    return null;
  }
};

/** Block the thread without a busy loop, for the retry between pane and agent. */
const sleep = (ms) =>
  Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, ms);

/**
 * One herdr call. It answers with JSON on stdout, and reports errors as JSON on
 * stderr with exit 1; a missing binary arrives with neither stream.
 */
function run(args, timeout = 150000) {
  try {
    const stdout = execFileSync(BIN, args, {
      encoding: 'utf-8',
      timeout,
      stdio: ['ignore', 'pipe', 'pipe'],
    });
    return { ok: true, json: parse(stdout) };
  } catch (err) {
    const json = parse(err.stdout) ?? parse(err.stderr);
    return {
      ok: false,
      json,
      error: json?.error?.code ?? err.code ?? 'herdr_failed',
    };
  }
}

/** Whether herdr answers. HERDR_ENV says it launched us, not that it is up. */
function available() {
  return run(['tab', 'list'], 10000).ok;
}

function agents() {
  const got = run(['agent', 'list'], 20000);
  const rows = got.json?.result?.agents;
  return got.ok && Array.isArray(rows) ? rows : [];
}

const exists = (target) =>
  Boolean(target) && run(['agent', 'get', target], 10000).ok;

/** The herdr block a record carries, given either the record or its frontmatter. */
const blockOf = (record) => record?.herdr ?? record?.front?.herdr ?? null;

/**
 * The live status of a task's agent, or null when its pane is gone.
 *
 * The join is on the pane id rather than the agent name, because a name can be
 * reused by a later spawn and a pane cannot.
 */
function statusOf(record, live = null) {
  const block = blockOf(record);
  if (!block?.paneId) return null;
  const rows = live ?? agents();
  return rows.find((a) => a.pane_id === block.paneId)?.agent_status ?? null;
}

/** Order for the "what needs me" view. `working` is last of the live ones. */
function rankStatus(status) {
  if (status === 'blocked') return 0;
  if (status === 'idle') return 1;
  if (status === 'working') return 3;
  if (!status) return 4;
  return 2;
}

const PROMPTS = {
  work: ({ id }) => `/work-assigned-issues --task ${id}`,
  rebase: ({ prs }) => `/rebase-conflicting-prs ${prs.join(' ')}`,
};

const ACTIONS = Object.keys(PROMPTS);

/** The prompt for an action, built from refs this task already holds. */
function promptFor(action, { id, prs = [] } = {}) {
  if (!PROMPTS[action]) {
    throw new Error(`unknown action ${action} — one of ${ACTIONS.join(', ')}`);
  }
  if (!isTaskId(id)) throw new Error(`not a task id: ${id ?? '(none)'}`);
  if (action === 'rebase') {
    if (!prs.length)
      throw new Error(`${id} has no stale pull request to rebase`);
    const bad = prs.find((p) => !PR_REF.test(p));
    if (bad) throw new Error(`not a pull request ref: ${bad}`);
  }
  return PROMPTS[action]({ id, prs });
}

/** A free agent name, so forcing a second agent onto one task cannot collide. */
function freeName(base) {
  for (let n = 1; n <= 9; n++) {
    const name = n === 1 ? base : `${base}-${n}`;
    if (!exists(name)) return name;
  }
  throw new Error(`9 live agents are already named after ${base}`);
}

/**
 * Create a tab, start Claude in it, hand it the prompt.
 *
 * A failure after the tab exists closes it again, so a half-spawn leaves no
 * empty tab for someone to find later and wonder about.
 */
function spawn({ label, cwd, prompt, name }) {
  const args = ['tab', 'create', '--cwd', cwd, '--label', label, '--no-focus'];
  if (process.env.HERDR_WORKSPACE_ID) {
    args.push('--workspace', process.env.HERDR_WORKSPACE_ID);
  }
  const created = run(args);
  const tabId = created.json?.result?.tab?.tab_id;
  const paneId = created.json?.result?.root_pane?.pane_id;
  if (!created.ok || !paneId) {
    throw new Error(
      `herdr tab create failed (${created.error ?? 'no pane id'})`
    );
  }

  try {
    const agent = freeName(name);
    const startArgs = [
      'agent',
      'start',
      agent,
      '--kind',
      'claude',
      '--pane',
      paneId,
      '--timeout',
      '120000',
    ];
    // A freshly created pane is not always at its shell prompt on the first ask.
    let started = run(startArgs);
    for (let attempt = 2; !started.ok && attempt <= 3; attempt++) {
      sleep(3000);
      started = run(startArgs);
    }
    if (!started.ok) {
      throw new Error(
        `herdr agent start failed in ${paneId} (${started.error})`
      );
    }
    // `pane run` submits text and Enter as one bracketed paste. `agent prompt`
    // types the line but leaves a slash command sitting in the box, because
    // Claude Code's completion menu takes that Enter (measured 2026-11-19).
    // The whole prompt goes in as ONE argument; extra words get dropped.
    const sent = run(['pane', 'run', paneId, prompt]);
    if (!sent.ok) {
      throw new Error(`herdr pane run failed in ${paneId} (${sent.error})`);
    }
    return { tabId, paneId, agent };
  } catch (err) {
    run(['tab', 'close', tabId]);
    throw err;
  }
}

/** Bring an agent to the front, falling back to its tab once the agent is gone. */
function focus(target, tabId = null) {
  if (target && run(['agent', 'focus', target], 20000).ok) return true;
  const tab = tabId ?? target;
  return Boolean(tab) && run(['tab', 'focus', tab], 20000).ok;
}

module.exports = {
  ACTIONS,
  NEEDS_LOOK,
  TASK_ID,
  agents,
  available,
  blockOf,
  exists,
  focus,
  isTaskId,
  promptFor,
  rankStatus,
  spawn,
  statusOf,
};
