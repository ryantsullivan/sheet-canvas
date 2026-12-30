import { AxeBuilder } from '@axe-core/playwright';
import { expect, test as base, type FrameLocator } from '@playwright/test';
import { engineFor, showIn } from './app';
import type { Engine } from './engine';

const BOOK = 'harbour-kayaks.sheet';

const test = base.extend<{ engine: Engine }>({
  // Playwright wants the braces, even around nothing.
  // eslint-disable-next-line no-empty-pattern
  engine: async ({}, run) => {
    const engine = await engineFor(`examples/${BOOK}`);
    await run(engine);
    await engine.stop();
  },
});

const open = { path: BOOK };
const revenue = (view: FrameLocator) =>
  view.getByRole('region', { name: 'Revenue', exact: true }).locator('.sd-value');
const height = (view: FrameLocator) =>
  view.locator('main').evaluate((main) => main.getBoundingClientRect().height);

test('a dashboard follows the workbook, and its filters reach AI', async ({ page, engine }) => {
  const { view, problems } = await showIn(page, engine, 'show_workbook', open);
  await expect(revenue(view)).toHaveText('$317,815');
  await expect(view.locator('.sd-svg svg').first()).toBeVisible();
  await expect(view.locator('.sd-spark svg').first()).toBeVisible();

  await view.getByRole('button', { name: 'Region All' }).click();
  await view.getByRole('menuitemradio', { name: 'Islands' }).click();
  await expect(revenue(view)).toHaveText('$136,610');
  const read = await engine.tool<{ version: string; cells: string[]; changedByOthers: string[] }>(
    'read_range',
    { path: BOOK, range: 'Dashboard!B1' },
  );
  expect(read.cells.join()).toContain('Islands');
  expect(read.changedByOthers).toEqual(['Dashboard!B1']);

  await engine.tool('set_filter', {
    path: BOOK,
    version: read.version,
    sheet: 'Dashboard',
    values: [{ filter: 'Region', value: 'River' }],
  });
  await expect(revenue(view)).toHaveText('$46,820');
  // An app this strict gives it no fonts of its own, and the page asks for nothing else.
  expect(problems.filter((problem) => !problem.startsWith("Loading the font 'data:"))).toEqual([]);
});

test('it stays small in the conversation, and the full screen has the rest', async ({
  page,
  engine,
}) => {
  const { view, asked, heights } = await showIn(page, engine, 'show_workbook', open);
  await view.getByRole('button', { name: 'Show the rest' }).waitFor();
  // Also while it opens, or the conversation would jump.
  expect(Math.max(...heights)).toBeLessThan(800);
  expect(await height(view)).toBeLessThan(720);
  await expect(view.getByRole('tablist')).toHaveCount(0);
  // The menu of a tile has nothing that a frame cannot do.
  await view.getByRole('button', { name: 'Options for Revenue', exact: true }).click();
  await expect(view.getByRole('menuitem')).toHaveText(['Explain this']);
  await view.getByRole('menuitem', { name: 'Explain this' }).click();
  await expect.poll(() => asked.at(-1)).toMatchObject({ method: 'ui/message' });
  expect(JSON.stringify(asked.at(-1))).toContain(`Dashboard`);

  await view.getByRole('button', { name: 'Show the rest' }).click();
  await expect(view.getByRole('button', { name: 'Show the rest' })).toHaveCount(0);
  expect(await height(view)).toBe(800);
  await view.getByRole('tab', { name: 'Trips' }).click();
  await view.getByRole('grid', { name: 'Trips' }).waitFor();
  await expect(view.getByRole('gridcell', { name: 'Harbour' }).first()).toBeAttached();
  const box = view.getByRole('textbox', { name: 'Go to a cell, range or name' });
  await box.fill('D2');
  await box.press('Enter');
  await expect(view.getByRole('textbox', { name: 'Contents of D2' })).toHaveValue('4650');
  // Nothing can be typed here.
  await page.keyboard.type('12');
  await expect(view.getByRole('textbox', { name: 'Contents of D2' })).toHaveValue('4650');
  await view.getByRole('button', { name: 'Open in canvas' }).click();
  await expect.poll(() => asked.at(-1)?.method).toBe('ui/open-link');
  expect(asked.at(-1)!.params.url).toMatch(/^http:\/\/127\.0\.0\.1:.*sheet=harbour-kayaks\.sheet/);
});

test('what is out of sight is fetched before it is copied or jumped over', async ({
  page,
  engine,
}) => {
  const values = Array.from({ length: 900 }, (_, i) => [i + 1, `Row ${i + 1}`]);
  const { version } = await engine.tool<{ version: string }>('read_workbook', { path: BOOK });
  await engine.tool('write_range', {
    path: BOOK,
    version,
    new_sheets: ['Long'],
    blocks: [{ at: 'Long!A1', values }],
  });
  const { view } = await showIn(page, engine, 'show_workbook', { ...open, range: 'Long!A1' });
  await view.getByRole('button', { name: 'Full screen' }).click();
  const box = view.getByRole('textbox', { name: 'Go to a cell, range or name' });
  await expect(box).toHaveValue('A1');
  await expect(view.getByRole('gridcell', { name: 'Row 3', exact: true })).toBeAttached();
  await view.locator('.sg-scroller').click({ position: { x: 80, y: 60 } });
  await page.keyboard.press('Control+ArrowDown');
  await expect(box).toHaveValue('A900');

  const copied = () =>
    view.locator('main').evaluate(() => {
      const data = new DataTransfer();
      const event = new ClipboardEvent('copy', { clipboardData: data, bubbles: true, cancelable: true }); // prettier-ignore
      document.activeElement!.dispatchEvent(event);
      return data.getData('text/plain').split('\n');
    });
  await page.keyboard.press('Control+a');
  await expect.poll(async () => (await copied()).length).toBe(900);
  expect((await copied())[449]).toBe('450\tRow 450');

  // Far more than it fetches at once. From below them, down is the end of the sheet and up is the last.
  const now = await engine.tool<{ version: string }>('read_workbook', { path: BOOK });
  await engine.tool('write_range', {
    path: BOOK,
    version: now.version,
    blocks: [{ at: 'Long!A30000', values: [['last']] }],
  });
  await box.fill('A30010');
  await box.press('Enter');
  await expect(box).toHaveValue('A30010');
  await expect(view.getByRole('gridcell', { name: 'last', exact: true })).toBeAttached();
  await page.keyboard.press('Control+ArrowDown');
  await expect(box).toHaveValue('A1048576');
  await page.keyboard.press('Control+ArrowUp');
  await expect(box).toHaveValue('A30000');
});

test('without a full screen it grows where it is', async ({ page, engine }) => {
  const { view } = await showIn(page, engine, 'show_workbook', open, {
    context: { availableDisplayModes: ['inline'] },
    capabilities: { serverTools: {} },
  });
  const all = view.getByRole('button', { name: 'Show the rest' });
  await all.waitFor();
  await expect(view.getByRole('button', { name: 'Full screen' })).toHaveCount(0);
  await expect(view.getByRole('button', { name: 'Open in canvas' })).toHaveCount(0);
  await expect(view.getByRole('button', { name: 'Explain this' })).toHaveCount(0);
  await expect(view.getByRole('tab')).toHaveText(['Dashboard', 'Trips']);
  // The keyboard reaches what is cut off, and then it shows.
  await view.getByRole('group', { name: 'Every region, month by month, rows' }).focus();
  await expect(all).toHaveCount(0);
  expect(await height(view)).toBeGreaterThan(1000);
});

test('it goes to the range that AI names', async ({ page, engine }) => {
  const { view } = await showIn(page, engine, 'show_workbook', { ...open, range: 'Trips!A30:F34' });
  await view.getByRole('grid', { name: 'Trips' }).waitFor();
  await expect(view.getByRole('gridcell', { selected: true })).toHaveCount(30);
  // The rows a screen reader finds are those that are in sight.
  for (const row of [30, 34])
    await expect(view.getByRole('rowheader', { name: String(row), exact: true })).toBeAttached();
  expect(await height(view)).toBeLessThan(400);
  // The wheel belongs to the conversation here.
  await expect(view.locator('.sg-scroller')).toHaveCSS('overflow-y', 'hidden');
});

test('it says when the workbook does not answer, and keeps what it has', async ({
  page,
  engine,
}) => {
  const { view } = await showIn(page, engine, 'show_workbook', open);
  await expect(revenue(view)).toHaveText('$317,815');
  engine.crash();
  await expect(view.getByText('The workbook does not answer. What you see may')).toBeVisible();
  await expect(revenue(view)).toHaveText('$317,815');
});

test('it says why it has nothing to show', async ({ page, engine }) => {
  const missing = await showIn(page, engine, 'show_workbook', { path: 'gone.sheet' });
  await expect(missing.view.getByText('This is not a workbook that can be opened')).toBeVisible();
});

test('it says when the app passes nothing on', async ({ page, engine }) => {
  const { view } = await showIn(page, engine, 'show_workbook', open, { capabilities: {} });
  await expect(view.getByText('This app cannot show a workbook here.')).toBeVisible();
});

test('it takes the theme of the app, also a new one', async ({ page, engine }) => {
  const { view, tell } = await showIn(page, engine, 'show_workbook', open, {
    context: { theme: 'dark' },
  });
  await expect(revenue(view)).toBeVisible();
  const color = () => view.locator('main').evaluate((main) => getComputedStyle(main).color);
  const dark = await color();
  await tell({ theme: 'light' });
  await expect.poll(color).not.toBe(dark);
});

for (const theme of ['light', 'dark'] as const) {
  test(`passes axe in ${theme}`, async ({ page, engine }) => {
    const { view } = await showIn(page, engine, 'show_workbook', open, { context: { theme } });
    const check = async (at: string) => {
      const { violations } = await new AxeBuilder({ page }).analyze();
      expect(violations.map((v) => [at, v.id, v.nodes[0]?.html])).toEqual([]);
    };
    await view.locator('.sd-svg svg').first().waitFor();
    await check('in the conversation');
    await view.getByRole('button', { name: 'Full screen' }).click();
    await view.getByRole('tab', { name: 'Trips' }).click();
    await view.getByRole('gridcell', { name: 'Harbour' }).first().waitFor({ state: 'attached' });
    await check('on the full screen');
  });
}
