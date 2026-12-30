// The small things a second look at the page asked for, on a real workbook.
import { readFile } from 'node:fs/promises';
import { expect, test as base, type Page } from '@playwright/test';
import { Engine } from './engine';

const BOOK = 'bike-share.sheet';
const test = base.extend<{ engine: Engine }>({
  // eslint-disable-next-line no-empty-pattern
  engine: async ({}, run) => {
    const engine = await Engine.start(`examples/${BOOK}`);
    await run(engine);
    await engine.stop();
  },
});
const box = (page: Page) => page.getByRole('textbox', { name: 'Go to a cell, range or name' });
const goTo = async (page: Page, where: string) => {
  await box(page).fill(where);
  await box(page).press('Enter');
  await expect(page.locator('.sc-sheet :focus')).toHaveCount(1);
};
const command = async (page: Page, name: string) => {
  await page.keyboard.press('Control+k');
  await page.getByRole('combobox', { name: /command/i }).fill(name);
  await page.getByRole('option', { name }).first().click();
};

test.beforeEach(async ({ page, engine }) => {
  const book = await engine.tool<{ canvas: string }>('open_workbook', { path: BOOK });
  await page.goto(book.canvas);
  await page.getByRole('grid').waitFor();
});

test('colors, sizes and a CSV of the sheet are commands', async ({ page, engine }) => {
  await page.getByRole('tab', { name: 'Stations' }).click();
  await goTo(page, 'B2');
  await command(page, 'Fill color: Good');
  const cells = () => readFile(`${engine.root}/${BOOK}/sheets/stations.cells`, 'utf8');
  await expect.poll(cells).toMatch(/B2 +160 .*style:/);
  await command(page, 'Column width');
  const field = page.getByRole('textbox', { name: 'Size in pixels' });
  await expect(field).toHaveValue('90');
  await field.fill('5');
  await expect(page.getByText('A whole number from 8 to 2000.')).toBeVisible();
  await field.fill('200');
  await field.press('Enter');
  // The keyboard is back in the sheet.
  await expect(page.locator('.sc-sheet :focus')).toHaveCount(1);
  await expect
    .poll(async () => await readFile(`${engine.root}/${BOOK}/sheets/stations.json`, 'utf8'))
    .toContain('200');

  const saved = page.waitForEvent('download');
  await command(page, 'Save this sheet as CSV');
  const file = await saved;
  expect(file.suggestedFilename()).toBe('Stations.csv');
  const text = await readFile(await file.path(), 'utf8');
  expect(text.replace('\ufeff', '').split('\r\n')[1]).toBe('Harbour Square,160,624,3.90');
});

test('Ctrl+A outside the cells leaves the words of the page alone', async ({ page }) => {
  await page.getByRole('button', { name: 'What if' }).focus();
  await page.keyboard.press('Control+a');
  expect(await page.evaluate(() => String(getSelection()))).toBe('');
});
