import { AxeBuilder } from '@axe-core/playwright';
import { expect, test as base, type Page } from '@playwright/test';
import { Engine } from './engine';

const BOOK = 'harbour-kayaks.sheet';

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
  const book = await engine.tool<{ canvas: string; version: string }>('open_workbook', {
    path: BOOK,
  });
  await page.goto(book.canvas);
  await page.locator('.sc-dashboard .sd-svg svg').first().waitFor();
  return book;
};
const tile = (page: Page, name: string) => page.getByRole('region', { name, exact: true });
const explain = async (page: Page, name: string) => {
  await tile(page, name).hover();
  await page.getByRole('button', { name: `Options for ${name}`, exact: true }).click();
  await page.getByRole('menuitem', { name: 'Explain this' }).click();
};
const panel = (page: Page) => page.getByRole('region', { name: 'Explanation' });
const value = (page: Page) => panel(page).locator('.sc-explain-value');

test('a number on a dashboard leads back to its formula and the cells under it', async ({
  page,
  engine,
}) => {
  await show(page, engine);
  await explain(page, 'Margin');
  const side = panel(page);
  await expect(side.getByRole('heading', { name: 'Margin' })).toBeFocused();
  await expect(side.getByText('=IF(B7=0,NA(),B10/B7)')).toBeVisible();
  const shown = await tile(page, 'Margin').locator('.sd-value').innerText();
  await expect(value(page)).toHaveText(shown);

  // On to a cell it reads, and back.
  await side.getByRole('button', { name: /^Profit, Actual/ }).click();
  await expect(side.getByText('=B7-B9')).toBeVisible();
  await side.getByRole('button', { name: 'Back' }).click();
  await expect(value(page)).toHaveText(shown);

  // The other value of the tile, which someone typed.
  await side.getByText('Compared with').click();
  await side.getByRole('button', { name: /against the aim/ }).click();
  await expect(value(page)).toHaveText('60.0%');
  await expect(side.getByText('This value was typed in.')).toBeVisible();

  // To its cell, with the panel still there, and Escape to close it.
  await side.getByRole('button', { name: 'Dashboard!C11' }).click();
  await page.getByRole('grid', { name: 'Dashboard' }).waitFor();
  const box = page.getByRole('textbox', { name: 'Go to a cell, range or name' });
  await expect(box).toHaveValue('C11');
  await side.getByRole('button', { name: 'Back' }).press('Escape');
  await expect(side).toHaveCount(0);
  await expect(page.locator('.sc-sheet :focus')).toHaveCount(1);
});

test('every figure of a chart and of a table can be explained', async ({ page, engine }) => {
  await show(page, engine);
  await explain(page, 'Revenue by month');
  const side = panel(page);
  await side.getByRole('button', { name: /^Mar 2026/ }).first().click(); // prettier-ignore
  await expect(side.getByRole('heading', { name: /, Mar 2026$/ })).toBeVisible();
  await expect(side.getByText('Trips[Revenue]').first()).toBeVisible();

  // The table as it is ordered now, with its rows by name.
  const list = tile(page, 'Every region, month by month');
  await list.getByRole('button', { name: /^Trips/ }).click();
  await explain(page, 'Every region, month by month');
  const first = side.locator('details').first().getByRole('button').first();
  const trips = await list.getByRole('row').nth(1).getByRole('cell').nth(2).innerText();
  await expect(first.locator('.sc-explain-shows')).toHaveText(trips);
  await first.click();
  await expect(value(page)).toHaveText(trips);
  // Another order there is the order here as well.
  await side.getByRole('button', { name: 'Back' }).click();
  await list.getByRole('button', { name: /^Trips/ }).click();
  await expect(first.locator('.sc-explain-shows')).not.toHaveText(trips);
  await side.getByRole('button', { name: 'Close explanation' }).click();
  await expect(list).toBeFocused();
});

test('an explanation keeps up with the workbook', async ({ page, engine }) => {
  await show(page, engine);
  await explain(page, 'Revenue');
  await expect(value(page)).toHaveText('$317,815');
  await page.getByRole('button', { name: 'Region All', exact: true }).click();
  await page.getByRole('menuitemradio', { name: 'Islands' }).click();
  await expect(value(page)).toHaveText('$136,610');
});

test('it goes with its cell when rows are inserted above', async ({ page, engine }) => {
  await show(page, engine);
  await explain(page, 'Revenue by month');
  const side = panel(page);
  await side.getByRole('button', { name: /^Mar 2026/ }).first().click(); // prettier-ignore
  const march = await value(page).innerText();
  await side.getByRole('button', { name: 'Dashboard!B18' }).click();
  const box = page.getByRole('textbox', { name: 'Go to a cell, range or name' });
  await expect(box).toHaveValue('B18');
  await box.fill('A15');
  await box.press('Enter');
  await page.keyboard.press('Shift+F10');
  await page.getByRole('menuitem', { name: 'Insert', exact: true }).click();
  await page.getByRole('menuitem', { name: 'Insert row above' }).click();
  await expect(side.getByRole('button', { name: 'Dashboard!B19' })).toBeVisible();
  await expect(value(page)).toHaveText(march);
});

test('on a phone it makes way for the cells it leads to', async ({ page, engine }) => {
  await page.setViewportSize({ width: 390, height: 800 });
  await show(page, engine);
  await explain(page, 'Revenue');
  await panel(page).getByRole('button', { name: 'Dashboard!B7' }).click();
  await page.getByRole('grid', { name: 'Dashboard' }).waitFor();
  await expect(panel(page)).toHaveCount(0);
  await expect(page.locator('.sc-sheet :focus')).toHaveCount(1);
});

test('a cell of a sheet is explained from its menu', async ({ page, engine }) => {
  await show(page, engine);
  await page.getByRole('button', { name: 'Show cells' }).click();
  const box = page.getByRole('textbox', { name: 'Go to a cell, range or name' });
  await box.fill('B12');
  await box.press('Enter');
  await page.keyboard.press('Shift+F10');
  await page.getByRole('menuitem', { name: 'Explain B12' }).click();
  await expect(panel(page).getByRole('heading', { name: /Revenue for each trip/ })).toBeFocused();
  await expect(panel(page).getByText('=IF(B8=0,NA(),B7/B8)')).toBeVisible();
  // Its address leads to the cell, where the person can go on with the keyboard.
  await panel(page).getByRole('button', { name: 'Dashboard!B12', exact: true }).click();
  await expect(page.locator('.sc-sheet :focus')).toHaveCount(1);
  // One panel at a time stands beside the sheet.
  await page.getByRole('button', { name: 'Conditional formats' }).click();
  await expect(page.getByRole('region', { name: 'Conditional formats' })).toBeVisible();
  await expect(panel(page)).toHaveCount(0);
});

for (const colorScheme of ['light', 'dark'] as const)
  test(`the panel passes axe in ${colorScheme}, beside the dashboard and on a phone`, async ({
    page,
    engine,
  }) => {
    await page.emulateMedia({ colorScheme });
    await show(page, engine);
    await explain(page, 'Revenue');
    await expect(value(page)).toHaveText('$317,815');
    for (const width of [1280, 390]) {
      await page.setViewportSize({ width, height: 800 });
      await expect(panel(page)).toBeInViewport({ ratio: 1 });
      const { violations } = await new AxeBuilder({ page }).include('.sc-explain').analyze();
      expect(violations).toEqual([]);
      await page.screenshot({ path: test.info().outputPath(`${colorScheme}-${width}.png`) });
    }
  });
