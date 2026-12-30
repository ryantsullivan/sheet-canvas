#!/usr/bin/env node
// @ts-check
/**
 * The scores of the eval suite, one file per model in `evals/scores/`, side by side:
 *
 *   node scripts/evals-scores.mjs
 */
import { existsSync, readFileSync, readdirSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

/** @typedef {{ checked: number, differ: string[] } | null} Exports null when they were not checked */
/** @typedef {{ score: number, runs: number, turns: number, usd: number, missed?: Record<string, number> }} CaseScore */
/** @typedef {{ model: string, date: string, claude: string, overall: number, usd: number, minutes: number, exports: Exports, cases: Record<string, CaseScore> }} Scores */

/** What a model can bring on itself. Any other error is the API's or this computer's. */
const OWN_FAULT = /Reached maximum number of turns|^timed out after/;

/** @param {number} n */
const round = (n) => Math.round(n * 100) / 100;

/**
 * What is kept of a run: the `aggregate-result.json` of `claude plugin eval`, without its texts.
 * @param {any} result
 * @param {string} model
 * @param {Exports} exports
 * @returns {Scores}
 */
export function summarize(result, model, exports) {
  /** @type {Record<string, CaseScore>} */
  const cases = {};
  for (const c of result.cases) {
    const runs = c.arms.with;
    /** @type {Record<string, number>} */
    const missed = {};
    for (const run of runs) {
      for (const g of run.graders ?? []) if (!g.passed) missed[g.name] = (missed[g.name] ?? 0) + 1;
    }
    /** @param {(run: any) => number} of */
    const sum = (of) =>
      runs.reduce((/** @type {number} */ n, /** @type {any} */ r) => n + of(r), 0);
    cases[c.name] = {
      score: round(c.aggregates.score),
      runs: runs.length,
      turns: Math.round(sum((r) => r.turns ?? 0) / Math.max(runs.length, 1)),
      usd: round(sum((r) => (r.costUsd ?? 0) + (r.judgeCostUsd ?? 0))),
      ...(Object.keys(missed).length > 0 && { missed }),
    };
  }
  return {
    model,
    date: result.startedAt.slice(0, 10),
    claude: result.claudeVersion,
    overall: round(result.aggregates.overallScore),
    usd: round(result.costUsd),
    minutes: Math.round(result.durationSeconds / 60),
    exports,
    cases,
  };
}

/**
 * Why a run says nothing that can be compared with another model's, or null when it does. A run that
 * the API refused scores nothing, and that is not the model's doing.
 * @param {any} result
 * @param {string[]} suite the names of all cases
 * @returns {string | null}
 */
export function notKept(result, suite) {
  if (result.partial) return 'the run was cut short';
  const ran = new Set(result.cases.map((/** @type {any} */ c) => c.name));
  if (suite.some((name) => !ran.has(name))) return 'not every case ran';
  const broken = result.cases.flatMap((/** @type {any} */ c) =>
    c.arms.with.filter(
      (/** @type {any} */ r) => r.error && !(r.turns > 0 && OWN_FAULT.test(r.error)),
    ),
  );
  return broken.length > 0 ? `${broken.length} runs broke off: ${broken[0].error}` : null;
}

/**
 * Models as columns and cases as rows, in Markdown.
 * @param {Scores[]} all
 * @returns {string}
 */
export function table(all) {
  const cases = [...new Set(all.flatMap((s) => Object.keys(s.cases)))].sort();
  /** @param {string} name @param {(s: Scores) => string} of */
  const row = (name, of) => `| ${[name, ...all.map(of)].join(' | ')} |`;
  /** @param {number | undefined} score */
  const share = (score) => (score === undefined ? '' : `${Math.round(score * 100)}%`);
  return [
    row('Task', (s) => s.model),
    row('---', () => '---:'),
    ...cases.map((name) => row(name, (s) => share(s.cases[name]?.score))),
    row('All tasks', (s) => share(s.overall)),
    row('Exports that LibreOffice calculates the same', (s) =>
      s.exports ? `${s.exports.checked - s.exports.differ.length} of ${s.exports.checked}` : '',
    ),
    row('Cost', (s) => `$${s.usd.toFixed(2)}`),
    row('Date', (s) => s.date),
  ].join('\n');
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const dir = join(resolve(dirname(fileURLToPath(import.meta.url)), '..'), 'evals/scores');
  const files = existsSync(dir) ? readdirSync(dir).filter((f) => f.endsWith('.json')) : [];
  const all = files.map((f) => JSON.parse(readFileSync(join(dir, f), 'utf8')));
  all.sort((a, b) => a.date.localeCompare(b.date));
  console.log(all.length ? table(all) : 'No model has been scored yet. See evals/README.md.');
}
