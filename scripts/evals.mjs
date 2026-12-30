#!/usr/bin/env node
// @ts-check
/**
 * Runs the eval suite against a real model: assembles the plugin with its engine, hands over to
 * `claude plugin eval` with the real engine started and its tools granted, recalculates every workbook
 * that Claude left in LibreOffice, and keeps the scores of a whole run. See evals/README.md.
 *
 *   node scripts/evals.mjs --model <model> [--engine <binary>] [any option of claude plugin eval]
 *   node scripts/evals.mjs --rehearse      the same without a model, played by a stand-in
 */
import { execFileSync, spawn } from 'node:child_process';
import {
  cpSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { basename, dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { Engine } from '../vendor/canvas-design/plugin/engine-client.mjs';
import { assemble } from '../vendor/canvas-design/plugin/tree.mjs';
import { canvas } from './plugin.mjs';
import { guards } from './evals-check.mjs';
import { notKept, summarize, table } from './evals-scores.mjs';
import { standIn } from './evals-stand-in.mjs';

const REPO = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const TREE = join(REPO, 'out/evals-plugin');

/** @param {string} message @returns {never} */
function stop(message) {
  console.error(message);
  process.exit(1);
}

/**
 * One run of `claude plugin eval`.
 * @param {string[]} args
 * @param {string} out where its results go
 * @param {string} temp where it keeps the workspaces
 * @param {NodeJS.ProcessEnv} env
 * @returns {Promise<{ status: number, result: any }>}
 */
async function evaluate(args, out, temp, env) {
  const run = spawn(
    'claude',
    [
      ...['plugin', 'eval', TREE, '--trust-plugin', '--scaffold', '--mocks', 'off', '--keep-temp'],
      ...args,
      ...['--output-dir', out, '--allow-tools', 'mcp__plugin_sheet-canvas_engine__*'],
    ],
    { stdio: 'inherit', env: { ...env, TMPDIR: temp } },
  );
  const status = await new Promise((done, failed) => {
    run.on('close', (code) => done(code ?? 1));
    run.on('error', failed);
  });
  const file = join(out, 'aggregate-result.json');
  return { status, result: existsSync(file) ? JSON.parse(readFileSync(file, 'utf8')) : null };
}

/** Whether this computer can recalculate an Excel file. */
function canRecalculate() {
  try {
    execFileSync('soffice', ['--version'], { stdio: 'ignore' });
    execFileSync('python3', ['-c', 'import openpyxl'], { stdio: 'ignore' });
    return true;
  } catch {
    return false;
  }
}

/**
 * Exports every workbook that the runs left, and recalculates each in LibreOffice.
 * @param {any} result
 * @param {string} engine
 * @param {string} temp
 * @returns {Promise<import('./evals-scores.mjs').Exports>}
 */
async function recalculate(result, engine, temp) {
  if (!canRecalculate()) {
    console.warn('The exports were not checked: that needs LibreOffice and openpyxl.');
    return null;
  }
  const exports = { checked: 0, differ: /** @type {string[]} */ ([]) };
  for (const c of result.cases) {
    for (const [i, run] of c.arms.with.entries()) {
      if (!run.tracePath) continue;
      // What a run wrote is opened from a copy, without the settings that may lie beside it.
      const from = join(dirname(run.tracePath), '../home/cwd');
      const root = join(temp, `books-${c.name}-${i + 1}`);
      if (!existsSync(from)) continue;
      const place = `${c.name}, run ${i + 1}`;
      mkdirSync(root);
      for (const name of readdirSync(from)) {
        if (name.startsWith('.') || name === 'build') continue;
        cpSync(join(from, name), join(root, name), {
          recursive: true,
          filter: (source) => !basename(source).startsWith('.'),
        });
      }
      const desk = new Engine(engine, root);
      try {
        await desk.start();
        for (const { path } of (await desk.call('list_workbooks', {})).workbooks) {
          exports.checked += 1;
          const what = `${place}, ${path}`;
          try {
            const { file } = await desk.call('export', { path });
            execFileSync(
              'python3',
              [
                join(REPO, 'scripts/fidelity.py'),
                '--own-values',
                join(root, file),
                join(root, 'build/work'),
              ],
              { stdio: ['ignore', 'ignore', 'pipe'], encoding: 'utf8' },
            );
          } catch (error) {
            exports.differ.push(what);
            const said = /** @type {any} */ (error).stderr || /** @type {Error} */ (error).message;
            console.error(`✗ export of ${what}\n${said}`);
          }
        }
      } catch (error) {
        // The scores of a paid run are kept whatever happens here.
        exports.checked += 1;
        exports.differ.push(place);
        console.error(`✗ workbooks of ${place}\n${/** @type {Error} */ (error).message}`);
      } finally {
        await desk.stop().catch((/** @type {Error} */ error) => {
          console.error(`✗ the engine of ${place}\n${error.message}`);
        });
      }
    }
  }
  console.log(`Exports: ${exports.checked - exports.differ.length} of ${exports.checked} the same`);
  return exports;
}

/**
 * The suite whole, with a stand-in for the model, twice. When it does nothing, only guards may pass.
 * When it plays each case's solution, everything has to.
 * @param {string} engine
 * @param {string} temp
 * @returns {Promise<string[]>} the problems found
 */
async function rehearse(engine, temp) {
  /** @type {string[]} */
  const problems = [];
  for (const idle of [true, false]) {
    const model = await standIn(join(TREE, 'evals'), idle);
    // Nothing of this computer's sign-in goes along, so no real model can be reached.
    const home = join(temp, idle ? 'idle' : 'solved');
    mkdirSync(home);
    const env = {
      PATH: process.env.PATH,
      HOME: home,
      ANTHROPIC_BASE_URL: model.url,
      ANTHROPIC_API_KEY: 'none',
    };
    const args = ['--model', 'stand-in', '--judge-model', 'stand-in', '--ablation', 'none'];
    const more = ['--runs', '1', '--concurrency', '4', '--threshold', '0', '--no-publish'];
    const out = join(REPO, 'out/evals-rehearsal', idle ? 'idle' : 'solved');
    rmSync(out, { recursive: true, force: true });
    const { result } = await evaluate([...args, ...more], out, home, env);
    model.close();
    if (!result || result.partial || result.cases.length === 0) {
      problems.push('the run did not finish');
      continue;
    }
    for (const c of result.cases) {
      const run = c.arms.with[0];
      if (run.error) problems.push(`${c.name}: ${run.error}`);
      for (const g of run.graders) {
        // The stand-in judges nothing, so when it is idle a judge's word means nothing either.
        const type = c.graders.find((/** @type {any} */ of) => of.name === g.name)?.type;
        if (idle && type === 'llm') continue;
        const wanted = !idle || guards(g.name);
        if (g.passed !== wanted) {
          problems.push(
            `${c.name}: ${g.name} ${g.passed ? 'passes' : 'fails'} when ${idle ? 'nothing is done' : 'the task is solved'}`,
          );
        }
      }
    }
    if (!idle) {
      const exports = await recalculate(result, engine, temp);
      problems.push(...(exports?.differ ?? []).map((what) => `the export of ${what} differs`));
      console.log(table([summarize(result, 'stand-in', exports)]));
    }
  }
  return problems;
}

/** @param {string} name */
const isCase = (name) => existsSync(join(TREE, 'evals', name, 'prompt.md'));

async function main() {
  const args = process.argv.slice(2);
  /** Takes an option and its value out of the arguments. @param {string} flag */
  const take = (flag) => {
    const at = args.indexOf(flag);
    if (at < 0) return undefined;
    const given = args.splice(at, 2)[1];
    if (!given || given.startsWith('--')) stop(`${flag} needs a value`);
    return given;
  };
  const engine = resolve(
    take('--engine') ?? join(REPO, 'target/x86_64-unknown-linux-musl/release/sheet-canvas-engine'),
  );
  const rehearsal = args.includes('--rehearse');
  if (rehearsal && args.length > 1) stop('--rehearse only goes with --engine.');
  if (!existsSync(engine))
    stop(`There is no engine at ${engine}; build it first (evals/README.md).`);
  const web = join(REPO, 'canvas/dist');
  if (!existsSync(web))
    stop('The canvas page is not built; run pnpm install and pnpm canvas first.');
  const model = take('--model');
  if (!model && !rehearsal) stop('Name the model with --model, so scores can be compared.');
  const out = resolve(
    take('--output-dir') ??
      join(REPO, 'evals/results', new Date().toISOString().replace(/[:.]/g, '-')),
  );

  const problems = assemble(canvas, TREE, { engine, web, requireBuilt: true });
  if (problems.length > 0) stop(problems.join('\n'));

  // Its path is short, since sockets in it have a limit.
  const temp = mkdtempSync(join(tmpdir(), 'ev-'));
  try {
    if (rehearsal) {
      const found = await rehearse(engine, temp);
      if (found.length > 0) console.error(`\n${found.join('\n')}`);
      else console.log('The rehearsal went as it should.');
      process.exitCode = found.length > 0 ? 1 : 0;
      return;
    }
    /** @param {string} flag @param {string[]} values */
    const unless = (flag, ...values) => (args.includes(flag) ? [] : [flag, ...values]);
    const { status, result } = await evaluate(
      [
        '--model',
        /** @type {string} */ (model),
        // Without the plugin there are no sheet tools, so a baseline would only cost money.
        ...unless('--ablation', 'none'),
        ...unless('--judge-model', 'claude-haiku-5-5'),
        ...unless('--threshold', '0.8'),
        ...unless('--no-publish'),
        ...args,
      ],
      out,
      temp,
      process.env,
    );
    process.exitCode = status;
    if (!result) return;
    const exports = await recalculate(result, engine, temp);
    if (exports?.differ.length) process.exitCode = 1;
    const scores = summarize(result, /** @type {string} */ (model), exports);
    console.log(`\n${table([scores])}`);
    const why = notKept(result, readdirSync(join(TREE, 'evals')).filter(isCase));
    if (why) {
      console.warn(`\nThese scores are not kept, because ${why}.`);
      return;
    }
    const keep = join(REPO, 'evals/scores', `${scores.model.replace(/[^\w.-]/g, '-')}.json`);
    mkdirSync(dirname(keep), { recursive: true });
    writeFileSync(keep, JSON.stringify(scores, null, 2) + '\n');
    console.log(`\nThe scores are in ${keep}.`);
  } finally {
    // Claude Code closes what a run wrote, and its settings lie there too, so none of it stays.
    execFileSync('chmod', ['-R', 'u+rwX', temp]);
    rmSync(temp, { recursive: true, force: true });
  }
}

await main();
