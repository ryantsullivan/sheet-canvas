#!/usr/bin/env node
// Times the canvas page on the very large workbook that `cargo run --release -p sheet-canvas --example
// million` leaves in out/million: opening it, typing and scrolling, in a real browser against a real
// engine. The example times the rest. Build both first: `pnpm canvas` and
// `cargo build --release -p sheet-canvas --bins`.
//
//   node scripts/million-page.mjs [folder] [rows]
//
// Each line has the time until the page shows the result and the longest that it did not answer.
import { createRequire } from 'node:module';
import { join, resolve } from 'node:path';
import { Engine } from '../vendor/canvas-design/plugin/engine-client.mjs';

const repo = resolve(import.meta.dirname, '..');
const { chromium } = createRequire(join(repo, 'canvas/package.json'))('@playwright/test');
const root = resolve(process.argv[2] ?? join(repo, 'out/million'));
const rows = Number(process.argv[3] ?? 100_000);
const book = 'orders.sheet';

process.env.SHEET_CANVAS_WEB ??= join(repo, 'canvas/dist');
const engine = new Engine(join(repo, 'target/release/sheet-canvas-engine'), root);
await engine.start();
const browser = await chromium.launch({ executablePath: process.env.PW_CHROMIUM_PATH });
const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
page.on('pageerror', (e) => console.log(`the page failed: ${e.message}`));
page.on('console', (m) => m.type() === 'error' && console.log(`the page says: ${m.text()}`));
await page.addInitScript(() => {
  globalThis.busy = [];
  new PerformanceObserver((list) => {
    for (const one of list.getEntries()) globalThis.busy.push(one.duration);
  }).observe({ type: 'longtask' });
  const make = WebAssembly.instantiate;
  globalThis.memories = [];
  WebAssembly.instantiate = async (...args) => {
    const made = await make.apply(WebAssembly, args);
    const memory = (made.exports ?? made.instance?.exports)?.memory;
    if (memory) globalThis.memories.push(memory);
    return made;
  };
});

/** @param {string} what @param {() => Promise<unknown>} work */
async function timed(what, work) {
  await page.evaluate(() => void (globalThis.busy.length = 0));
  const from = performance.now();
  await work();
  const ms = performance.now() - from;
  // Long tasks are told of a moment after they end.
  await page.waitForTimeout(100);
  const seen = await page.evaluate(() => ({
    busy: Math.max(0, ...globalThis.busy),
    all: globalThis.busy.reduce((a, b) => a + b, 0),
    mb: Math.max(0, ...globalThis.memories.map((m) => m.buffer.byteLength)) / 2 ** 20,
  }));
  const [time, busy, all] = [ms, seen.busy, seen.all].map((n) => n.toFixed(0).padStart(6));
  console.log(
    `${time} ms, busy ${all}, longest ${busy}  ${what.padEnd(42)} ${seen.mb.toFixed(0)} MB`,
  );
}

const box = page.getByRole('textbox', { name: 'Go to a cell, range or name' });
const goTo = async (/** @type {string} */ where) => {
  await box.fill(where);
  await box.press('Enter');
  await page.waitForFunction(() => document.querySelector('.sc-sheet :focus'));
};
const settled = () =>
  page.evaluate(() => new Promise((done) => requestAnimationFrame(() => setTimeout(done))));

try {
  const from = performance.now();
  const { canvas } = await engine.call('open_workbook', { path: book });
  console.log(`${(performance.now() - from).toFixed(0).padStart(6)} ms  Claude opens the workbook`);
  await page.goto('about:blank');
  await timed('open the page', async () => {
    await page.goto(canvas);
    await page.getByRole('grid').waitFor({ timeout: 120_000 });
  });
  await timed('show the orders', async () => {
    await page.getByRole('tab', { name: 'Orders' }).click();
    await page.getByRole('grid', { name: 'Orders' }).waitFor();
  });
  await timed('go to the last row', () => goTo(`A${rows}`));
  // Something else at each run, since typing what is there already changes nothing.
  const some = 10 + (Date.now() % 1000);
  for (const [what, where, input] of [
    ['type a number that three formulas read', 'D500', `${some}`],
    ['type another', 'D501', `${some + 1}`],
    ['type a word in an empty cell', 'L500', `note ${some}`],
    ['type a formula', 'M500', `=H500*${some}`],
  ]) {
    await goTo(where);
    await page.keyboard.type(input);
    await timed(what, async () => {
      await page.keyboard.press('Enter');
      await settled();
    });
    // The engine and the panels have their turn.
    await timed('    and what comes after it', () => page.waitForTimeout(1500));
  }
  await timed('undo', async () => {
    await page.keyboard.press('Control+z');
    await settled();
  });
  const grid = await page.locator('.sc-sheet').boundingBox();
  if (grid) await page.mouse.move(grid.x + 300, grid.y + 300);
  const frames = page.evaluate(
    () =>
      new Promise((done) => {
        const at = [];
        const end = performance.now() + 3000;
        const tick = (/** @type {number} */ now) => {
          at.push(now);
          if (now < end) requestAnimationFrame(tick);
          else done(at.slice(1).map((t, i) => t - at[i]));
        };
        requestAnimationFrame(tick);
      }),
  );
  for (let i = 0; i < 150; i++) {
    await page.mouse.wheel(0, 900);
    await page.waitForTimeout(12);
  }
  const gaps = /** @type {number[]} */ (await frames).sort((a, b) => a - b);
  const at = (/** @type {number} */ share) =>
    gaps[Math.floor((gaps.length - 1) * share)].toFixed(0);
  console.log(
    `scrolling: a frame every ${at(0.5)} ms, 1 in 20 over ${at(0.95)} ms, the longest ${at(1)} ms`,
  );
} finally {
  await browser.close();
  const from = performance.now();
  await engine.stop();
  console.log(
    `${(performance.now() - from).toFixed(0).padStart(6)} ms  the engine saves and stops`,
  );
}
