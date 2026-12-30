#!/usr/bin/env node
// @ts-check
/**
 * Says which checks CI still has to run, so that none runs whose answer is known:
 *
 *   node scripts/checks.mjs           in the `plan` job of ci.yml
 *   node scripts/checks.mjs --keys    prints the key of every check for the commit you are on
 *
 * A check that passes leaves an empty mark, an artifact named `passed-<check>-<key>`. The key is a hash of the
 * files that the check can depend on, so a change to anything else leaves it as it was, and main, after a
 * squash merge, has the keys of the pull request. Marks last 30 days, because tools on the runners change too.
 * Whoever can push here can also leave a mark, and is trusted not to do so by hand. One that a pull request
 * from a fork left counts for nothing, since its author decides what ran there.
 *
 * The slow checks wait until the pull request has the label below. On main they run at once, where a mark is
 * missing. Started by hand, everything runs.
 */
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { appendFileSync, readFileSync } from 'node:fs';
import { resolve } from 'node:path';

export const LABEL = 'ready to merge';

/**
 * What a check reads: everything but what `not` matches, or only what `only` matches. When in doubt, leave a
 * path out of `not`: a check that runs once too often costs time, and one that is left out can hide a mistake.
 * @typedef {{ slow: boolean, not?: RegExp, only?: RegExp }} Check
 */

/** The names are those of the jobs in ci.yml. @type {Record<string, Check>} */
export const CHECKS = {
  web: { slow: false },
  // docs/FORMAT.md, agents/ and hooks/ are read by tests.
  rust: {
    slow: true,
    not: /^(canvas|grid|dashboard|assets|skills|evals)\/|^docs\/(?!FORMAT\.md$)|^(README|CLAUDE)\.md$/,
  },
  // A test of the grid reads conformance/REPORT.md.
  e2e: { slow: true, not: /^(docs|assets|skills|agents|hooks|evals)\/|^(README|CLAUDE)\.md$/ },
  // Puts the whole plugin together, so almost everything counts.
  engine: { slow: true, not: /^(docs|conformance)\/|^CLAUDE\.md$/ },
  fidelity: {
    slow: true,
    not: /^(canvas|grid|dashboard|docs|assets|skills|agents|hooks|conformance)\/|^(README|CLAUDE)\.md$/,
  },
  conformance: {
    slow: true,
    only: /^(conformance|crates\/sheet-(calc|data|model)|vendor\/canvas-design\/engine)\/|^Cargo\.toml$|^\.github\/workflows\/ci\.yml$/,
  },
  // Installing the plugin on Linux and Windows. A release does this for every change, so here only the
  // packaging counts.
  package: {
    slow: true,
    only: /^(\.claude-plugin|hooks|vendor\/canvas-design\/plugin)\/|^\.mcp\.json$|^scripts\/(build-wasm|plugin)\.mjs$|^\.github\/workflows\/(package|release)\.yml$/,
  },
};

/**
 * The key of every check, from the lines of `git ls-tree -r HEAD`.
 * @param {string} tree
 * @returns {Record<string, string>}
 */
export function keysOf(tree) {
  const files = tree.split('\n').filter(Boolean);
  const pathOf = (/** @type {string} */ line) => line.slice(line.indexOf('\t') + 1);
  return Object.fromEntries(
    Object.entries(CHECKS).map(([name, { not, only }]) => {
      const read = files.filter((line) =>
        only ? only.test(pathOf(line)) : !not?.test(pathOf(line)),
      );
      return [name, createHash('sha256').update(read.join('\n')).digest('hex').slice(0, 20)];
    }),
  );
}

/**
 * @param {{ event: string, labels: string[], passed: Set<string> }} now `passed` has the checks with a mark
 * @returns {{ run: string[], waiting: string[] }}
 */
export function plan({ event, labels, passed }) {
  const all = Object.keys(CHECKS);
  if (event === 'workflow_dispatch') return { run: all, waiting: [] };
  const left = all.filter((name) => !passed.has(name));
  const waits = event === 'pull_request' && !labels.includes(LABEL);
  return {
    run: left.filter((name) => !waits || !CHECKS[name]?.slow),
    waiting: left.filter((name) => waits && CHECKS[name]?.slow),
  };
}

/**
 * @typedef {{ name: string, expired: boolean,
 *   workflow_run?: { repository_id: number, head_repository_id: number } | null }} Mark
 */

/** Whether an artifact is this mark, left by a branch of this repository. @param {Mark} mark @param {string} name */
export function counts({ name: found, expired, workflow_run: run }, name) {
  return found === name && !expired && !!run && run.head_repository_id === run.repository_id;
}

/** Whether a mark is there. Without an answer from GitHub it is not, and the check runs. @param {string} name */
async function isMarked(name) {
  const { GITHUB_API_URL: api, GITHUB_REPOSITORY: repo, GH_TOKEN: token } = process.env;
  try {
    const answer = await fetch(`${api}/repos/${repo}/actions/artifacts?name=${name}`, {
      headers: { authorization: `Bearer ${token}`, accept: 'application/vnd.github+json' },
      signal: AbortSignal.timeout(20_000),
    });
    if (!answer.ok) throw new Error(`GitHub answered ${answer.status}`);
    const { artifacts } = await answer.json();
    return artifacts.some((/** @type {Mark} */ mark) => counts(mark, name));
  } catch (error) {
    console.log(`::warning::Could not look for ${name}, so that check runs. ${error}`);
    return false;
  }
}

async function main() {
  const tree = execFileSync('git', ['ls-tree', '-r', '--full-tree', 'HEAD'], {
    encoding: 'utf8',
    maxBuffer: 1 << 28,
  });
  const keys = keysOf(tree);
  if (process.argv.includes('--keys')) return console.log(keys);

  const { GITHUB_EVENT_NAME: event = '', GITHUB_EVENT_PATH, GITHUB_OUTPUT } = process.env;
  const about = JSON.parse(readFileSync(String(GITHUB_EVENT_PATH), 'utf8'));
  const labels = (about.pull_request?.labels ?? []).map((/** @type {any} */ label) => label.name);
  const names = Object.keys(CHECKS);
  const marked = await Promise.all(names.map((name) => isMarked(`passed-${name}-${keys[name]}`)));
  const passed = new Set(names.filter((_, i) => marked[i]));
  const { run, waiting } = plan({ event, labels, passed });
  for (const name of names) {
    const why = run.includes(name) ? 'runs' : waiting.includes(name) ? 'waits' : 'passed before';
    console.log(`${name}: ${why} (${keys[name]})`);
  }
  appendFileSync(
    String(GITHUB_OUTPUT),
    `run=${JSON.stringify(run)}\nwaiting=${waiting.join(' ')}\nkeys=${JSON.stringify(keys)}\n`,
  );
}

if (process.argv[1] && resolve(process.argv[1]) === import.meta.filename) await main();
