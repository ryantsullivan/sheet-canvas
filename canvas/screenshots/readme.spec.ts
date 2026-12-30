// Takes the pictures in the README: `pnpm screenshots` from the root of the repo. Each one is the
// real page on a real engine, over the made-up workbooks in `examples/`, with the calls that Claude
// would make. A picture that is added here also needs its place in README.md, which
// `scripts/readme.test.mjs` checks.
import { cpSync, mkdirSync, mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { expect, test as base, type Page } from '@playwright/test';
import { Engine, hook } from '../live/engine';
import { claudeMenu, exportExcel, openWalkthroughs } from '../live/menus';

const repo = join(dirname(fileURLToPath(import.meta.url)), '../..');
const images = process.env.SCREENSHOTS ?? join(repo, 'assets/readme');
const BIKES = 'bike-share.sheet';
const KAYAKS = 'harbour-kayaks.sheet';
const LAKE = 'lake-hire.sheet';

const test = base.extend<{ engine: Engine }>({
  // Playwright wants the braces, even around nothing.
  // eslint-disable-next-line no-empty-pattern
  engine: async ({}, run) => {
    // The page may show the name of the project's folder, so it has one that reads well.
    const home = mkdtempSync(join(tmpdir(), 'sheet-shots-'));
    const root = join(home, 'harbour-city');
    mkdirSync(root);
    for (const book of [BIKES, KAYAKS, LAKE])
      cpSync(join(repo, 'examples', book), join(root, book), { recursive: true });
    // The linked file is where the example says it is.
    cpSync(join(repo, 'examples/data'), join(root, 'examples/data'), { recursive: true });
    const engine = await Engine.join(root);
    await run(engine);
    await engine.stop();
    rmSync(home, { recursive: true, force: true });
  },
});

const open = async (page: Page, engine: Engine, path: string) => {
  const book = await engine.tool<{ canvas: string; version: string }>('open_workbook', { path });
  // Comments and suggestions say how long ago they were made, so the time is always the same.
  await page.clock.setFixedTime('2026-12-22T10:00:00Z');
  await page.goto(book.canvas);
  await page.getByText('Saved', { exact: true }).waitFor();
  return book;
};
/** Has Claude listen, as it does in a session, and waits until the page knows. */
const listening = async (page: Page, engine: Engine) => {
  void hook(engine, 'listen');
  await expect(page.getByText(/^The AI is not listening now/)).toHaveCount(0);
};
const reviewPanel = (page: Page) =>
  page.getByRole('complementary', { name: 'Suggestions and comments' });
/** Opens the example that has a suggestion, without the panel that it opens beside the sheet. */
const openBikes = async (page: Page, engine: Engine) => {
  const book = await open(page, engine, BIKES);
  await reviewPanel(page).waitFor();
  await page.getByRole('button', { name: /^Review/ }).click();
  await expect(reviewPanel(page)).toHaveCount(0);
  return book;
};
const tab = async (page: Page, name: string) => {
  await page.getByRole('tab', { name }).click();
  await page.getByRole('grid', { name }).waitFor();
};
const goTo = async (page: Page, where: string) => {
  const box = page.getByRole('textbox', { name: 'Go to a cell, range or name' });
  await box.fill(where);
  await box.press('Enter');
  await expect(page.locator('.sc-sheet :focus')).toHaveCount(1);
};
const take = async (page: Page, name: string) => {
  await page.evaluate(() => document.fonts.ready);
  await page.screenshot({ path: join(images, `${name}.png`), animations: 'disabled' });
};

test('canvas', async ({ page, engine }) => {
  const { version } = await openBikes(page, engine);
  await tab(page, 'Plan');
  await page.locator('.sc-sheet svg').first().waitFor();
  await goTo(page, 'C4');
  await engine.tool('write_range', {
    path: BIKES,
    version,
    mode: 'direct',
    blocks: [
      { at: 'Plan!A11', values: 'Profit per ride' },
      { at: 'Plan!B11:D11', values: '=B8/B3', format: 'currency2', role: 'output' },
    ],
  });
  await expect(page.getByText('Writing Plan!')).toBeVisible();
  await take(page, 'canvas');
});

test('formula', async ({ page, engine }) => {
  await openBikes(page, engine);
  await tab(page, 'Plan');
  await goTo(page, 'A11');
  await page.keyboard.type('Cost share of a fare');
  await page.keyboard.press('Tab');
  await page.keyboard.type('=SUM(B5:B6)/B3/Rev');
  await page.getByRole('option', { name: /RevenuePerRide/ }).waitFor();
  await take(page, 'formula');
});

test('pivot', async ({ page, engine }) => {
  const { version } = await openBikes(page, engine);
  await engine.tool('set_style', {
    path: BIKES,
    version,
    mode: 'direct',
    layout: [{ sheet: 'Summary', columns: { A: 230, B: 130, C: 40 }, rows: { 2: 34 } }],
  });
  await tab(page, 'Summary');
  await page.locator('.sc-sheet svg').first().waitFor();
  await goTo(page, 'E3');
  // Claude's name stays in the bar below for a while after each call.
  await expect(page.getByText('Formatting the workbook')).toHaveCount(0, { timeout: 15_000 });
  await take(page, 'pivot');
});

for (const [name, colorScheme] of [
  ['dashboard', 'light'],
  ['dark', 'dark'],
] as const)
  test(name, async ({ page, engine }) => {
    await page.emulateMedia({ colorScheme });
    await open(page, engine, KAYAKS);
    await page.locator('.sc-dashboard .sd-svg svg').nth(1).waitFor();
    await take(page, name);
  });

test('controls', async ({ page, engine }) => {
  await open(page, engine, LAKE);
  const price = page.getByRole('slider', { name: 'Price for a day' });
  await price.focus();
  for (let n = 0; n < 7; n++) await page.keyboard.press('ArrowRight');
  await expect(price).toHaveAttribute('aria-valuetext', '$52');
  await take(page, 'controls');
});

test('explain', async ({ page, engine }) => {
  await open(page, engine, KAYAKS);
  await page.getByRole('region', { name: 'Margin', exact: true }).hover();
  await page.getByRole('button', { name: 'Options for Margin', exact: true }).click();
  await page.getByRole('menuitem', { name: 'Explain this' }).click();
  await page.getByRole('region', { name: 'Explanation' }).waitFor();
  await page.mouse.move(0, 0);
  await take(page, 'explain');
});

test('scenarios', async ({ page, engine }) => {
  await openBikes(page, engine);
  await tab(page, 'Inputs');
  await page.getByRole('button', { name: 'What if', exact: true }).click();
  const panel = page.getByRole('complementary', { name: 'What if' });
  await expect(panel.getByRole('row', { name: /^Operating profit/ }).first()).toContainText('%');
  await expect(panel.locator('[aria-busy]')).toHaveCount(0);
  await page.mouse.move(0, 0);
  await take(page, 'scenarios');
});

test('suggestion', async ({ page, engine }) => {
  await open(page, engine, BIKES);
  await tab(page, 'Inputs');
  // The example has a suggestion of its own, which opens the panel.
  const panel = reviewPanel(page);
  await goTo(page, 'B4');
  await expect(panel.getByRole('table')).toHaveCount(1);
  await expect(panel.locator('[aria-busy="true"]')).toHaveCount(0);
  await listening(page, engine);
  await panel.evaluate((el) => el.scrollTo(0, 0));
  await page.mouse.move(0, 0);
  await take(page, 'suggestion');
});

test('ask-claude', async ({ page, engine }) => {
  await open(page, engine, BIKES);
  await tab(page, 'Plan');
  await page.locator('.sc-sheet svg').first().waitFor();
  await goTo(page, 'B8:D8');
  await claudeMenu(page).click();
  await page.getByRole('menuitem', { name: 'Ask AI' }).click();
  await page.keyboard.type('Why does profit grow faster than revenue?');
  await page.keyboard.press('Control+Enter');
  const panel = reviewPanel(page);
  const asked = panel.getByRole('article', { name: 'Comment on Plan!B8:D8' });
  await expect(asked).toContainText(/The AI is not listening now|Waiting for the AI/);
  const { requests } = await engine.tool<{ requests: { thread: string }[] }>('await_requests', {
    path: BIKES,
    timeout_sec: 20,
  });
  await engine.tool('reply', {
    path: BIKES,
    thread: requests.at(-1)!.thread,
    body: 'The fixed cost in Plan!B6:D6 is $480,000 in every year, however many bikes there are. Each added bike brings in $2,772 a year and costs $1,150, so $1,622 of it goes to profit.',
  });
  await expect(asked).toContainText('goes to profit');
  await listening(page, engine);
  await panel.evaluate((el) => el.scrollTo(0, 0));
  await page.mouse.move(0, 0);
  await take(page, 'ask-claude');
});

test('export', async ({ page, engine }) => {
  await openBikes(page, engine);
  await tab(page, 'Plan');
  await page.locator('.sc-sheet svg').first().waitFor();
  await Promise.all([page.waitForEvent('download'), exportExcel(page)]);
  await page.locator('.dc-export').getByRole('heading', { level: 2 }).waitFor();
  await page.mouse.move(0, 0);
  await take(page, 'export');
});

test('walkthrough', async ({ page, engine }) => {
  await openBikes(page, engine);
  await openWalkthroughs(page);
  await page.getByRole('menuitem', { name: 'How profit comes about' }).click();
  await page.locator('.sc-walk').getByRole('button', { name: 'Next' }).click();
  await expect(page.locator('.sc-walk')).toContainText('2 of 4');
  await expect(page.locator('.sc-walk-ring')).toHaveCount(1);
  await take(page, 'walkthrough');
});
