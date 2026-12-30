import { existsSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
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
  const book = await engine.tool<{ canvas: string; version: string }>('open_workbook', {
    path: BOOK,
  });
  await page.goto(book.canvas);
  await page.getByRole('tab', { name: 'Plan' }).click();
  await chart(page).locator('svg').first().waitFor();
  return book;
};
const chart = (page: Page) => page.locator('[data-float="revenue-and-cost"]');
const place = (engine: Engine) => {
  const path = join(engine.root, BOOK, 'charts/revenue-and-cost.json');
  if (!existsSync(path)) return null;
  return (JSON.parse(readFileSync(path, 'utf8')) as { place?: object }).place;
};

test('a chart floats on its sheet, and is drawn again as cells change', async ({
  page,
  engine,
}) => {
  const { version } = await show(page, engine);
  await expect(chart(page).getByRole('heading')).toHaveText(/^Revenue passes/);
  const line = () => chart(page).locator('.sd-svg').innerHTML();
  const before = await line();
  await engine.tool('write_range', {
    path: BOOK,
    version,
    blocks: [{ at: 'Inputs!B2', values: [[2000]] }],
    mode: 'direct',
  });
  await expect.poll(line).not.toBe(before);
});

test('moving and removing it are saved, and undo brings it back', async ({ page, engine }) => {
  await show(page, engine);
  const was = place(engine);
  const { x, y } = (await chart(page).boundingBox())!;
  await page.mouse.move(x + 60, y + 16);
  await page.mouse.down();
  await page.mouse.move(x + 60, y + 16 + 24 * 3, { steps: 5 });
  await page.mouse.up();
  await expect
    .poll(() => place(engine))
    .toEqual({ sheet: 'plan', cell: 'F4', width: 560, height: 320 });
  await page.keyboard.press('Control+z');
  await expect.poll(() => place(engine)).toEqual(was);

  await chart(page).hover();
  await page.getByRole('button', { name: /^Options for/ }).click();
  await page.getByRole('menuitem', { name: 'Remove from this sheet' }).click();
  await expect(chart(page)).toHaveCount(0);
  await expect.poll(() => place(engine)).toBeNull();
  await page.keyboard.press('Control+z');
  await expect(chart(page)).toBeVisible();
  await expect.poll(() => place(engine)).toEqual(was);
});

test('its values read as a table, and with the keyboard', async ({ page, engine }) => {
  await show(page, engine);
  await chart(page).focus();
  await page.keyboard.press('Enter');
  await page.keyboard.press('ArrowRight');
  await expect(chart(page).locator('.sd-tip')).toBeVisible();
  // First the values go away, then the chart is left, then the cells have the focus again.
  await page.keyboard.press('Escape');
  await expect(chart(page).locator('.sd-tip')).toHaveCount(0);
  await page.keyboard.press('Escape');
  await expect(chart(page)).toBeFocused();
  await page.keyboard.press('Escape');
  await expect(page.locator('.sg-editor .sg-input-field')).toBeFocused();

  await chart(page).hover();
  await page.getByRole('button', { name: /^Options for/ }).click();
  await page.getByRole('menuitem', { name: 'Show the values' }).click();
  await expect(chart(page).getByRole('rowheader')).toHaveCount(3);
  // The menu gives the focus back to its button once it is gone.
  await expect(page.getByRole('menu')).toHaveCount(0);
  await expect(page.getByRole('button', { name: /^Options for/ })).toBeFocused();
  await chart(page).focus();
  await page.keyboard.press('Enter');
  await expect(chart(page).getByRole('group', { name: /, values$/ })).toBeFocused();
});

test('a press on it closes an open menu, and does nothing else', async ({ page, engine }) => {
  await show(page, engine);
  await chart(page).hover();
  await page.getByRole('button', { name: /^Options for/ }).click();
  await expect(page.getByRole('menu')).toBeVisible();
  const legend = chart(page).getByRole('button', { name: 'Revenue', exact: true });
  await legend.click();
  await expect(page.getByRole('menu')).toHaveCount(0);
  await expect(legend).toHaveAttribute('aria-pressed', 'false');
  await legend.click();
  await expect(legend).toHaveAttribute('aria-pressed', 'true');
});

test('the cells have the keyboard again once a chart in use is gone', async ({ page, engine }) => {
  await show(page, engine);
  await chart(page).focus();
  await page.keyboard.press('Delete');
  await expect(chart(page)).toHaveCount(0);
  await page.keyboard.press('Control+z');
  await chart(page).click({ position: { x: 60, y: 16 } });
  await expect(chart(page)).toBeFocused();
  await page.keyboard.press('Control+y');
  await expect(chart(page)).toHaveCount(0);
  await expect(page.locator('.sg-editor .sg-input-field')).toBeFocused();

  // Someone else takes it away while its menu is open.
  await page.keyboard.press('Control+z');
  await chart(page).hover();
  await page.getByRole('button', { name: /^Options for/ }).click();
  await expect(page.getByRole('menu')).toBeVisible();
  rmSync(join(engine.root, BOOK, 'charts/revenue-and-cost.json'));
  await expect(chart(page)).toHaveCount(0);
  await expect(page.locator('.sg-editor .sg-input-field')).toBeFocused();
});

test('a chart keeps the keyboard when the part of it in use goes', async ({ page, engine }) => {
  await show(page, engine);
  const total = chart(page).getByRole('button', { name: 'Total cost', exact: true });
  await total.click();
  await expect(total).toBeFocused();
  const path = join(engine.root, BOOK, 'charts/revenue-and-cost.json');
  const spec = JSON.parse(readFileSync(path, 'utf8')) as { series: object[] };
  writeFileSync(path, JSON.stringify({ ...spec, series: spec.series.slice(0, 1) }));
  await expect(total).toHaveCount(0);
  await expect(chart(page)).toBeFocused();
});

test('a finger held on it opens its own menu, and not that of the cells', async ({
  page,
  engine,
}) => {
  await show(page, engine);
  const { x, y } = (await chart(page).boundingBox())!;
  const at = { clientX: x + 60, clientY: y + 60, pointerType: 'touch', button: 0, bubbles: true };
  await chart(page).dispatchEvent('pointerdown', at);
  await expect(page.getByRole('menu')).toHaveCount(1);
  await expect(page.getByRole('menuitem', { name: 'Delete' })).toBeVisible();
  await expect(page.getByRole('menuitem', { name: 'Paste' })).toHaveCount(0);
});

test('a legend at the side leaves the title and subtitle above the picture', async ({
  page,
  engine,
}) => {
  const path = join(engine.root, BOOK, 'charts/revenue-and-cost.json');
  const spec = JSON.parse(readFileSync(path, 'utf8')) as object;
  writeFileSync(path, JSON.stringify({ ...spec, subtitle: 'By year', legend: 'right' }));
  await show(page, engine);
  const y = async (part: string) => (await chart(page).locator(part).boundingBox())!;
  const [title, subtitle, plot, legend, source] = [
    await y('.sd-title'),
    await y('.sd-subtitle'),
    await y('.sd-plot'),
    await y('.sd-legend'),
    await y('.sd-source'),
  ];
  expect(subtitle.y).toBeGreaterThan(title.y);
  expect(plot.y).toBeGreaterThanOrEqual(subtitle.y + subtitle.height);
  expect(source.y).toBeGreaterThanOrEqual(plot.y + plot.height);
  expect(legend.x).toBeGreaterThanOrEqual(plot.x + plot.width);
  expect(title.width).toBeGreaterThan(plot.width);
  if (process.env.SHOT) await page.screenshot({ path: '/tmp/w/float-right.png' });
});

for (const colorScheme of ['light', 'dark'] as const)
  test(`a sheet with a chart passes axe in ${colorScheme}`, async ({ page, engine }) => {
    await page.emulateMedia({ colorScheme });
    await show(page, engine);
    await chart(page).focus();
    const { violations } = await new AxeBuilder({ page }).analyze();
    expect(violations).toEqual([]);
    if (process.env.SHOT) await page.screenshot({ path: `/tmp/w/float-${colorScheme}.png` });
  });

test('a right click on it opens its own menu, from its edge and the keyboard as well', async ({
  page,
  engine,
}) => {
  await show(page, engine);
  const float = page.locator('.sg-float');
  const menu = page.getByRole('menu');
  const items = menu.getByRole('menuitem');
  const own = [
    'Change the chart',
    'Show the values',
    /^Copy/,
    /^Duplicate/,
    /^Comment/,
    /^Ask AI/,
    /^Remove from this sheet/,
  ];
  await chart(page).click({ button: 'right', position: { x: 60, y: 16 } });
  await expect(items).toHaveText(own);
  await page.keyboard.press('Escape');
  await expect(menu).toHaveCount(0);
  await expect(float).toBeFocused();
  await page.keyboard.press('Shift+F10');
  await expect(items).toHaveText(own);
  await page.keyboard.press('Escape');
  const { width, height } = (await float.boundingBox())!;
  await float.click({ button: 'right', position: { x: width - 2, y: height / 2 } });
  await expect(items).toHaveText(own);
  await page.keyboard.press('Escape');
  await expect(menu).toHaveCount(0);

  const picture = float.locator('.sd-picture');
  const box = (await picture.boundingBox())!;
  await picture.click({ button: 'right', position: { x: box.width / 2, y: box.height / 2 } });
  await expect(items.first()).toHaveText('Copy these values');
  await items.last().click();
  await expect(chart(page)).toHaveCount(0);
  await page.keyboard.press('Control+z');
  await expect(chart(page)).toBeVisible();
});

test('its menu keeps out of the way of dragging, and knows the mark under a press', async ({
  page,
  engine,
}) => {
  await show(page, engine);
  const float = page.locator('.sg-float');
  const menu = page.getByRole('menu');
  await float.focus();
  // With a finger, held still after it has moved.
  const { x, y } = (await float.boundingBox())!;
  const client = await page.context().newCDPSession(page);
  const touch = (type: 'touchStart' | 'touchMove' | 'touchEnd', by = 0) =>
    client.send('Input.dispatchTouchEvent', {
      type,
      touchPoints: type === 'touchEnd' ? [] : [{ x: x + 60, y: y + 16 + by }],
    });
  await touch('touchStart');
  for (const by of [10, 30, 50]) await touch('touchMove', by);
  await page.waitForTimeout(900);
  await expect(menu).toHaveCount(0);
  await touch('touchEnd');
  await page.keyboard.press('Control+z');
  // One that only wobbles still asks for the menu, and moves nothing.
  const before = await place(engine);
  await expect(float).toBeFocused();
  await touch('touchStart');
  await touch('touchMove', 5);
  await expect(menu).toBeVisible();
  await touch('touchEnd');
  await page.keyboard.press('Escape');
  await expect(menu).toHaveCount(0);
  expect(await place(engine)).toEqual(before);

  // The picture has the focus already, and the mark under the press still counts.
  const picture = float.locator('.sd-picture');
  await picture.focus();
  const box = (await picture.boundingBox())!;
  await picture.click({ button: 'right', position: { x: box.width / 2, y: box.height / 2 } });
  await expect(menu.getByRole('menuitem').first()).toHaveText('Copy these values');
  await page.keyboard.press('Escape');
  await expect(menu).toHaveCount(0);

  // Words that are selected in it do not count for all of it.
  await float.focus();
  await page.keyboard.press('Shift+F10');
  await menu.getByRole('menuitem', { name: 'Show the values' }).click();
  await float.locator('tbody th').first().selectText();
  await float.focus();
  await page.keyboard.press('Shift+F10');
  await expect(menu).toBeVisible();
});

test('a chart is changed in a panel, each choice at once', async ({ page, engine }) => {
  await show(page, engine);
  const file = () =>
    JSON.parse(readFileSync(join(engine.root, BOOK, 'charts/revenue-and-cost.json'), 'utf8')) as {
      title?: string;
      type: string;
      series: { color?: string; labels?: boolean }[];
    };
  const before = file();
  await chart(page).getByRole('heading').dblclick();
  const panel = page.getByRole('region', { name: 'Chart', exact: true });
  const title = panel.getByRole('textbox', { name: 'Title', exact: true });
  await expect(title).toBeFocused();
  await title.fill('Money in and out');
  await page.keyboard.press('Enter');
  await expect(chart(page).getByRole('heading')).toHaveText('Money in and out');
  await panel.getByRole('radio', { name: 'Column' }).check();
  await panel.getByRole('combobox', { name: 'Columns' }).selectOption('Stacked');
  await expect.poll(() => file().type).toBe('column-stacked');
  // Bars stay stacked.
  await panel.getByRole('radio', { name: 'Bar', exact: true }).check();
  await expect.poll(() => file().type).toBe('bar-stacked');
  await panel.getByRole('checkbox', { name: 'Show the values' }).check();
  const color = panel.getByRole('button', { name: /^Color of .*: Automatic$/ }).first();
  await color.click();
  // A press on a color closes the list.
  await page.getByRole('radio', { name: 'Medium purple' }).click();
  await expect.poll(() => file().series[0]!.color).toBe('#9a7bd8');
  expect(file().series.every((one) => one.labels)).toBe(true);
  expect((await new AxeBuilder({ page }).include('.sc-rules').analyze()).violations).toEqual([]);
  // What cannot be done says why, and leaves the chart as it is.
  await panel.getByRole('radio', { name: 'Scatter' }).check();
  await page.keyboard.press('Escape');
  await expect(panel).toBeHidden();
  for (let i = 0; i < 7; i++) {
    const undo = page.getByRole('button', { name: 'Undo', exact: true });
    if (await undo.isEnabled()) await undo.click();
  }
  await expect.poll(file).toEqual(before);
});

test('a person asks AI about a chart, and it is on the cells it draws', async ({
  page,
  engine,
}) => {
  await show(page, engine);
  await chart(page).click({ button: 'right', position: { x: 40, y: 12 } });
  await page.getByRole('menuitem', { name: 'Ask AI' }).click();
  const panel = page.getByRole('complementary', { name: 'Suggestions and comments' });
  const field = panel.getByRole('textbox', { name: /^Ask AI about The chart “Revenue/ });
  await expect(field).toBeFocused();
  await page.keyboard.type('When does it pay off?');
  await page.keyboard.press('Control+Enter');
  const thread = panel.getByRole('article', { name: /^Comment on Plan!/ });
  await expect(thread).toContainText(/About the chart “Revenue.*”: When does it pay off\?/);
});

test('a chart is copied, cut, pasted and duplicated, also to another sheet', async ({
  page,
  context,
  engine,
}) => {
  await context.grantPermissions(['clipboard-read', 'clipboard-write']);
  await show(page, engine);
  const charts = page.locator('[data-float]');
  await chart(page).focus();
  await page.keyboard.press('Control+d');
  await expect(charts).toHaveCount(2);
  // The copy has the keyboard, so it is what Delete removes.
  await expect(charts.nth(1)).toBeFocused();
  await page.keyboard.press('Delete');
  await expect(charts).toHaveCount(1);

  await chart(page).focus();
  await page.keyboard.press('Control+x');
  await expect(charts).toHaveCount(0);
  await page.getByRole('tab', { name: 'Stations' }).click();
  const to = page.getByRole('textbox', { name: 'Go to a cell, range or name' });
  await to.fill('F3');
  await to.press('Enter');
  await page.keyboard.press('Control+v');
  await expect(charts).toHaveCount(1);
  await expect(charts.first()).toBeFocused();
  await expect(charts.getByRole('heading')).toHaveText(/^Revenue passes/);
  await expect(charts).toHaveAccessibleName(/at F3/);

  await page.getByRole('button', { name: /^Options for/ }).click();
  await page.getByRole('menuitem', { name: 'Duplicate' }).click();
  await expect(charts).toHaveCount(2);
});

test('the panel turns a chart around, and sets its axes, its legend and its cells', async ({
  page,
  engine,
}) => {
  await show(page, engine);
  await chart(page).dblclick({ position: { x: 60, y: 16 } });
  const panel = page.getByRole('region', { name: 'Chart' });
  const file = () =>
    JSON.parse(readFileSync(join(engine.root, BOOK, 'charts/revenue-and-cost.json'), 'utf8')) as {
      series: object[];
      legend?: string;
      categories: string;
      axes: { category?: object; value: object };
    };
  const set = async (label: string, text: string) => {
    await panel.getByLabel(label, { exact: true }).fill(text);
    await panel.getByLabel(label, { exact: true }).press('Enter');
  };
  // It draws two rows with others between them.
  await panel.getByRole('button', { name: 'Switch rows and columns' }).click();
  await expect(page.getByText('do not lie side by side')).toBeVisible();
  await set('Cells', 'A1:D3');
  await panel.getByRole('button', { name: 'Switch rows and columns' }).click();
  await expect.poll(() => file().series.length).toBe(3);
  await panel.getByRole('button', { name: 'Switch rows and columns' }).click();
  await expect.poll(() => file().categories).toBe('Plan!B1:D1');
  await set('Title of the horizontal axis', 'Year');
  await set('Highest value', '3,000,000');
  await expect.poll(() => file().axes).toEqual({ category: { title: 'Year' }, value: { title: 'US dollars', format: 'currency0', max: 3000000 } }); // prettier-ignore
  await expect(chart(page).locator('.sd-svg')).toContainText('Year');
  await set('Lowest value', 'low');
  await expect(page.getByText('An axis starts and ends at a number')).toBeVisible();
  await panel.getByRole('combobox', { name: 'Legend' }).click();
  await page.getByRole('option', { name: 'Below' }).click();
  await expect.poll(() => file().legend).toBe('bottom');
  await set('Cells', 'A1:C5');
  await expect.poll(() => file().categories).toBe('Plan!A2:A5');
  await panel.getByRole('radio', { name: 'Pie' }).check();
  await panel.getByRole('button', { name: /^Color of/ }).nth(1).click(); // prettier-ignore
  await page.getByRole('radio', { name: 'Medium purple' }).click();
  await expect.poll(() => JSON.stringify(file().series[0])).toContain('"slices":{"2":"#9a7bd8"}');
});
