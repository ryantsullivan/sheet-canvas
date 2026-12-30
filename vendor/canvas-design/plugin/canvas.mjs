// @ts-check
/**
 * The release and check scripts of the canvas plugins. A canvas says what differs in one file,
 * `scripts/plugin.mjs`, and runs everything through it. See docs/PLUGIN.md.
 *
 *   node scripts/plugin.mjs assemble       put the installable plugin together (tree.mjs)
 *   node scripts/plugin.mjs check          install it as a person does, and use it (release-check.mjs)
 *   node scripts/plugin.mjs notices        the licences of what is built in (notices.mjs)
 *   node scripts/plugin.mjs advisories     security notices for what is built in (advisories.mjs)
 *   node scripts/plugin.mjs names          names that must stay out of the repository (names.mjs)
 *   node scripts/plugin.mjs evals          what the skills name, and the eval suite, with no model (evals.mjs)
 *   node scripts/plugin.mjs windows-tests  tests built on Linux and run on Windows (windows-tests.mjs)
 *   node scripts/plugin.mjs publish        only for the release workflow (publish.mjs)
 */
import { resolve } from 'node:path';
import { checkAdvisories } from './advisories.mjs';
import { runEvalCheck } from './evals.mjs';
import { checkNames } from './names.mjs';
import { writeNotices } from './notices.mjs';
import { publish } from './publish.mjs';
import { checkRelease } from './release-check.mjs';
import { assemble } from './tree.mjs';
import * as windowsTests from './windows-tests.mjs';

/** @import { Engine } from './engine-client.mjs' */

/**
 * What the check of a release has to know of a canvas.
 * @typedef {object} Check
 * @property {(project: string) => void} [prepare] fills the project in which Claude Code starts
 * @property {RegExp} [says] what a hook then says at the start of the session
 * @property {(home: string) => number[]} [listeners] the processes for which its hook that wakes Claude keeps
 *   notes, for a person with this home folder
 * @property {(installed: Installed) => Promise<void>} use tries what matters most on the installed engine
 */
/**
 * @typedef {object} Installed
 * @property {Engine} engine started, on the project
 * @property {string} project
 * @property {string} home
 * @property {(ok: unknown, what: string, why?: string) => void} expect
 */

/**
 * @typedef {object} Canvas
 * @property {string} repo the canvas's folder
 * @property {string} name of the plugin and its marketplace, such as `deck-canvas`. The programs are
 *   `<name>-engine`
 * @property {string[]} [ships] files and folders beyond those that every plugin has
 * @property {string[]} [needs] files that ship and must not be missing, such as `LICENSE`, beyond those that every
 *   plugin needs
 * @property {RegExp[]} [leaves] what stays behind of the folders that ship
 * @property {string[]} [pages] built pages beside `index.html` that have to be there
 * @property {[crate: string, target: string][]} builds what is built in
 * @property {string} [page] the folder of the page's package, `canvas` unless given
 * @property {Record<string, string>} [licenceOf] packages without their licence, each with one from the same
 *   authors and repository that has it
 * @property {string} [noticesSay] a sentence for the top of the third-party notices
 * @property {Record<string, string>} [accepted] security notices that do not matter here, each with why
 * @property {string[]} [windowsTests] the crates with tests of what differs on Windows
 * @property {import('./evals.mjs').EvalOptions} [evals] what differs in its eval suite
 * @property {Check} check
 */

/**
 * Runs one of the scripts, as the command line says.
 * @param {Canvas} canvas
 * @param {string[]} [argv]
 */
export async function run(canvas, argv = process.argv.slice(2)) {
  const [script, ...args] = argv;
  /** @param {string} flag */
  const value = (flag) => {
    const at = args.indexOf(flag);
    if (at < 0) return undefined;
    const given = args[at + 1];
    if (!given || given.startsWith('--')) throw new Error(`${flag} needs a value`);
    return given;
  };
  /** @param {string} flag */
  const path = (flag) => {
    const given = value(flag);
    return given && resolve(given);
  };
  const folder = () => {
    const given = args.filter((arg) => !arg.startsWith('--')).at(-1);
    return resolve(given ?? 'out/plugin');
  };
  let ok = true;
  switch (script) {
    case 'assemble': {
      const out = path('--out') ?? resolve('out/plugin');
      const problems = assemble(canvas, out, {
        engine: path('--engine'),
        windowsEngine: path('--windows-engine'),
        web: path('--web'),
        build: value('--build'),
        requireBuilt: args.includes('--require-built'),
        forWindows: args.includes('--for-windows'),
      });
      ok = problems.length === 0;
      if (ok) console.log(`Assembled the plugin in ${out}`);
      else console.error([`The plugin in ${out} is not right:`, ...problems].join('\n- '));
      break;
    }
    case 'check':
      await checkRelease(canvas, folder());
      break;
    case 'publish':
      publish(canvas, folder(), { dryRun: args.includes('--dry-run') });
      break;
    case 'notices':
      ok = writeNotices(canvas, { check: args.includes('--check') });
      break;
    case 'advisories':
      ok = await checkAdvisories(canvas);
      break;
    case 'names':
      ok = checkNames(canvas.repo, args);
      break;
    case 'evals':
      ok = runEvalCheck(resolve(args[0] ?? canvas.repo), canvas.evals);
      break;
    case 'windows-tests': {
      const [what, to] = args;
      if (!to || (what !== 'build' && what !== 'run')) {
        throw new Error('Say which: windows-tests build <folder>, or windows-tests run <folder>');
      }
      if (what === 'build') windowsTests.build(canvas.repo, canvas.windowsTests ?? [], to);
      else ok = windowsTests.run(canvas.repo, to);
      break;
    }
    default:
      throw new Error(
        'Say which: assemble, check, publish, notices, advisories, names, evals or windows-tests',
      );
  }
  if (!ok) process.exitCode = 1;
}
