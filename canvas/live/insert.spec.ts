import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { AxeBuilder } from '@axe-core/playwright';
import { expect, test as base, type Page } from '@playwright/test';
import { Engine } from './engine';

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
const insert = (page: Page) => page.getByRole('button', { name: 'Insert', exact: true });
// Its name has its key too.
const table = (page: Page) => page.getByRole('menuitem', { name: /^Table/ });
const item = (page: Page, name: string) => page.getByRole('menuitem', { name, exact: true });

test('a chart is chosen by its picture, and is made of the selected cells', async ({
  page,
  engine,
}) => {
  await show(page, engine);
  await goTo(page, 'A1:D3');
  const charts = join(engine.root, BOOK, 'charts');
  const before = readdirSync(charts);
  await insert(page).click();
  await item(page, 'Line').click();
  await expect(page.locator('[data-float]')).toHaveCount(2);

  // It has the keyboard and is in sight, so that arrow keys move it.
  const made = page.locator('[data-float]:focus');
  await expect(made).toHaveCount(1);
  await expect(made.locator('svg').first()).toBeVisible();
  const view = (await page.locator('.sc-sheet').boundingBox())!;
  const box = (await made.boundingBox())!;
  expect(box.x).toBeGreaterThanOrEqual(view.x);
  expect(box.x + box.width).toBeLessThanOrEqual(view.x + view.width + 1);
  await expect.poll(() => readdirSync(charts).length).toBe(before.length + 1);
  const file = readdirSync(charts).find((name) => !before.includes(name))!;
  expect(JSON.parse(readFileSync(join(charts, file), 'utf8'))).toMatchObject({ type: 'line' });
  // The menu gives the focus to its button a moment later, and that must not take it back.
  await page.waitForTimeout(400);
  await expect(made).toHaveCount(1);

  await page.getByRole('button', { name: 'Undo' }).click();
  await expect(page.locator('[data-float]')).toHaveCount(1);
});

test('cells without numbers make no chart, and the page says why', async ({ page, engine }) => {
  await show(page, engine);
  await goTo(page, 'A30');
  await insert(page).click();
  await item(page, 'Pie').click();
  await expect(page.getByText('There are no numbers in these cells')).toBeVisible();
  await expect(page.locator('[data-float]')).toHaveCount(1);
  await expect(page.locator('.sc-sheet :focus')).toHaveCount(1);
});

test('several blocks of cells make one chart', async ({ page, engine }) => {
  await show(page, engine);
  await goTo(page, 'A1:A3,C1:C3');
  await insert(page).click();
  await item(page, 'Column').click();
  await expect(page.locator('[data-float]')).toHaveCount(2);
});

test('the pictures are walked with the arrow keys', async ({ page, engine }) => {
  await show(page, engine);
  await insert(page).focus();
  await page.keyboard.press('Enter');
  await expect(item(page, 'Column')).toBeFocused();
  await page.keyboard.press('ArrowRight');
  await expect(item(page, 'Stacked')).toBeFocused();
  await page.keyboard.press('ArrowDown');
  await expect(item(page, 'Area')).toBeFocused();
  await page.keyboard.press('ArrowDown');
  await expect(item(page, 'Combo')).toBeFocused();
  await page.keyboard.press('ArrowDown');
  await expect(item(page, 'Line sparklines')).toBeFocused();
  await page.keyboard.press('ArrowUp');
  await expect(item(page, 'Waterfall')).toBeFocused();
  await page.keyboard.press('ArrowUp');
  await expect(item(page, 'Pie')).toBeFocused();
});

test('small charts stand beside their rows and follow their numbers', async ({ page, engine }) => {
  await show(page, engine);
  await goTo(page, 'B2:D4');
  await insert(page).click();
  await item(page, 'Column sparklines').click();
  // Under the pixels, a cell says what its chart shows.
  const cells = page.locator('.sc-sheet [role="gridcell"]').filter({ hasText: /^columns of 3 / });
  await expect(cells).toHaveCount(3);
  // One is drawn anew when only a cell it reads changes.
  const was = await cells.last().textContent();
  await goTo(page, 'D4');
  await page.keyboard.type('987654');
  await page.keyboard.press('Enter');
  await expect(cells.last()).not.toHaveText(was!);
  await page.getByRole('button', { name: 'Undo' }).click();
  await expect(cells.last()).toHaveText(was!);
  await page.getByRole('button', { name: 'Undo' }).click();
  await expect(cells).toHaveCount(0);
});

test('a waterfall finds its totals, and the panel changes them', async ({ page, engine }) => {
  const { version } = await engine.tool<{ version: string }>('open_workbook', { path: BOOK });
  const values = [
    ['Sales', 100],
    ['Costs', -70],
    ['Left', '=B1+B2'],
    ['Tax', -10],
  ];
  await engine.tool('write_range', {
    path: BOOK,
    version,
    blocks: [{ at: 'Bridge!A1', values }],
    new_sheets: ['Bridge'],
  });
  await show(page, engine);
  await page.getByRole('tab', { name: 'Bridge' }).click();
  await goTo(page, 'A1:B4');
  const charts = join(engine.root, BOOK, 'charts');
  const before = readdirSync(charts);
  await insert(page).click();
  await item(page, 'Waterfall').click();
  await expect.poll(() => readdirSync(charts).length).toBe(before.length + 1);
  const file = join(
    charts,
    readdirSync(charts).find((name) => !before.includes(name))!,
  );
  const totals = () =>
    (JSON.parse(readFileSync(file, 'utf8')) as { series: { totals: string[] }[] }).series[0]!
      .totals;
  expect(totals()).toEqual(['Bridge!B1', 'Bridge!B3']);

  await page
    .locator('[data-float]')
    .first()
    .dblclick({ position: { x: 60, y: 16 } });
  const panel = page.getByRole('region', { name: 'Chart', exact: true });
  await expect(panel.getByRole('checkbox', { name: 'Left' })).toBeChecked();
  await panel.getByRole('checkbox', { name: 'Tax' }).check();
  await expect.poll(totals).toEqual(['Bridge!B1', 'Bridge!B3', 'Bridge!B4']);
  if (process.env.SHOT) await page.screenshot({ path: '/tmp/shots/waterfall.png' });
  const { violations } = await new AxeBuilder({ page }).include('.sc-rules').analyze();
  expect(violations).toEqual([]);
});

test('columns take a color for each side of zero', async ({ page, engine }) => {
  const { version } = await engine.tool<{ version: string }>('open_workbook', { path: BOOK });
  const at = { path: BOOK, version, new_sheets: ['Gap'] };
  const values = [
    ['Spring', 40],
    ['Winter', -25],
  ];
  const now = await engine.tool<{ version: string }>('write_range', {
    ...at,
    blocks: [{ at: 'Gap!A1', values }],
  });
  await engine.tool('add_chart', {
    path: BOOK,
    version: now.version,
    id: 'gap',
    type: 'column',
    categories: 'Gap!A1:A2',
    series: [{ name: 'Gap', values: 'Gap!B1:B2' }],
    place: { cell: 'Gap!D2' },
  });
  await show(page, engine);
  await page.getByRole('tab', { name: 'Gap' }).click();
  const chart = page.locator('[data-float]').first();
  const colors = () =>
    chart
      .locator('path[data-at]')
      .evaluateAll((all) => new Set(all.map((one) => one.getAttribute('fill'))).size);
  await expect.poll(colors).toBe(1);
  await chart.dblclick({ position: { x: 60, y: 16 } });
  const panel = page.getByRole('region', { name: 'Chart', exact: true });
  await expect(panel.getByText('Color', { exact: true })).toBeVisible();
  await panel.getByRole('combobox', { name: 'Colors around zero' }).click();
  await page.getByRole('option', { name: 'Green above zero, red below' }).click();
  await expect.poll(colors).toBe(2);
  // The two colors are the kit's, so there is none to choose.
  await expect(panel.getByText('Color', { exact: true })).toBeHidden();
  const file = join(engine.root, BOOK, 'charts/gap.json');
  const good = () =>
    (JSON.parse(readFileSync(file, 'utf8')) as { series: { good?: string }[] }).series[0]!.good;
  await expect.poll(good).toBe('up');
  if (process.env.SHOT) await page.screenshot({ path: '/tmp/shots/gap.png' });
  const { violations } = await new AxeBuilder({ page }).include('.sc-rules').analyze();
  expect(violations).toEqual([]);
});

test('rows, tables and sheets are added from it too', async ({ page, engine }) => {
  await show(page, engine);
  await goTo(page, 'A4');
  await insert(page).click();
  await item(page, 'Row above').click();
  // The menu closes first, and the new row is selected.
  await expect(page.getByRole('textbox', { name: 'Go to a cell, range or name' })).toHaveValue(
    '4:4',
  );
  await goTo(page, 'A5');
  await expect(page.getByRole('textbox', { name: 'Contents of A5' }).first()).toHaveText('Revenue');
  await insert(page).click();
  await table(page).click();
  await expect(page.getByRole('region', { name: 'Tables' })).toBeVisible();
  await insert(page).click();
  await item(page, 'Sheet').click();
  await expect(page.getByRole('tab', { name: 'Sheet 5' })).toHaveAttribute('aria-selected', 'true');
  await expect(page.locator('.sc-sheet :focus')).toHaveCount(1);
});

for (const colorScheme of ['light', 'dark'] as const)
  test(`the open menu passes axe in ${colorScheme}`, async ({ page, engine }) => {
    await page.emulateMedia({ colorScheme });
    await show(page, engine);
    await insert(page).click();
    await item(page, 'Pie').waitFor();
    await expect(page.getByRole('menu')).toHaveCSS('opacity', '1');
    if (process.env.SHOT) await page.screenshot({ path: `/tmp/shots/insert-${colorScheme}.png` });
    const { violations } = await new AxeBuilder({ page }).include('[role="menu"]').analyze();
    expect(violations).toEqual([]);
  });
