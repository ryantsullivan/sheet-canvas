import { AxeBuilder } from '@axe-core/playwright';
import { expect, test as base, type Page } from '@playwright/test';
import { Engine } from './engine';
import { claudeMenu } from './menus';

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

const show = async (page: Page, engine: Engine, hash = '') => {
  const book = await engine.tool<{ canvas: string; version: string }>('open_workbook', {
    path: BOOK,
  });
  await page.goto(book.canvas + hash);
  await page.locator('.sc-dashboard .sd-svg svg').first().waitFor();
  return book;
};
const tile = (page: Page, name: string) => page.getByRole('region', { name, exact: true });
const revenue = (page: Page) => tile(page, 'Revenue').locator('.sd-value');
const option = async (page: Page, name: string, item: string) => {
  await tile(page, name).hover();
  await page.getByRole('button', { name: `Options for ${name}`, exact: true }).click();
  await page.getByRole('menuitem', { name: item }).click();
};
const read = async (engine: Engine, range: string) =>
  (await engine.tool<{ cells: string[] }>('read_range', { path: BOOK, range })).cells.join('\n');

test('a filter set in the page is there for AI, and one that AI sets shows', async ({
  page,
  engine,
}) => {
  await show(page, engine);
  await expect(page.getByRole('grid')).toHaveCount(0);
  await expect(revenue(page)).toHaveText('$317,815');
  await page.getByRole('button', { name: 'Region All' }).click();
  await page.getByRole('menuitemradio', { name: 'Islands' }).click();
  await expect(revenue(page)).toHaveText('$136,610');
  await expect.poll(() => read(engine, 'Dashboard!B1')).toContain('Islands');
  await page.keyboard.press('Control+z');
  await expect(revenue(page)).toHaveText('$317,815');
  await expect.poll(() => read(engine, 'Dashboard!B1')).toContain('All');

  const { version } = await engine.tool<{ version: string }>('read_range', {
    path: BOOK,
    range: 'Dashboard!B1',
  });
  await engine.tool('set_filter', {
    path: BOOK,
    version,
    sheet: 'Dashboard',
    values: [{ filter: 'Region', value: 'River' }],
  });
  await expect(revenue(page)).toHaveText('$46,820');
});

test('what a slider is moved to is there for AI, who can set and reset it', async ({ page }) => {
  const path = 'lake-hire.sheet';
  const engine = await Engine.start(`examples/${path}`);
  try {
    const { canvas } = await engine.tool<{ canvas: string }>('open_workbook', { path });
    await page.goto(canvas);
    const price = page.getByRole('slider', { name: 'Price for a day' });
    const cell = async () => {
      const answer = await engine.tool<{ cells: string[]; version: string }>('read_range', {
        path,
        range: 'Plan!B2',
      });
      return { said: answer.cells.join(), version: answer.version };
    };
    await price.focus();
    await page.keyboard.press('ArrowRight');
    await page.keyboard.press('ArrowRight');
    await expect(tile(page, 'Profit').locator('.sd-value')).toHaveText('$11,827');
    await expect.poll(async () => (await cell()).said).toContain('47');

    const set = async (values: object[]) => {
      const { version } = await cell();
      return engine.tool('set_filter', { path, version, sheet: 'Plan', values });
    };
    await set([{ filter: 'Price for a day', value: 60 }]);
    await expect(price).toHaveAttribute('aria-valuetext', '$60');
    await expect(set([{ filter: 'Price for a day', value: 600 }])).rejects.toThrow('90');
    await set([{ filter: 'Price for a day', value: null }]);
    await expect(price).toHaveAttribute('aria-valuetext', '$45');
    await expect(page.getByRole('button', { name: 'Reset' })).toBeDisabled();
  } finally {
    await engine.stop();
  }
});

test('a control says itself what the workbook refuses, and a slider reaches its end', async ({
  page,
}) => {
  const path = 'lake-hire.sheet';
  const engine = await Engine.start(`examples/${path}`);
  try {
    const { canvas, version } = await engine.tool<{ canvas: string; version: string }>(
      'open_workbook',
      { path },
    );
    await engine.tool('add_dashboard', {
      path,
      version,
      mode: 'direct',
      sheet: 'Plan',
      controls: [
        { cell: 'Plan!B2', control: 'slider', label: 'Price', min: 20, max: 90, step: 15 },
        { cell: 'Plan!B3', control: 'number', label: 'Boats', min: 1, max: 80 },
      ],
    });
    await page.goto(canvas);
    const boats = page.getByRole('spinbutton', { name: 'Boats' });
    await boats.fill('500');
    await boats.press('Enter');
    const side = page.getByRole('complementary', { name: 'Assumptions' });
    await expect(side.getByRole('alert')).toContainText('80');
    await expect(boats).toHaveValue('500');
    await expect(page.locator('.sc-refused')).toHaveText('');
    await boats.press('Escape');

    const price = page.getByRole('slider', { name: 'Price' });
    const says = (text: string) => expect(price).toHaveAttribute('aria-valuetext', text);
    await price.focus();
    await page.keyboard.press('ArrowRight');
    await says('$50');
    await page.keyboard.press('End');
    await says('$90');
    await page.keyboard.press('ArrowLeft');
    await says('$80');
    await page.keyboard.press('Home');
    await says('$20');
    const { x, y, width, height } = (await price.boundingBox())!;
    await page.mouse.move(x + 8, y + height / 2);
    await page.mouse.down();
    await page.mouse.move(x + width, y + height / 2, { steps: 6 });
    await page.mouse.up();
    await says('$90');
  } finally {
    await engine.stop();
  }
});

test('every tile leads to its cells, and an edit there shows on the dashboard', async ({
  page,
  engine,
}) => {
  await show(page, engine);
  await option(page, 'Revenue', 'Show its cells');
  await page.getByRole('grid', { name: 'Dashboard' }).waitFor();
  const box = page.getByRole('textbox', { name: 'Go to a cell, range or name' });
  await expect(box).toHaveValue('Revenue');
  await expect(page.locator('.sc-sheet :focus')).toHaveCount(1);
  await box.fill('B1');
  await box.press('Enter');
  await expect(page.locator('.sc-sheet :focus')).toHaveCount(1);
  await page.keyboard.type('Harbour');
  await page.keyboard.press('Enter');
  await page.getByRole('button', { name: 'Show dashboard' }).click();
  await expect(revenue(page)).toHaveText('$134,385');

  // The sheet that a table shows is another one.
  await option(page, 'Every region, month by month', 'Show its cells');
  await page.getByRole('grid', { name: 'Trips' }).waitFor();
  await page.getByRole('tab', { name: 'Dashboard' }).click();
  await expect(revenue(page)).toHaveText('$134,385');
});

test('a link opens the dashboard at its tile', async ({ page, engine, context }) => {
  await context.grantPermissions(['clipboard-read', 'clipboard-write']);
  await show(page, engine);
  await option(page, 'Margin', 'Copy link to this');
  await expect(page.getByText('The link is copied.')).toBeVisible();
  const link = await page.evaluate(() => navigator.clipboard.readText());
  await page.getByRole('tab', { name: 'Trips' }).click();
  await page.getByRole('grid', { name: 'Trips' }).waitFor();
  const other = await context.newPage();
  await other.goto(link);
  await expect(tile(other, 'Margin')).toBeFocused();
  // Only once: after that the person goes where they like.
  await other.getByRole('button', { name: 'Show cells' }).click();
  await other.getByRole('button', { name: 'Show dashboard' }).click();
  await tile(other, 'Margin').waitFor();
  await expect(tile(other, 'Margin')).not.toBeFocused();
  const { hash } = new URL(link);
  await other.evaluate((hash) => (location.hash = hash), hash);
  await expect(tile(other, 'Margin')).toBeFocused();
  await other.evaluate(() => (document.activeElement as HTMLElement).blur());
  await other.evaluate((hash) => (location.hash = hash), hash);
  await expect(tile(other, 'Margin')).toBeFocused();
  await other.evaluate((hash) => (location.hash = hash), hash.replace('margin', 'trips'));
  await expect(tile(other, 'Trips')).toBeFocused();
  await other.evaluate((hash) => (location.hash = hash), hash.replace('margin', 'gone'));
  await expect(other.getByText('The tile that the link opens is gone.')).toBeVisible();
  await other.evaluate((hash) => (location.hash = hash), '#sheet=gone&tile=margin');
  await expect(other.getByText('The sheet that the link opens is gone.')).toBeVisible();
});

test('a dashboard made of a sheet waits for what is typed there', async ({ page, engine }) => {
  const { version } = await show(page, engine);
  await page.getByRole('tab', { name: 'Trips' }).click();
  await page.getByRole('grid', { name: 'Trips' }).waitFor();
  const box = page.getByRole('textbox', { name: 'Go to a cell, range or name' });
  await box.fill('H1');
  await box.press('Enter');
  await expect(page.locator('.sc-sheet :focus')).toHaveCount(1);
  await page.keyboard.type('Half');
  await engine.tool('add_dashboard', {
    path: BOOK,
    version,
    sheet: 'Trips',
    tiles: [{ id: 'first', type: 'kpi', title: 'First', value: 'Trips!C2' }],
    mode: 'direct',
  });
  await page.getByRole('button', { name: 'Show dashboard' }).waitFor();
  await page.keyboard.type(' typed');
  await page.keyboard.press('Enter');
  await expect.poll(() => read(engine, 'Trips!H1')).toContain('Half typed');
  await page.getByRole('button', { name: 'Show dashboard' }).click();
  await expect(tile(page, 'First')).toBeVisible();
});

test('it says that the cells of a tile are on a hidden sheet', async ({ page, engine }) => {
  await show(page, engine);
  await page.getByRole('tab', { name: 'Trips' }).click();
  await page.getByRole('button', { name: 'Sheet options' }).click();
  await page.getByRole('menuitem', { name: /^Hide/ }).click();
  await option(page, 'Every region, month by month', 'Show its cells');
  await expect(page.getByText('Those cells are on a sheet that is hidden')).toBeVisible();
});

test('a dashboard that AI makes appears, tile by tile', async ({ page, engine }) => {
  const { version } = await show(page, engine);
  const made = await engine.tool<{ version: string }>('add_dashboard', {
    path: BOOK,
    version,
    sheet: 'Review',
    tiles: [{ id: 'total', type: 'kpi', title: 'All trips', value: 'Review!B1' }],
  });
  await page.getByRole('tab', { name: 'Review' }).click();
  await expect(tile(page, 'All trips')).toBeVisible();
  await engine.tool('write_range', {
    path: BOOK,
    version: made.version,
    blocks: [{ at: 'Review!B1', values: '=SUM(Trips[Trips])' }],
  });
  await expect(tile(page, 'All trips').locator('.sd-value')).toHaveText('4727');
});

test('it prints whole, without the page around it', async ({ page, engine }) => {
  await show(page, engine);
  await page.emulateMedia({ media: 'print' });
  await expect(page.getByRole('tablist')).toBeHidden();
  await expect(page.locator('.sc-dashboard')).toBeVisible();
  const cut = await page
    .locator('.sc-dashboard')
    .evaluate((el) => el.scrollHeight - el.clientHeight);
  expect(cut).toBeLessThanOrEqual(1);
});

for (const theme of ['light', 'dark'] as const) {
  test(`passes axe in ${theme}`, async ({ page, engine }) => {
    await page.emulateMedia({ colorScheme: theme });
    await show(page, engine);
    const { violations } = await new AxeBuilder({ page }).analyze();
    expect(violations.map((v) => [v.id, v.nodes[0]?.html])).toEqual([]);
  });
}

test('AI hears which tile the person is in', async ({ page, engine }) => {
  await show(page, engine);
  const at = () =>
    engine.tool<{ dashboard?: string; tile?: { title: string } | null; range?: string }>(
      'get_selection',
      {},
    );
  await expect.poll(at).toMatchObject({
    sheet: 'Dashboard',
    dashboard: 'Kayak trips 2026',
    tile: null,
  });
  await tile(page, 'Margin').click({ position: { x: 5, y: 5 } });
  await expect.poll(async () => (await at()).tile?.title).toBe('Margin');
  expect((await at()).range).toMatch(/^Dashboard!/);
  await page.locator('.sc-dashboard').focus();
  await expect.poll(async () => (await at()).tile).toBeNull();
  await tile(page, 'Margin').click({ position: { x: 5, y: 5 } });
  await expect.poll(async () => (await at()).tile?.title).toBe('Margin');
  await page.getByRole('button', { name: 'Show cells' }).click();
  await expect.poll(async () => (await at()).tile).toBeUndefined();
  await page.getByRole('button', { name: 'Show dashboard' }).click();
  await expect.poll(async () => (await at()).tile).toBeNull();
});

test('a person asks AI about the dashboard, and about one of its tiles', async ({
  page,
  engine,
}) => {
  await show(page, engine);
  const panel = page.getByRole('complementary', { name: 'Suggestions and comments' });
  await claudeMenu(page).click();
  await page.getByRole('menuitem', { name: 'Ask AI' }).click();
  await expect(panel.getByRole('textbox', { name: /^Ask AI about/ })).toBeFocused();
  await page.keyboard.type('What stands out?');
  await page.keyboard.press('Control+Enter');
  await expect(panel).toContainText('About the dashboard Dashboard: What stands out?');
  await option(page, 'Revenue', 'Ask AI');
  await expect(panel.getByRole('textbox', { name: /“Revenue” on the dashboard/ })).toBeFocused();
  await page.keyboard.type('Why so low?');
  await page.keyboard.press('Control+Enter');
  await expect(panel).toContainText('About “Revenue” on the dashboard Dashboard: Why so low?');
});
