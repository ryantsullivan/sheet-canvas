import { readFile } from 'node:fs/promises';
import { AxeBuilder } from '@axe-core/playwright';
import { expect, test, type Locator, type Page } from '@playwright/test';

const LIST = 'Every region, month by month';

const open = async (page: Page, query = '') => {
  await page.goto(`/?${query}`);
  await page.locator('.sd-tile').first().waitFor();
};
const tile = (page: Page, name: string) => page.getByRole('region', { name, exact: true });
const value = (page: Page, name: string) => tile(page, name).locator('.sd-value');
const chart = (page: Page, name: string) => page.getByRole('group', { name, exact: true });
const control = (page: Page, name: string) =>
  page.getByRole('group', { name: 'Filters' }).getByRole('button', { name });
const rows = (page: Page) => tile(page, LIST).locator('tbody tr');
const option = async (page: Page, name: string, item: string) => {
  await tile(page, name).hover();
  const button = page.getByRole('button', { name: `Options for ${name}`, exact: true });
  await button.click();
  await page.getByRole('menuitem', { name: item }).click();
  await expect(page.getByRole('menu')).toHaveCount(0);
  // The menu gives the focus back a moment after it is gone, and would take it from what comes next.
  await expect(button).toBeFocused();
};
const choose = async (page: Page, option: string) => {
  await control(page, 'Region').click();
  await page.getByRole('menuitemradio', { name: option, exact: true }).click();
  await expect(page.getByRole('menu')).toHaveCount(0);
};

test('a filter reaches every tile, and can be cleared', async ({ page }) => {
  await open(page);
  await expect(value(page, 'Revenue')).toHaveText('$317,815');
  await expect(tile(page, 'Revenue').locator('.sd-compare')).toContainText('+3.8% against budget');
  const picture = () => tile(page, 'Revenue by month').locator('.sd-svg').innerHTML();
  const before = await picture();
  await choose(page, 'Islands');
  await expect(value(page, 'Revenue')).toHaveText('$136,610');
  await expect(page.locator('.sd-takeaway')).toContainText('$136,610');
  expect(await picture()).not.toBe(before);
  for (const row of await rows(page).all()) await expect(row).toContainText('Islands');
  await page.getByRole('button', { name: 'Clear filter' }).click();
  await expect(value(page, 'Revenue')).toHaveText('$317,815');
});

test('a period is set by days, and the wrong way round is refused', async ({ page }) => {
  await open(page);
  await control(page, 'Period').click();
  await page.getByLabel('From').fill('2026-07-01');
  await page.getByLabel('To', { exact: true }).fill('2026-06-30');
  await expect(page.getByText('The first day is after the last.')).toBeVisible();
  await expect(page.getByRole('button', { name: 'Apply' })).toBeDisabled();
  await page.getByLabel('To', { exact: true }).fill('2026-07-31');
  await page.getByRole('button', { name: 'Apply' }).click();
  await expect(rows(page)).toHaveCount(3);
  // The click that closes the panel does nothing else.
  await control(page, 'Period').click();
  await chart(page, 'Revenue and cost by region').click();
  await expect(page.getByLabel('From')).toHaveCount(0);
  await expect(control(page, 'Region')).toContainText('All');
  // An end left empty stays open.
  await control(page, 'Period').click();
  await page.getByLabel('To', { exact: true }).fill('');
  await page.getByRole('button', { name: 'Apply' }).click();
  await expect(control(page, 'Period')).toContainText('From ');
  await expect(rows(page)).toHaveCount(10);
  await control(page, 'Period').click();
  await page.getByRole('button', { name: 'All dates' }).click();
  await expect(rows(page)).toHaveCount(10);
  // Open at both ends, and not only around the days there are now.
  await expect(control(page, 'Period')).toContainText('All dates');
  await expect(page.getByRole('button', { name: 'Clear filter' })).toHaveCount(0);
});

test('a click on a mark or a cell filters the dashboard, and again shows all', async ({ page }) => {
  await open(page);
  const regions = chart(page, 'Revenue and cost by region');
  const { width, height } = (await regions.boundingBox())!;
  const islands = { position: { x: width / 2, y: height / 2 } };
  await regions.hover(islands);
  await expect(regions.locator('.sd-tip')).toContainText('Click to show only Islands');
  await regions.click(islands);
  await expect(value(page, 'Revenue')).toHaveText('$136,610');
  await regions.click(islands);
  await expect(value(page, 'Revenue')).toHaveText('$317,815');
  await rows(page).getByRole('button', { name: 'Harbour' }).first().click();
  await expect(value(page, 'Revenue')).toHaveText('$134,385');
});

test.describe('by touch', () => {
  test.use({ hasTouch: true });
  test('the first tap on a mark shows its values, and the second filters', async ({ page }) => {
    await open(page);
    const regions = chart(page, 'Revenue and cost by region');
    const { width, height } = (await regions.boundingBox())!;
    const islands = { position: { x: width / 2, y: height / 2 } };
    await regions.tap(islands);
    await expect(regions.locator('.sd-tip')).toContainText('$136,610');
    await expect(value(page, 'Revenue')).toHaveText('$317,815');
    await regions.tap(islands);
    await expect(value(page, 'Revenue')).toHaveText('$136,610');
    // What the words say is what another tap does now.
    await expect(regions.locator('.sd-tip')).toContainText('Click to show every region');
  });
});

test('a chart tells its values to the pointer, the keyboard and as a table', async ({ page }) => {
  await open(page);
  const months = chart(page, 'Revenue by month');
  await months.focus();
  await page.keyboard.press('ArrowRight');
  await page.keyboard.press('ArrowRight');
  await expect(months.locator('.sd-tip')).toContainText('Feb 2026');
  await expect(months.getByRole('status')).toHaveText(/^Feb 2026, Revenue \$12,\d+, Budget \$/);
  await page.keyboard.press('End');
  await expect(months.locator('.sd-tip')).toContainText('Dec 2026');
  await page.keyboard.press('Escape');
  await expect(months.locator('.sd-tip')).toHaveCount(0);

  await option(page, 'Revenue by month', 'Show the values');
  const table = tile(page, 'Revenue by month').getByRole('table');
  await expect(table.getByRole('row')).toHaveCount(13);
  await expect(table.getByRole('row').nth(2)).toContainText('Feb 2026');
  await option(page, 'Revenue by month', 'Show the chart');
  await expect(months).toBeVisible();
});

test('the legend brings one series forward', async ({ page }) => {
  await open(page);
  const months = tile(page, 'Revenue by month');
  const budget = months.getByRole('button', { name: 'Budget' });
  await budget.click();
  await expect(budget).toHaveAttribute('aria-pressed', 'true');
  await expect(months.locator('.sd-back')).toHaveCount(1);
  await expect(months.locator('.sd-back')).toHaveAttribute('data-entry', '0');
  await budget.click();
  await page.mouse.move(0, 0);
  await expect(months.locator('.sd-back')).toHaveCount(0);
});

test('a table is ordered by its headers, shows all its rows, and goes out as CSV', async ({
  page,
}) => {
  await open(page);
  const table = tile(page, LIST);
  const revenue = table.getByRole('columnheader', { name: 'Revenue' });
  await expect(revenue).toHaveAttribute('aria-sort', 'descending');
  await table.getByRole('button', { name: 'Month', exact: true }).click();
  await expect(rows(page).first()).toContainText('Jan 2026');
  await table.getByRole('button', { name: 'Month', exact: true }).click();
  await expect(rows(page).first()).toContainText('Dec 2026');
  await table.getByRole('button', { name: 'Show all' }).click();
  await expect(rows(page)).toHaveCount(36);
  const download = page.waitForEvent('download');
  await option(page, LIST, 'Download as CSV');
  const file = await download;
  expect(file.suggestedFilename()).toBe(`${LIST}.csv`);
  const lines = (await readFile(await file.path(), 'utf8')).split('\r\n');
  expect(lines[0]).toBe('\ufeffMonth,Region,Trips,Revenue,Budget');
  expect(lines[1]).toMatch(/^2026-12-01,/);
  expect(lines).toHaveLength(38);
});

test('a tile that cannot be shown says so in its own place', async ({ page }) => {
  await open(page);
  await page.evaluate(() =>
    window.workbook.type('dashboard', [
      { row: 7, col: 2, input: '=1/0' },
      { row: 8, col: 2, input: '' },
    ]),
  );
  await expect(tile(page, 'Revenue')).toContainText('Its cell shows #DIV/0!.');
  await expect(tile(page, 'Trips')).toContainText('Its cell is empty.');
  await expect(chart(page, 'Revenue by month')).toBeVisible();
  await page.evaluate(() => window.workbook.undo());
  await expect(value(page, 'Revenue')).toHaveText('$317,815');
});

test('a link opens the dashboard at a tile', async ({ page, context }) => {
  await context.grantPermissions(['clipboard-read', 'clipboard-write']);
  await page.setViewportSize({ width: 1100, height: 500 });
  await open(page);
  await option(page, LIST, 'Copy link to this');
  await expect(page.getByText('The link is copied.')).toBeVisible();
  const link = await page.evaluate(() => navigator.clipboard.readText());
  expect(link).toMatch(/#tile=trips-list$/);
  await page.goto('about:blank');
  await page.goto(link);
  await expect(tile(page, LIST)).toBeFocused();
  await expect(tile(page, LIST)).toBeInViewport({ ratio: 0.9 });
});

test('a figure leads back to its cells', async ({ page }) => {
  await open(page);
  await option(page, 'Revenue', 'Explain this');
  await option(page, 'Revenue by month', 'Show its cells');
  await page.locator('.sd-takeaway').getByRole('button', { name: 'Explain this' }).click();
  const asked = await page.evaluate(() => window.asked);
  expect(asked).toEqual([
    'explain {"tile":"revenue","asked":{}}',
    expect.stringMatching(/^cells Dashboard!/),
    'explain {"cell":"Dashboard!B13"}',
  ]);
});

test('while it cannot be changed, it can still be read', async ({ page }) => {
  await open(page, 'readonly=1');
  await expect(control(page, 'Region')).toBeDisabled();
  await expect(rows(page).getByRole('button')).toHaveCount(0);
  await chart(page, 'Revenue and cost by region').hover();
  await expect(page.locator('.sd-tip')).toBeVisible();
  await expect(page.locator('.sd-tip')).not.toContainText('Click');
});

test('it reflows down to a phone, with nothing past the edge', async ({ page }) => {
  await open(page);
  const lefts = async () => {
    const all = page.locator('.sd-kpi');
    return new Set(await all.evaluateAll((e) => e.map((one) => one.getBoundingClientRect().x)));
  };
  for (const [width, across] of [
    [1280, 4],
    [760, 2],
    [360, 2],
  ] as const) {
    await page.setViewportSize({ width, height: 800 });
    await expect.poll(async () => (await lefts()).size).toBe(across);
    const wide = await page.evaluate(() => document.documentElement.scrollWidth);
    expect(wide).toBeLessThanOrEqual(width);
  }
});

test('on paper it is light, fits the page and has nothing to press', async ({ page }) => {
  await open(page, 'theme=dark');
  await page.evaluate(() => dispatchEvent(new Event('beforeprint')));
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'light');
  expect((await page.locator('.sd-board').boundingBox())!.width).toBe(720);
  const svg = tile(page, 'Revenue by month').locator('.sd-svg > svg');
  expect(Number(await svg.getAttribute('width'))).toBeLessThan(700);
  const list = page.locator('.sd-scroll');
  expect(await list.evaluate((el) => el.scrollHeight - el.clientHeight)).toBeLessThanOrEqual(1);
  await expect(page.getByRole('button', { name: /^Options/ })).toHaveCount(0);
  await page.evaluate(() => dispatchEvent(new Event('afterprint')));
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'dark');
});

for (const theme of ['light', 'dark']) {
  test(`passes axe in ${theme}`, async ({ page }) => {
    await open(page, `theme=${theme}`);
    const check = async () => {
      // Half faded in, words have too little contrast for a moment.
      await page.evaluate(() => Promise.all(document.getAnimations().map((a) => a.finished)));
      const { violations } = await new AxeBuilder({ page }).analyze();
      expect(violations.map((v) => [v.id, v.nodes[0]?.html])).toEqual([]);
    };
    await check();
    await choose(page, 'River');
    await option(page, 'Revenue and cost by region', 'Show the values');
    await chart(page, 'Revenue by month').focus();
    await page.keyboard.press('ArrowRight');
    // Away from the button, whose tooltip would lie over the page.
    await page.mouse.move(0, 0, { steps: 5 });
    await expect(page.getByRole('tooltip')).toHaveCount(0);
    await check();
    await control(page, 'Period').click();
    await check();
  });
}

test.describe('controls', () => {
  const side = (page: Page) => page.getByRole('complementary', { name: 'Assumptions' });
  const price = (page: Page) => side(page).getByRole('slider', { name: 'Price for a day' });
  const boats = (page: Page) => side(page).getByRole('spinbutton', { name: 'Boats' });
  const reset = (page: Page) => side(page).getByRole('button', { name: 'Reset' });
  const undo = (page: Page) =>
    page.evaluate(() => (window as unknown as { workbook: { undo(): void } }).workbook.undo());

  test('a slider sets its cell all along, as one step to take back', async ({ page }) => {
    await open(page, 'controls=1');
    await expect(value(page, 'Profit')).toHaveText('$9,190');
    await expect(reset(page)).toBeDisabled();
    const { x, y, width, height } = (await price(page).boundingBox())!;
    const at = (n: number) => x + 8 + ((width - 16) * (n - 20)) / 70;
    await page.mouse.move(at(45), y + height / 2);
    await page.mouse.down();
    await page.mouse.move(at(60), y + height / 2, { steps: 6 });
    // It follows before the hand lets go.
    await expect(side(page)).toContainText('$60');
    await expect(page.locator('.sd-takeaway')).toContainText('At $60 a day');
    await page.mouse.move(at(47), y + height / 2, { steps: 6 });
    await page.mouse.up();
    await expect(price(page)).toHaveAttribute('aria-valuetext', '$47');
    await expect(value(page, 'Profit')).toHaveText('$11,827');
    // Nothing moved away under the hand.
    expect((await price(page).boundingBox())!.y).toBe(y);
    await undo(page);
    await expect(value(page, 'Profit')).toHaveText('$9,190');
    await expect(price(page)).toHaveValue('45');

    await price(page).focus();
    await page.keyboard.press('ArrowRight');
    await page.keyboard.press('ArrowRight');
    await expect(price(page)).toHaveAttribute('aria-valuetext', '$47');
    await undo(page);
    await expect(price(page)).toHaveAttribute('aria-valuetext', '$46');
    await page.keyboard.press('End');
    await expect(price(page)).toHaveAttribute('aria-valuetext', '$90');
    await reset(page).click();
    await expect(price(page)).toHaveAttribute('aria-valuetext', '$45');
    await expect(side(page)).toBeFocused();
  });

  test('a number is stepped or typed, and one past its limits is refused', async ({ page }) => {
    await open(page, 'controls=1');
    await side(page).getByRole('button', { name: 'More: Boats' }).click();
    await expect(boats(page)).toHaveValue('25');
    await boats(page).press('ArrowDown');
    await boats(page).press('ArrowDown');
    await expect(boats(page)).toHaveValue('23');
    await boats(page).fill('500');
    await boats(page).press('Enter');
    await expect(side(page).getByRole('alert')).toContainText('80');
    await expect(boats(page)).toHaveAttribute('aria-invalid', 'true');
    await expect(page.locator('.sd-takeaway')).toContainText('23 boats');
    await boats(page).press('Escape');
    await expect(boats(page)).toHaveValue('23');
    await expect(side(page).getByRole('alert')).toHaveCount(0);
    await boats(page).fill('80');
    await boats(page).press('Enter');
    await expect(page.locator('.sd-takeaway')).toContainText('80 boats');
    await expect(side(page).getByRole('button', { name: 'More: Boats' })).toBeDisabled();
  });

  test('quick presses all count, also while the answers are on their way', async ({ page }) => {
    await open(page, 'controls=1');
    // As inside a conversation, where the workbook is a call away.
    await page.evaluate(() => {
      type Choose = (...given: unknown[]) => void;
      const book = (window as unknown as { workbook: { choose: Choose } }).workbook;
      const choose = book.choose;
      book.choose = (...given) => void setTimeout(() => choose(...given), 400);
    });
    const more = side(page).getByRole('button', { name: 'More: Boats' });
    for (let n = 0; n < 3; n++) await more.click();
    await expect(boats(page)).toHaveValue('27');
    await expect(page.locator('.sd-takeaway')).toContainText('27 boats');
  });

  test('what was refused does not stay behind when something else sets it', async ({ page }) => {
    await open(page, 'controls=1');
    await boats(page).fill('500');
    await boats(page).press('Enter');
    await price(page).focus();
    await page.keyboard.press('ArrowRight');
    // The field still holds it, so it is still said.
    await expect(boats(page)).toHaveAttribute('aria-invalid', 'true');
    await expect(side(page).getByRole('alert')).toContainText('80');
    await side(page).getByRole('button', { name: 'Bigger fleet' }).click();
    await expect(boats(page)).toHaveValue('40');
    await expect(boats(page)).toHaveAttribute('aria-invalid', 'false');
    await expect(side(page).getByRole('alert')).toHaveCount(0);
  });

  test('a preset sets its values and the rest goes back', async ({ page }) => {
    await open(page, 'controls=1');
    const guide = side(page).getByRole('switch', { name: 'A guide on every boat' });
    await guide.click();
    await expect(guide).toBeChecked();
    const season = side(page).getByRole('button', { name: /^Open: / });
    await season.click();
    await page.getByRole('menuitemradio', { name: 'All year' }).click();
    await expect(season).toContainText('All year');
    await expect(page.getByRole('menu')).toHaveCount(0);

    const fleet = side(page).getByRole('button', { name: 'Bigger fleet' });
    await expect(fleet).toHaveAttribute('aria-pressed', 'false');
    await fleet.click();
    await expect(fleet).toHaveAttribute('aria-pressed', 'true');
    await expect(boats(page)).not.toHaveValue('24');
    await expect(guide).not.toBeChecked();
    await expect(season).toContainText('April to October');
    await undo(page);
    await expect(guide).toBeChecked();
    await expect(fleet).toHaveAttribute('aria-pressed', 'false');
  });

  test('what it stands at can become its start', async ({ page }) => {
    await open(page, 'controls=1');
    await price(page).focus();
    await page.keyboard.press('ArrowRight');
    await side(page).getByRole('button', { name: 'Save as start' }).click();
    await expect(reset(page)).toBeDisabled();
    await expect(price(page)).toHaveAttribute('aria-valuetext', '$46');
    await price(page).focus();
    await page.keyboard.press('End');
    await price(page).click({ button: 'right' });
    await page.getByRole('menuitem', { name: 'Put back to $46' }).click();
    await expect(price(page)).toHaveAttribute('aria-valuetext', '$46');
  });

  test('controls stand beside the tiles, above them, or not on paper', async ({ page }) => {
    await open(page, 'controls=1');
    const box = async (on: Locator) => (await on.boundingBox())!;
    const profit = tile(page, 'Profit');
    expect((await box(side(page))).x).toBeGreaterThan((await box(profit)).x);
    await page.setViewportSize({ width: 900, height: 800 });
    await expect
      .poll(async () => (await box(profit)).y - (await box(side(page))).y)
      .toBeGreaterThan(100);
    const wide = await page.evaluate(() => document.documentElement.scrollWidth);
    expect(wide).toBeLessThanOrEqual(900);
    await page.emulateMedia({ media: 'print' });
    await page.evaluate(() => dispatchEvent(new Event('beforeprint')));
    await expect(reset(page)).toBeHidden();
    // What the numbers rest on is still there to read.
    await expect(side(page).getByText('$45')).toBeVisible();
  });

  test('controls that cannot be changed can be read', async ({ page }) => {
    await open(page, 'controls=1&readonly=1');
    await expect(price(page)).toBeDisabled();
    await expect(boats(page)).toBeDisabled();
    await expect(side(page).getByRole('button', { name: 'Rainy summer' })).toBeDisabled();
    await expect(reset(page)).toHaveCount(0);
  });

  for (const theme of ['light', 'dark'])
    test(`controls pass axe in ${theme}`, async ({ page }) => {
      await open(page, `controls=1&theme=${theme}`);
      await side(page).getByRole('button', { name: 'Bigger fleet' }).click();
      await boats(page).fill('500');
      await boats(page).press('Enter');
      await expect(side(page).getByRole('alert')).toBeVisible();
      await page.mouse.move(0, 0, { steps: 5 });
      await expect(page.getByRole('tooltip')).toHaveCount(0);
      await page.evaluate(() => Promise.all(document.getAnimations().map((a) => a.finished)));
      const { violations } = await new AxeBuilder({ page }).analyze();
      expect(violations.map((v) => [v.id, v.nodes[0]?.html])).toEqual([]);
    });
});

/** Opens the menu of a right click at a place in an element, and answers with what it offers. */
const point = async (page: Page, on: Locator, position?: { x: number; y: number }) => {
  await on.click({ button: 'right', ...(position && { position }) });
  await page.getByRole('menu').waitFor();
  return page.getByRole('menuitem').allTextContents();
};
const pick = async (page: Page, item: string) => {
  await page.getByRole('menuitem', { name: item }).click();
  await expect(page.getByRole('menu')).toHaveCount(0);
};
const copied = (page: Page) => page.evaluate(() => navigator.clipboard.readText());

test('a right click offers what can be done with what is under it', async ({ page, context }) => {
  await context.grantPermissions(['clipboard-read', 'clipboard-write']);
  await open(page);
  const button = tile(page, 'Revenue').getByRole('button', { name: 'Options for Revenue' });
  await button.click();
  const own = await page.getByRole('menuitem').allTextContents();
  await page.keyboard.press('Escape');
  await expect(page.getByRole('menu')).toHaveCount(0);
  expect(await point(page, value(page, 'Revenue'))).toEqual(['Copy the number', ...own]);
  await pick(page, 'Copy the number');
  await expect(page.getByText('The number is copied.')).toBeVisible();
  expect(await copied(page)).toBe('$317,815');

  // A mark of a chart, which a click filters by.
  const regions = chart(page, 'Revenue and cost by region');
  const { width, height } = (await regions.boundingBox())!;
  const middle = { x: width / 2, y: height / 2 };
  const [only, copy] = await point(page, regions, middle);
  expect([only, copy]).toEqual(['Show only Islands', 'Copy these values']);
  // The click that puts the menu away does nothing else.
  await page.mouse.click(5, 5);
  await expect(page.getByRole('menu')).toHaveCount(0);
  await point(page, regions, middle);
  await pick(page, 'Copy these values');
  await expect.poll(() => copied(page)).toMatch(/^Islands, Revenue /);
  await point(page, regions, middle);
  await pick(page, 'Show only Islands');
  await expect(value(page, 'Revenue')).toHaveText('$136,610');

  // A filter, and then the part where nothing is.
  const [clear] = await point(page, control(page, 'Region'));
  expect(clear).toBe('Clear Region');
  await pick(page, 'Clear Region');
  await expect(value(page, 'Revenue')).toHaveText('$317,815');
  await choose(page, 'Islands');
  const top = page.getByRole('heading', { level: 1 });
  expect((await point(page, top))[0]).toBe('Clear all filters');
  await pick(page, 'Clear all filters');
  await expect(value(page, 'Revenue')).toHaveText('$317,815');
  await expect(control(page, 'Period')).toContainText('All dates');
  expect((await point(page, top)).join()).not.toContain('Clear');
});

test('a right click on a table sorts by a column, and filters by a value', async ({ page }) => {
  await open(page);
  const table = tile(page, LIST);
  const head = table.getByRole('columnheader').nth(4);
  const name = (await head.textContent())!;
  await point(page, head);
  await pick(page, `Sort by ${name}, descending`);
  await expect(head).toHaveAttribute('aria-sort', 'descending');
  const cell = rows(page).first().getByRole('cell').nth(1);
  const region = (await cell.textContent())!;
  const items = await point(page, cell);
  expect(items.slice(0, 2)).toEqual([`Show only ${region}`, 'Copy the value']);
  await pick(page, `Show only ${region}`);
  await expect(control(page, 'Region')).toContainText(region);
});

test('the same menus open from the keyboard', async ({ page }) => {
  await open(page);
  const regions = chart(page, 'Revenue and cost by region');
  await regions.focus();
  await page.keyboard.press('ArrowRight');
  await page.keyboard.press('Shift+F10');
  const menu = page.getByRole('menu', { name: 'Revenue and cost by region' });
  await expect(menu.getByRole('menuitem').first()).toHaveText(/^Show only /);
  const found = await new AxeBuilder({ page }).include('[role=menu]').analyze();
  expect(found.violations).toEqual([]);
  await page.keyboard.press('Escape');
  await expect(regions).toBeFocused();
  await control(page, 'Period').focus();
  await page.keyboard.press('ContextMenu');
  await expect(page.getByRole('menu', { name: 'Period' })).toBeVisible();
});

test('selected words and fields keep the menu of the browser', async ({ page }) => {
  await open(page);
  const takeaway = page.locator('.sd-takeaway');
  await takeaway.selectText();
  const { x, y } = (await takeaway.boundingBox())!;
  await page.mouse.click(x + 30, y + 10, { button: 'right' });
  await expect(page.getByRole('menu')).toHaveCount(0);
  await page.evaluate(() => getSelection()!.removeAllRanges());
  await point(page, takeaway);
  await page.keyboard.press('Escape');
  await expect(page.getByRole('menu')).toHaveCount(0);
  await control(page, 'Period').click();
  await page.getByLabel('From').click({ button: 'right' });
  await expect(page.getByRole('menu')).toHaveCount(0);
});

test('the menu knows whether words are selected now, and not what was pressed before', async ({
  page,
}) => {
  await open(page);
  const takeaway = page.locator('.sd-takeaway');
  await takeaway.selectText();
  const { x, y } = (await takeaway.boundingBox())!;
  await page.mouse.click(x + 30, y + 10);
  await chart(page, 'Revenue by month').focus();
  await page.keyboard.press('Shift+F10');
  await expect(page.getByRole('menu')).toBeVisible();
  // The click that puts it away does nothing else.
  const regions = chart(page, 'Revenue and cost by region');
  const { height } = (await regions.boundingBox())!;
  await regions.click({ position: { x: 80, y: height / 2 } });
  await expect(page.getByRole('menu')).toHaveCount(0);
  await expect(control(page, 'Region')).toContainText('All');
  const note = page.locator('.sd-note');
  await note.locator('p').selectText();
  await note.focus();
  await page.keyboard.press('Shift+F10');
  await expect(page.getByRole('menu')).toHaveCount(0);
});

test('a table shows whole rows, and says that there are more', async ({ page }) => {
  await open(page);
  const list = tile(page, LIST);
  const scroll = list.locator('.sd-scroll');
  const cut = () =>
    scroll.evaluate((el) => {
      const end = el.getBoundingClientRect().bottom;
      return [...el.querySelectorAll('tbody tr')].some((row) => {
        const { top, bottom } = row.getBoundingClientRect();
        return top < end - 1 && bottom > end + 1;
      });
    });
  await expect.poll(cut).toBe(false);
  await expect(list.locator('.sd-rows')).toHaveAttribute('data-more', 'true');
  await scroll.evaluate((el) => el.scrollTo(0, el.scrollHeight));
  await expect(list.locator('.sd-rows')).not.toHaveAttribute('data-more');
  // It is measured again, and is still at its end.
  await page.setViewportSize({ width: 1180, height: 900 });
  await page.waitForTimeout(300);
  await expect(list.locator('.sd-rows')).not.toHaveAttribute('data-more');
});

test('a chart marks the category that a filter picks', async ({ page }) => {
  await open(page);
  const regions = chart(page, 'Revenue and cost by region');
  await expect(regions.locator('.sd-veil')).toHaveCount(0);
  await choose(page, 'Islands');
  await expect(regions.locator('.sd-veil rect')).toHaveCount(2);
  await expect(chart(page, 'Revenue by month').locator('.sd-veil')).toHaveCount(0);
});
