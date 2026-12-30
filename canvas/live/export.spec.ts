import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { AxeBuilder } from '@axe-core/playwright';
import { expect, test as base, type Page } from '@playwright/test';
import { Engine } from './engine';
import { exportAs, exportButton, exportExcel } from './menus';

const BOOK = 'bike-share.sheet';

const test = base.extend<{ engine: Engine }>({
  // Playwright wants the braces, even around nothing.
  // eslint-disable-next-line no-empty-pattern
  engine: async ({}, run) => {
    const engine = await Engine.start(`examples/${BOOK}`);
    await run(engine);
    await engine.stop();
  },
});

const show = async (page: Page, engine: Engine) => {
  const book = await engine.tool<{ canvas: string }>('open_workbook', { path: BOOK });
  await page.goto(book.canvas);
  await page.getByRole('tab', { name: 'Plan' }).click();
  await page.locator('[data-float] svg').first().waitFor();
};
const goTo = async (page: Page, where: string) => {
  const box = page.getByRole('textbox', { name: 'Go to a cell, range or name' });
  await box.fill(where);
  await box.press('Enter');
  await expect(page.locator('.sc-sheet :focus')).toHaveCount(1);
};
const card = (page: Page) => page.getByRole('region', { name: 'Export' });

test('a sheet saved as CSV has what is still being typed', async ({ page, engine }) => {
  await show(page, engine);
  await goTo(page, 'A20');
  await page.keyboard.type('Typed a moment ago');
  const [download] = await Promise.all([
    page.waitForEvent('download'),
    exportAs(page, 'This sheet as CSV'),
  ]);
  expect(readFileSync(await download.path(), 'utf8')).toContain('Typed a moment ago');
});

test('the Excel file is downloaded, with what is still being typed', async ({ page, engine }) => {
  await show(page, engine);
  await goTo(page, 'A20');
  await page.keyboard.type('Typed a moment ago');
  const [download] = await Promise.all([page.waitForEvent('download'), exportExcel(page)]);
  expect(download.suggestedFilename()).toBe('bike-share.xlsx');
  const file = await download.path();
  const kept = join(engine.root, 'build/bike-share.xlsx');
  expect(readFileSync(file).equals(readFileSync(kept))).toBe(true);
  expect(execFileSync('unzip', ['-p', file, 'xl/sharedStrings.xml'], { encoding: 'utf8' })).toContain('Typed a moment ago'); // prettier-ignore

  // It says where the file is, and what is not in it.
  await expect(card(page).getByRole('heading', { level: 2 })).toHaveText(
    'The Excel file is ready.',
  );
  await expect(card(page)).toContainText('build/bike-share.xlsx');
  await expect(card(page)).toContainText('1 open suggestion is not in the file.');
  if (process.env.SHOT) await page.screenshot({ path: '/tmp/shots/export.png' });
  const { violations } = await new AxeBuilder({ page }).include('.dc-export').analyze();
  expect(violations).toEqual([]);

  const [again] = await Promise.all([
    page.waitForEvent('download'),
    card(page).getByRole('button', { name: 'Download again' }).click(),
  ]);
  expect(again.suggestedFilename()).toBe('bike-share.xlsx');
  await page.keyboard.press('Escape');
  await expect(card(page)).toHaveCount(0);
  // Back to where it was asked for.
  await expect(exportButton(page)).toBeFocused();
});

test('what was cleared a moment ago is not in the file', async ({ page, engine }) => {
  await show(page, engine);
  await goTo(page, 'A20');
  await page.keyboard.type('Not for others');
  await page.keyboard.press('Enter');
  await expect.poll(() => readFileSync(join(engine.root, BOOK, 'sheets/plan.cells'), 'utf8')).toContain('Not for others'); // prettier-ignore
  await goTo(page, 'A20');
  await page.keyboard.press('Delete');
  const [download] = await Promise.all([page.waitForEvent('download'), exportExcel(page)]);
  const file = await download.path();
  expect(execFileSync('unzip', ['-p', file, 'xl/sharedStrings.xml'], { encoding: 'utf8' })).not.toContain('Not for others'); // prettier-ignore
});

test('a cell with an error is named, and is one click away', async ({ page, engine }) => {
  await show(page, engine);
  await goTo(page, 'F30');
  await page.keyboard.type('=1/0');
  await page.keyboard.press('Enter');
  await goTo(page, 'A1');
  await exportExcel(page);
  const error = card(page).getByRole('listitem').filter({ hasText: 'Plan!F30' });
  await error.getByRole('button', { name: 'Show me' }).click();
  const box = page.getByRole('textbox', { name: 'Go to a cell, range or name' });
  await expect(box).toHaveValue('F30');
});

test('a workbook with a long history is exported too', async ({ page, engine }) => {
  await show(page, engine);
  // An empty snapshot, and more bytes after it than a question usually has.
  const status = await page.evaluate(async (path) => {
    const body = JSON.stringify({ path, seen: 'A'.repeat(8_000_000) });
    const headers = { 'content-type': 'application/json' };
    return (await fetch('/api/sheet/export', { method: 'POST', headers, body })).status;
  }, BOOK);
  expect(status).toBe(200);
});

test('a file that is not made says why', async ({ page, engine }) => {
  await show(page, engine);
  await goTo(page, 'A20');
  await page.keyboard.type(`ghp_${'a1'.repeat(18)}`);
  await page.keyboard.press('Enter');
  await exportExcel(page);
  await expect(card(page).getByRole('heading')).toHaveText('The Excel file was not exported.');
  await expect(card(page)).toContainText('Plan!A20');
  await card(page).getByRole('button', { name: 'Close' }).click();
  await expect(card(page)).toHaveCount(0);
});

test('a dashboard is downloaded as a web page, with only what it needs', async ({ page }) => {
  const kayaks = await Engine.start('examples/harbour-kayaks.sheet');
  const book = await kayaks.tool<{ canvas: string }>('open_workbook', {
    path: 'harbour-kayaks.sheet',
  });
  await page.goto(book.canvas);
  await page.getByRole('tab', { name: 'Dashboard' }).click();
  await page.locator('.sd-svg svg').first().waitFor();
  await page.getByRole('button', { name: 'Export', exact: true }).click();
  const [download] = await Promise.all([
    page.waitForEvent('download'),
    page.getByRole('menuitem', { name: 'This dashboard as a web page' }).click(),
  ]);
  expect(download.suggestedFilename()).toBe('harbour-kayaks.dashboard.html');
  await expect(card(page).getByRole('heading', { level: 2 })).toHaveText('The web page is ready.');
  await expect(card(page)).toContainText('Only what the dashboard needs is in the file.');
  if (process.env.SHOT) await page.screenshot({ path: '/tmp/shots/export-dashboard.png' });
  const file = await download.path();
  const kept = join(kayaks.root, 'build/harbour-kayaks.dashboard.html');
  expect(readFileSync(file).equals(readFileSync(kept))).toBe(true);
  await kayaks.stop();
});
