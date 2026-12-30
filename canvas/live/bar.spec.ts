import { expect, test } from '@playwright/test';
import { barProblems } from '../../vendor/canvas-design/plugin/bar-check.mjs';
import { Engine } from './engine';
import { claudeMenu, exportButton } from './menus';

let engine: Engine;
let canvas: string;
const BOOK = 'bike-share.sheet';
test.beforeAll(async () => {
  engine = await Engine.start('examples/bike-share.sheet');
  ({ canvas } = await engine.tool<{ canvas: string }>('open_workbook', { path: BOOK }));
});
test.afterAll(() => engine.stop());

test('the shared keys go to a suggestion and accept it, and Review counts what is left', async ({
  page,
}) => {
  await page.goto(canvas);
  const review = page.getByRole('button', { name: /^Review\b/ });
  await expect(review).toHaveAccessibleName(/1 suggestion/);
  await page.keyboard.press('Control+Alt+.');
  await page.getByRole('button', { name: 'More for the review' }).click();
  // Accept is first, as in every canvas.
  const words = await page.getByRole('menuitem').allTextContents();
  const at = (word: string) => words.findIndex((one) => one.startsWith(word));
  expect(at('Accept')).toBeGreaterThan(-1);
  expect(at('Accept')).toBeLessThan(at('Reject'));
  await page.keyboard.press('Escape');
  await page.keyboard.press('Control+Alt+Enter');
  await expect(review).not.toHaveAccessibleName(/suggestion/);
});

test('the bar has everything in a narrow window, and nothing runs over', async ({ page }) => {
  await page.goto(canvas);
  await page.getByRole('grid').first().waitFor();
  for (const width of [1440, 1024, 780, 560, 360]) {
    await page.setViewportSize({ width, height: 800 });
    await expect(claudeMenu(page)).toBeVisible();
    await expect(page.getByRole('button', { name: /^Review\b/ })).toBeVisible();
    await expect(async () => {
      const over = await page.evaluate(() => {
        const bar = document.querySelector('header')!;
        return bar.scrollWidth - bar.clientWidth;
      });
      expect(over).toBeLessThanOrEqual(0);
    }).toPass();
  }
  await page.setViewportSize({ width: 1440, height: 800 });
  await expect(exportButton(page)).toBeVisible();
});

test('light and dark are chosen in View, and stay for the next page', async ({ page }) => {
  await page.goto(canvas);
  const dark = async () => page.evaluate(() => document.documentElement.dataset.theme);
  await page.getByRole('button', { name: 'View', exact: true }).click();
  await page.getByRole('menuitem', { name: 'Theme' }).click();
  await page.getByRole('menuitemcheckbox', { name: 'Dark' }).click();
  await expect.poll(dark).toBe('dark');
  await page.reload();
  await expect.poll(dark).toBe('dark');
});

test('the bar is the one that every canvas has', async ({ page }) => {
  await page.goto(canvas);
  expect(await barProblems(page, { own: ['What if'] })).toEqual([]);
});
