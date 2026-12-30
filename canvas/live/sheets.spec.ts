import { expect, test as base, type Page } from '@playwright/test';
import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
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
  const { canvas } = await engine.tool<{ canvas: string }>('open_workbook', { path: BOOK });
  await page.goto(canvas);
  await expect(page.getByText('Saved', { exact: true })).toBeVisible();
};
const goTo = async (page: Page, where: string) => {
  const field = page.getByRole('textbox', { name: 'Go to a cell, range or name' });
  await field.fill(where);
  await field.press('Enter');
};
const read = async (engine: Engine, range: string) =>
  (await engine.tool<{ cells: string[] }>('read_range', { path: BOOK, range })).cells.join('\n');
const command = async (page: Page, words: string, name: string | RegExp) => {
  await page.keyboard.press('Control+k');
  await page.keyboard.type(words);
  await page.getByRole('option', { name }).first().click();
};

test('a copy of a sheet has its own table, and is renamed from the command menu', async ({
  page,
  engine,
}) => {
  await show(page, engine);
  await page.getByRole('tab', { name: 'Stations' }).click({ button: 'right' });
  await page.getByRole('menuitem', { name: 'Duplicate' }).click();
  await expect(page.getByRole('tab', { name: 'Stations (2)' })).toHaveAttribute(
    'aria-selected',
    'true',
  );
  await expect.poll(() => read(engine, "'Stations (2)'!B2")).toContain('B2');
  const { tables } = await engine.tool<{ tables: { name: string; ref: string }[] }>('read_workbook', { path: BOOK }); // prettier-ignore
  expect(tables.map(({ name, ref }) => [name, ref])).toEqual([
    ['Stations', 'Stations!A1:D5'],
    ['Stations2', "'Stations (2)'!A1:D5"],
  ]);
  await command(page, 'rename', 'Rename the sheet');
  const field = page.getByRole('textbox', { name: 'New name for Stations (2)' });
  await expect(field).toBeFocused();
  await field.fill('Depots');
  await field.press('Enter');
  await expect(page.getByRole('tab', { name: 'Depots' })).toBeFocused();
  await page.keyboard.press('Control+z');
  await page.keyboard.press('Control+z');
  await expect(page.getByRole('tab', { name: /Stations/ })).toHaveCount(1);
});

test('rows and columns are frozen by the menu and by name', async ({ page, engine }) => {
  await show(page, engine);
  await page.getByRole('tab', { name: 'Stations' }).click();
  await goTo(page, 'B3');
  await command(page, 'freeze', 'Freeze what is above row 3 and left of column B');
  const frozen = () => {
    const file = join(engine.root, BOOK, 'sheets/stations.json');
    if (!existsSync(file)) return null;
    return (JSON.parse(readFileSync(file, 'utf8')) as { freeze?: unknown }).freeze ?? null;
  };
  await expect.poll(frozen).toEqual({ rows: 2, cols: 1 });
  await command(page, 'freeze', 'Unfreeze');
  await expect.poll(frozen).toBeNull();
  // More than the window holds would leave nothing to scroll.
  await goTo(page, 'A200');
  await command(page, 'freeze', 'Freeze what is above row 200');
  await expect(page.getByText('That would fill the window')).toBeVisible();
  expect(frozen()).toBeNull();
});

test('a format and a color are typed, and a sum is written by its button', async ({
  page,
  engine,
}) => {
  await show(page, engine);
  await goTo(page, 'B5');
  const tool = (name: string | RegExp) =>
    page.getByRole('toolbar', { name: 'Format' }).getByRole('button', { name });
  await tool(/^Number format/).click();
  await page.getByRole('menuitem', { name: 'Custom format' }).click();
  const asked = page.getByRole('dialog', { name: 'Custom number format' });
  const field = asked.getByRole('textbox');
  await expect(field).toBeFocused();
  await field.fill('[oops');
  await expect(asked.getByText('This is not a number format.')).toBeVisible();
  await expect(asked.getByRole('button', { name: 'Use it' })).toBeDisabled();
  await field.fill('0.0 "a ride"');
  await expect(asked.getByText('Shows 2.4 a ride')).toBeVisible();
  await field.press('Enter');
  await expect(asked).toHaveCount(0);
  await expect.poll(() => read(engine, 'Inputs!B5')).toContain('fmt:number-1');

  await tool('Fill color').click();
  await page.getByRole('menuitem', { name: 'Another color' }).click();
  await page.getByRole('dialog').getByRole('textbox').fill('26A');
  await page.keyboard.press('Enter');
  await expect(page.getByRole('dialog')).toHaveCount(0);

  await goTo(page, 'E1');
  await page.keyboard.type('4');
  await page.keyboard.press('Enter');
  await page.keyboard.type('5');
  await page.keyboard.press('Enter');
  await tool('Sum').click();
  await page.keyboard.press('Enter');
  await expect.poll(() => read(engine, 'Inputs!E3')).toContain('=SUM(E1:E2)');
  await goTo(page, 'E3');
  await page.keyboard.press('Control+u');
  await expect(tool('Underline')).toHaveAttribute('aria-pressed', 'true');
});

test('the keys still work when what had the focus is gone', async ({ page, engine }) => {
  await show(page, engine);
  await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());
  await page.keyboard.press('Control+/');
  await expect(page.getByRole('dialog')).toBeVisible();
});

test('a tab is dragged to its place, and Escape leaves it where it was', async ({
  page,
  engine,
}) => {
  await show(page, engine);
  const names = () => page.getByRole('tab').allInnerTexts();
  const before = await names();
  const drag = async (from: string, to: string) => {
    const [a, b] = [
      await page.getByRole('tab', { name: from, exact: true }).boundingBox(),
      await page.getByRole('tab', { name: to, exact: true }).boundingBox(),
    ];
    await page.mouse.move(a!.x + a!.width / 2, a!.y + a!.height / 2);
    await page.mouse.down();
    await page.mouse.move(b!.x + 4, b!.y + b!.height / 2, { steps: 6 });
  };
  const [first, , last] = [before[0]!, before[1]!, before.at(-1)!];
  await drag(last, first);
  await page.keyboard.press('Escape');
  await page.mouse.up();
  expect(await names()).toEqual(before);
  await drag(last, first);
  await page.mouse.up();
  await expect.poll(names).toEqual([last, ...before.slice(0, -1)]);
  const { sheets } = await engine.tool<{ sheets: { name: string }[] }>('read_workbook', { path: BOOK }); // prettier-ignore
  expect(sheets[0]!.name).toBe(last);
  // The keyboard opens the tab that was dragged.
  const moved = page.getByRole('tab', { name: last });
  await moved.focus();
  await page.keyboard.press('Enter');
  await expect(moved).toHaveAttribute('aria-selected', 'true');
  // A press that ends outside the tabs is over.
  const at = (await moved.boundingBox())!;
  await page.mouse.move(at.x + 10, at.y + 10);
  await page.mouse.down();
  await page.mouse.move(at.x + 10, at.y - 200);
  await page.mouse.up();
  await page.mouse.move(at.x + 10, at.y + 10);
  await page.mouse.move(at.x + 60, at.y + 10);
  await expect(page.locator('.sc-tab[data-dragged]')).toHaveCount(0);
});

test('after a click on Undo the keys work in the sheet again', async ({ page, engine }) => {
  await show(page, engine);
  await page.getByRole('tab', { name: 'Stations' }).click();
  await goTo(page, 'H20');
  await page.keyboard.type('one');
  await page.keyboard.press('Enter');
  await page.getByRole('button', { name: 'Undo', exact: true }).click();
  await expect.poll(() => read(engine, 'Stations!H20:H21')).not.toContain('one');
  await page.keyboard.type('two');
  await page.keyboard.press('Enter');
  await expect.poll(() => read(engine, 'Stations!H20:H21')).toContain('two');
});

test('the notice of a canvas that stopped covers nothing, and a sheet shows at 400% zoom', async ({
  page,
  engine,
}) => {
  await show(page, engine);
  const { width, height } = page.viewportSize()!;
  await page.setViewportSize({ width: 360, height: 225 });
  const cells = (await page.getByRole('grid').boundingBox())!;
  expect(cells.height).toBeGreaterThan(80);
  await page.setViewportSize({ width, height });
  await engine.stop();
  const notice = page.getByText('The canvas has stopped.').first();
  await expect(notice).toBeVisible();
  const box = (await notice.boundingBox())!;
  for (const tool of await page.getByRole('toolbar').all()) {
    const own = await tool.boundingBox();
    if (own) expect(own.y >= box.y + box.height || own.y + own.height <= box.y).toBe(true);
  }
});

test('any color is chosen by eye, and cells merge at one click', async ({ page, engine }) => {
  await show(page, engine);
  await page.getByRole('tab', { name: 'Stations' }).click();
  await goTo(page, 'H20:I20');
  await page.getByRole('button', { name: 'Fill color' }).click();
  await page.getByRole('menuitem', { name: 'Another color' }).click();
  const area = page.getByRole('slider', { name: 'Strength and brightness' });
  const box = (await area.boundingBox())!;
  await page.mouse.click(box.x + box.width / 2, box.y + 1);
  await page.getByRole('slider', { name: 'Hue' }).focus();
  await page.keyboard.press('Shift+ArrowRight');
  const typed = await page.getByRole('textbox', { name: 'Color, as #RRGGBB' }).inputValue();
  expect(typed).toMatch(/^#[0-9a-f]{6}$/);
  await page.getByRole('button', { name: 'Use it' }).click();
  await expect
    .poll(() => readFileSync(join(engine.root, BOOK, 'styles.json'), 'utf8'))
    .toContain(typed);
  const merge = page.getByRole('button', { name: 'Merge and center' });
  await merge.click();
  await expect(merge).toHaveAttribute('aria-pressed', 'true');
  await merge.click();
  await expect(merge).toHaveAttribute('aria-pressed', 'false');
});
