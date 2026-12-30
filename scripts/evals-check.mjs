#!/usr/bin/env node
// @ts-check
/**
 * The dry run of the eval suite: everything about the cases that can be checked without a model.
 *
 *   node scripts/evals-check.mjs [--engine target/debug/sheet-canvas-engine] [--case <name>]
 *                                [--exports <new folder>]
 *
 * For each case it runs the scaffold in an empty workspace, opens every workbook there with the real
 * engine, and grades the untouched workspace: a grader that passes before Claude does anything would
 * prove nothing, unless it guards something Claude must keep. Then it plays the case's
 * `solution.json`, a list of `[tool, arguments]` calls that solves it, against the engine, takes
 * `reply.md` as the answer, and every grader on calls, files or the reply has to pass. `llm` graders and
 * calls to `Skill` and `Agent` need a model, so only their form is checked.
 *
 * With `--exports` every workbook that a solution leaves is exported to that folder, where
 * `scripts/fidelity.py --own-values` recalculates it in LibreOffice.
 */
import { execFileSync } from 'node:child_process';
import {
  cpSync,
  existsSync,
  globSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  rmSync,
  statSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { basename, dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { Engine } from '../vendor/canvas-design/plugin/engine-client.mjs';

const REPO = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const EVALS = join(REPO, 'evals');
const MCP = 'mcp__plugin_sheet-canvas_engine__';
const BUILT_IN = ['Read', 'Glob', 'Grep', 'Skill', 'Agent'];
const TYPES = ['regex', 'tool_used', 'tool_order', 'file_exists', 'llm'];

/** @typedef {{ tool: string, input: unknown }} Call */
/** @typedef {{ name: string, type: string, [key: string]: any }} Grader */
/** @typedef {{ calls: Call[], root: string, before: Set<string>, reply: string | null }} Done */

/**
 * The frontmatter of a case or grader file: one `key: value` a line, with quoted strings, numbers,
 * `[a, b]` lists and `{ key: value }` maps. The suite keeps to that much YAML.
 * @param {string} text
 * @returns {{ head: Record<string, any>, body: string }}
 */
export function frontmatter(text) {
  const parts = /^---\n([\s\S]*?)\n---\n([\s\S]*)$/.exec(text);
  if (!parts) throw new Error('no frontmatter');
  /** @type {Record<string, any>} */
  const head = {};
  for (const line of parts[1].split('\n')) {
    const pair = /^(\w+): (.+)$/.exec(line);
    if (!pair) throw new Error(`cannot read the line "${line}"`);
    head[pair[1]] = value(pair[2]);
  }
  return { head, body: parts[2].trim() };
}

/**
 * @param {string} text
 * @returns {any}
 */
function value(text) {
  const t = text.trim();
  if (/^'.*'$/.test(t)) return t.slice(1, -1).replaceAll("''", "'");
  if (/^".*"$/.test(t)) return JSON.parse(t);
  if (/^-?\d+(\.\d+)?$/.test(t)) return Number(t);
  if (/^\[.*\]$/.test(t)) return t.slice(1, -1).split(',').map(value).filter(Boolean);
  if (/^\{.*\}$/.test(t)) {
    return Object.fromEntries(
      t
        .slice(1, -1)
        .split(',')
        .map((p) => {
          const [key, ...rest] = p.split(':');
          return [key.trim(), value(rest.join(':'))];
        }),
    );
  }
  return t;
}

/**
 * Whether a grader passes on what was done; null when only a model run can say.
 * @param {Grader} g
 * @param {Done} done
 * @returns {boolean | null}
 */
export function passes(g, { calls, root, before, reply }) {
  /** @param {any} which @param {Call} call */
  const matches = (which, call) =>
    call.tool === (which.tool ?? which) &&
    (!which.input_match || new RegExp(which.input_match).test(JSON.stringify(call.input)));
  if (g.type === 'tool_used') {
    if (g.tool === 'Skill' || g.tool === 'Agent') return null;
    const n = calls.filter((c) => matches(g, c)).length;
    return n >= (g.min ?? 1) && n <= (g.max ?? Infinity);
  }
  if (g.type === 'tool_order') {
    const first = calls.findIndex((c) => matches(g.before, c));
    const then = calls.findIndex((c) => matches(g.after, c));
    return first >= 0 && then > first;
  }
  if (g.type === 'file_exists') {
    const found = globSync(g.path, { cwd: root }).some((f) => !before.has(f));
    return found === (g.exists ?? true);
  }
  if (g.type !== 'regex') return null;
  /** @type {string | null} */
  let text = reply;
  if (g.target === 'trace') {
    text = calls.map((c) => JSON.stringify({ name: c.tool, input: c.input })).join('\n');
  } else if (g.target?.source === 'file') {
    const file = join(root, g.target.path);
    if (!existsSync(file)) return false;
    text = readFileSync(file, 'utf8');
  } else if (g.target !== undefined && g.target !== 'last_message') {
    return null;
  }
  if (text === null) return null;
  return new RegExp(g.pattern, g.flags).test(text) !== (g.match === 'not_contains');
}

/** Whether a grader guards something, and so passes while nothing has been done. @param {string} name */
export const guards = (name) => /^(keeps|leaves|does-not|loads-no)-/.test(name);

/**
 * What is wrong with the form of a grader.
 * @param {Grader} g
 * @param {string[]} known the tools there are
 * @returns {string[]}
 */
export function formProblems(g, known) {
  /** @type {string[]} */
  const problems = [];
  if (!TYPES.includes(g.type)) problems.push(`there is no grader type "${g.type}"`);
  for (const t of [g.tool, g.before, g.after]) {
    const tool = t?.tool ?? t;
    if (tool !== undefined && !known.includes(tool)) problems.push(`there is no tool ${tool}`);
  }
  if (g.type === 'llm' && !/PASS[\s\S]*FAIL/.test(g.criteria)) {
    problems.push('the rubric needs a PASS and a FAIL condition');
  }
  if (g.type === 'regex' && !g.pattern) problems.push('it has no pattern');
  for (const p of [g.pattern, g.input_match]) if (p !== undefined) new RegExp(p, g.flags);
  return problems;
}

/**
 * @param {string} name
 * @param {string} binary
 * @param {string | undefined} exports where to put the workbooks as Excel files
 * @returns {Promise<string[]>} the problems found
 */
async function check(name, binary, exports) {
  const dir = join(EVALS, name);
  /** @type {string[]} */
  const problems = [];
  const root = mkdtempSync(join(tmpdir(), 'sheet-eval-'));
  /** @type {Engine | undefined} */
  let engine;
  try {
    const prompt = frontmatter(readFileSync(join(dir, 'prompt.md'), 'utf8'));
    if (!prompt.body) problems.push('the prompt is empty');
    const graders = readdirSync(join(dir, 'graders')).map((file) => {
      const { head, body } = frontmatter(readFileSync(join(dir, 'graders', file), 'utf8'));
      return /** @type {Grader} */ ({ ...head, name: file.replace(/\.md$/, ''), criteria: body });
    });

    if (existsSync(join(dir, 'case.yaml'))) {
      execFileSync('bash', [join(dir, 'fixture.sh')], {
        cwd: root,
        env: { PATH: process.env.PATH, HOME: root },
      });
    }
    const before = new Set(globSync('**/*', { cwd: root }));

    engine = new Engine(binary, root);
    await engine.start();
    const tools = await engine.tools();
    const known = [...BUILT_IN, ...tools.map((t) => MCP + t.name)];
    for (const g of graders) {
      problems.push(...formProblems(g, known).map((problem) => `${g.name}: ${problem}`));
    }

    const { workbooks } = await engine.call('list_workbooks', {});
    let version = '';
    for (const { path } of workbooks) {
      const overview = await engine.call('open_workbook', { path });
      version = overview.version;
      if (overview.problems) {
        problems.push(`${path} opens with problems: ${JSON.stringify(overview.problems)}`);
      }
    }
    for (const g of graders) {
      const now = passes(g, { calls: [], root, before, reply: '' });
      if (now === true && !guards(g.name))
        problems.push(`${g.name}: passes before anything is done`);
      if (now === false && guards(g.name))
        problems.push(`${g.name}: a guard that fails at the start`);
    }

    /** @type {Call[]} */
    const calls = [];
    const solution = JSON.parse(readFileSync(join(dir, 'solution.json'), 'utf8'));
    for (const [tool, given] of solution) {
      // `$version` is the version of the answer before, which is random.
      const input = JSON.parse(JSON.stringify(given).replaceAll('$version', version));
      calls.push({ tool: MCP + tool, input });
      const out = await engine.call(tool, input);
      version = out?.version ?? version;
      for (const wrong of ['errors', 'notSaved', 'notCalculated']) {
        if (out?.[wrong]) problems.push(`${tool} answers ${wrong}: ${JSON.stringify(out[wrong])}`);
      }
    }
    const sample = join(dir, 'reply.md');
    const reply = existsSync(sample) ? readFileSync(sample, 'utf8') : null;
    if (reply === null && graders.some((g) => g.type === 'regex' && !g.target)) {
      problems.push('graders read the reply, so the case needs a reply.md');
    }
    for (const g of graders) {
      if (passes(g, { calls, root, before, reply }) === false) {
        problems.push(`${g.name}: fails on the solution`);
      }
    }

    if (exports) {
      const { workbooks: left } = await engine.call('list_workbooks', {});
      for (const { path } of left) {
        const { file } = await engine.call('export', { path });
        cpSync(join(root, file), join(exports, `${name}-${basename(file)}`));
      }
    }
  } catch (error) {
    problems.push(error instanceof Error ? error.message : String(error));
  } finally {
    await engine?.stop().catch((/** @type {Error} */ error) => problems.push(error.message));
    rmSync(root, { recursive: true, force: true });
  }
  return problems;
}

async function main() {
  const args = process.argv.slice(2);
  /** @param {string} flag */
  const option = (flag) => {
    const i = args.indexOf(flag);
    if (i < 0) return undefined;
    const given = args[i + 1];
    if (!given || given.startsWith('--')) throw new Error(`${flag} needs a value`);
    return given;
  };
  const only = option('--case');
  const binary = resolve(option('--engine') ?? join(REPO, 'target/debug/sheet-canvas-engine'));
  if (!existsSync(binary)) throw new Error(`There is no engine at ${binary}; build it first.`);
  const exports = option('--exports') && resolve(/** @type {string} */ (option('--exports')));
  if (exports) mkdirSync(exports, { recursive: true });
  const names = readdirSync(EVALS).filter(
    (n) =>
      (!only || n === only) &&
      statSync(join(EVALS, n)).isDirectory() &&
      existsSync(join(EVALS, n, 'prompt.md')),
  );
  if (names.length === 0) throw new Error('no eval cases found');
  const results = await Promise.all(names.map((name) => check(name, binary, exports)));
  let failed = 0;
  names.forEach((name, i) => {
    console.log(`${results[i].length ? '✗' : '✓'} ${name}`);
    for (const problem of results[i]) console.log(`    ${problem}`);
    failed += results[i].length;
  });
  process.exit(failed ? 1 : 0);
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  main().catch((error) => {
    console.error(error.message);
    process.exit(1);
  });
}
