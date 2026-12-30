// @ts-check
/**
 * Opens a file in every canvas, side by side in one project, and says where their top bars differ.
 *
 *   node scripts/suite.mjs [folder with the checkouts] [--pictures <folder>]
 *
 * Each canvas is checked out beside this repository, or in the folder that is given, with its page and its engine
 * built. The shared parts are only the same when every canvas has the same version of this repository, so that is
 * compared too. `PW_CHROMIUM_PATH` names the Chromium to use, as for the browser tests.
 */
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { chromium } from '@playwright/test';
import { barProblems } from '../plugin/bar-check.mjs';
import { Engine } from '../plugin/engine-client.mjs';

const VIEWS = ['Storyboard', 'Scenes', 'Script'];
/**
 * Each file that is opened: the canvas, its engine once it is built, the page it serves, the example, where that
 * goes in the project, and the tool that gives a link to it. Then what the bar of that canvas has for itself.
 */
const FILES = [
  {
    canvas: 'doc',
    engine: 'dist/engine/doc-canvas',
    from: 'packages/engine-tests/readme/sample',
    to: 'docs',
    tool: 'open_doc',
    path: 'docs/opening-hours.md',
    bar: { own: ['Editing', 'Suggesting'] },
  },
  {
    canvas: 'deck',
    engine: 'target/debug/deck-canvas-engine',
    from: 'examples/readme.deck',
    to: 'claims.deck',
    tool: 'open_deck',
    bar: { own: ['Storyline'], presents: true },
  },
  {
    canvas: 'sheet',
    engine: 'target/debug/sheet-canvas-engine',
    from: 'examples/bike-share.sheet',
    to: 'bike-share.sheet',
    tool: 'open_workbook',
    bar: { own: ['What if'] },
  },
  {
    canvas: 'design',
    engine: 'target/debug/design-canvas-engine',
    from: 'examples/approvals',
    to: 'designs/approvals',
    tool: 'open_design',
    bar: { presents: true },
  },
  {
    canvas: 'design',
    name: 'board',
    engine: 'target/debug/design-canvas-engine',
    from: 'examples/onboarding',
    to: 'boards/onboarding',
    tool: 'open_board',
    bar: {},
  },
  {
    canvas: 'motion',
    engine: 'target/debug/motion-canvas-engine',
    from: 'examples/quick-access',
    to: 'clips/quick-access',
    tool: 'open_clip',
    bar: { own: VIEWS, presents: true },
  },
];

const args = process.argv.slice(2);
const at = args.indexOf('--pictures');
const pictures = at < 0 ? null : resolve(args.splice(at, 2)[1] ?? 'suite');
const home = resolve(args[0] ?? join(dirname(fileURLToPath(import.meta.url)), '../..'));

const project = mkdtempSync(join(tmpdir(), 'canvas-suite-'));
const state = mkdtempSync(join(tmpdir(), 'canvas-suite-state-'));
/** @type {Map<string, Engine>} */
const engines = new Map();
/** @type {string[]} */
const problems = [];
/** @type {Map<string, string[]>} */
const versions = new Map();

for (const { canvas, from, to } of FILES)
  cpSync(join(home, `${canvas}-canvas`, from), join(project, to), { recursive: true });
if (pictures) mkdirSync(pictures, { recursive: true });

const browser = await chromium.launch({ executablePath: process.env.PW_CHROMIUM_PATH });
try {
  for (const { canvas, name = canvas, engine: program, to, tool, path = to, bar } of FILES) {
    const repo = join(home, `${canvas}-canvas`);
    let engine = engines.get(canvas);
    if (!engine) {
      const binary = join(repo, program);
      if (!existsSync(binary)) {
        problems.push(`${name}: ${binary} is not built.`);
        continue;
      }
      const page = join(repo, 'canvas/dist');
      engine = new Engine(binary, project, {
        env: {
          ...process.env,
          HOME: state,
          XDG_STATE_HOME: state,
          XDG_DATA_HOME: state,
          DOC_CANVAS_PLUGIN_ROOT: join(home, 'doc-canvas'),
        },
        ...(existsSync(page) && { web: page }),
        timeout: 60_000,
      });
      engines.set(canvas, engine);
      await engine.start();
      const about = readFileSync(join(repo, 'vendor/canvas-design/VENDORED.json'), 'utf8');
      const vendored = String(JSON.parse(about).commit);
      versions.set(vendored, [...(versions.get(vendored) ?? []), canvas]);
    }
    const link = /http:\/\/[^\s"\\)<]+/.exec(
      JSON.stringify(await engine.ask('tools/call', { name: tool, arguments: { path } })),
    )?.[0];
    if (!link) {
      problems.push(`${name}: the engine gave no link.`);
      continue;
    }
    const page = await browser.newPage({ deviceScaleFactor: 2 });
    await page.goto(link);
    const found = await barProblems(page, bar);
    problems.push(...found.map((one) => `${name}: ${one}`));
    console.warn(`${found.length ? '✗' : '✓'} ${name}`);
    if (pictures) {
      await page.setViewportSize({ width: 1440, height: 900 });
      await page.mouse.move(720, 600);
      await page.waitForTimeout(1500);
      await page.screenshot({ path: join(pictures, `${name}.png`) });
      await page.locator('.dc-topbar').screenshot({ path: join(pictures, `${name}-bar.png`) });
    }
    await page.close();
  }
  if (versions.size > 1)
    problems.push(
      `The canvases have different versions of this repository: ${[...versions]
        .map(([version, who]) => `${who.join(' and ')} ${version.slice(0, 10)}`)
        .join(', ')}.`,
    );
} finally {
  await browser.close();
  for (const engine of engines.values()) await engine.stop();
  for (const folder of [project, state]) rmSync(folder, { recursive: true, force: true });
}

for (const problem of problems) console.error(problem);
if (problems.length) process.exitCode = 1;
else console.warn('Every canvas has the same bar.');
