// Tables on a real workbook: made of cells, changed in their panel, and turned back into cells.
import { expect, test as base, type Page } from '@playwright/test';
import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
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
const type = async (page: Page, where: string, input: string) => {
  await goTo(page, where);
  await page.keyboard.type(input);
  await page.keyboard.press('Enter');
};
const cell = (page: Page, name: string) => page.locator(`.sc-sheet [data-cell="${name}"]`);
const panel = (page: Page) => page.getByRole('region', { name: 'Tables' });
const held = async (engine: Engine, range: string) =>
  (await engine.tool<{ cells: string[] }>('read_range', { path: BOOK, range })).cells.join('\n');
const path = (engine: Engine, id: string) => join(engine.root, BOOK, `tables/${id}.json`);
const file = (engine: Engine, id: string) =>
  existsSync(path(engine, id))
    ? (JSON.parse(readFileSync(path(engine, id), 'utf8')) as Record<string, unknown>)
    : null;

test.beforeEach(async ({ page, engine }) => {
  const book = await engine.tool<{ canvas: string }>('open_workbook', { path: BOOK });
  await page.goto(book.canvas);
  await page.getByRole('grid').waitFor();
  await page.getByRole('tab', { name: 'Stations' }).click();
  await page.getByRole('grid', { name: 'Stations' }).waitFor();
});

test('typed cells become a table that formulas read by name', async ({ page, engine }) => {
  await type(page, 'F1', 'Van');
  await type(page, 'G1', 'Load');
  await type(page, 'F2', 'Oak');
  await type(page, 'G2', '400');
  await type(page, 'F3', 'Elm');
  await type(page, 'G3', '350');
  // One cell stands for all the cells around it.
  await goTo(page, 'F2');
  await page.keyboard.press('ControlOrMeta+Alt+KeyT');
  await expect(panel(page).getByLabel('Cells')).toBeFocused();
  await expect(panel(page).getByLabel('Cells')).toHaveValue('F1:G3');
  await expect(panel(page).getByLabel('The first row has the headers')).toBeChecked();
  await page.keyboard.press('Enter');
  const own = panel(page).getByRole('button', { name: /^Table1/ });
  await expect(own).toBeFocused();
  await expect
    .poll(() => file(engine, 'table1'))
    .toMatchObject({
      name: 'Table1',
      ref: 'Stations!F1:G3',
      columns: ['Van', 'Load'],
      banded: true,
    });
  await expect(cell(page, 'F1')).toHaveText('Van, table header, has a menu');

  await own.click();
  await panel(page).getByLabel('Name').fill('Vans');
  await panel(page).getByLabel('Total row').check();
  await page.keyboard.press('Enter');
  await expect.poll(() => file(engine, 'table1')).toMatchObject({ name: 'Vans', totals: true });
  await expect(cell(page, 'G4')).toHaveText(/^750, .*table total/);
  await type(page, 'I1', '=MAX(Vans[Load])');
  await expect(cell(page, 'I1')).toHaveText(/^400, /);

  // Another total, from the cell's list.
  await goTo(page, 'G4');
  await page.keyboard.press('Alt+ArrowDown');
  await page.getByRole('option', { name: 'Average' }).click();
  // The active cell is in the field over it.
  await expect(page.getByRole('textbox', { name: /^G4, 375, / })).toBeFocused();
  await expect.poll(() => held(engine, 'Stations!G4')).toContain('SUBTOTAL(101,Vans[Load])');
});

test('a name that is taken is refused, and a table turns back into cells', async ({
  page,
  engine,
}) => {
  await goTo(page, 'B3');
  await page.getByRole('button', { name: 'Tables', exact: true }).click();
  const name = panel(page).getByLabel('Name');
  await expect(name).toHaveValue('Stations');
  await name.fill('Plan 2');
  await page.keyboard.press('Enter');
  await expect(page.locator('.sc-refused')).toContainText('cannot be a name');
  await expect(name).toHaveValue('Plan 2');

  const before = await held(engine, 'Plan!A1:D20');
  await panel(page).getByRole('button', { name: 'Turn into plain cells' }).click();
  await expect.poll(() => file(engine, 'stations')).toBeNull();
  await expect(cell(page, 'B2')).toHaveText('160, input');
  const shows = (text: string) => text.replace(/=[^\n]*?(?= {2}|$)/gm, '');
  expect(shows(await held(engine, 'Plan!A1:D20'))).toBe(shows(before));
  await page.getByRole('button', { name: 'Undo' }).click();
  await expect.poll(() => file(engine, 'stations')).toMatchObject({ name: 'Stations' });
});

test('the menu of a header sorts the rows and chooses which of them show', async ({
  page,
  engine,
}) => {
  const menu = page.getByRole('dialog', { name: 'Sort and filter by Bikes' });
  const names = async () =>
    [...(await held(engine, 'Stations!A2:A5')).matchAll(/"([^"]+)"/g)].map((found) => found[1]);
  await expect(cell(page, 'C1')).toHaveText('Rides per day, has a menu');
  await goTo(page, 'B1');
  await page.keyboard.press('Alt+ArrowDown');
  await menu.getByRole('button', { name: 'Sort smallest to largest' }).click();
  await expect(menu).toBeHidden();
  await expect(page.getByRole('textbox', { name: /^B1, / })).toBeFocused();
  await expect.poll(names).toEqual(['University', 'North Gate', 'Mill Lane', 'Harbour Square']);

  await page.keyboard.press('Alt+ArrowDown');
  await menu.getByLabel('Rows to show').selectOption('At least');
  await menu.getByLabel('Number').fill('ninety');
  await page.keyboard.press('Enter');
  await expect(menu.getByText('Type a number.')).toBeVisible();
  await menu.getByLabel('Number').fill('90');
  await page.keyboard.press('Enter');
  await expect(page.getByText('2 of 4 rows show.')).toBeAttached();
  await expect
    .poll(() => file(engine, 'stations')?.filters)
    .toEqual([{ column: 'Bikes', op: 'greaterOrEqual', value: 90 }]);
  await expect(cell(page, 'A2')).toHaveCount(0);
  await expect(cell(page, 'A4')).toHaveText(/^Mill Lane/);
  await expect(page.getByRole('textbox', { name: /^B1, .*filtered, has a menu/ })).toBeFocused();

  // With the mouse, on the button of another header. It lists only the rows that show.
  await goTo(page, 'A1');
  const field = (await page.locator('.sg-editor').boundingBox())!;
  await page.mouse.click(field.x + 140 - 10, field.y + 12);
  const other = page.getByRole('dialog', { name: 'Sort and filter by Station' });
  await expect(other.getByRole('checkbox')).toHaveCount(3);
  // It is in its place from the start, also when the sheet is drawn late.
  await page.keyboard.press('Escape');
  await expect(other).toBeHidden();
  await page.evaluate(() => {
    const now = window.requestAnimationFrame;
    window.requestAnimationFrame = (then) => window.setTimeout(() => then(performance.now()), 1500);
    window.setTimeout(() => (window.requestAnimationFrame = now), 1000);
  });
  await page.mouse.click(field.x + 140 - 10, field.y + 12);
  await expect(other).toBeVisible();
  expect((await other.boundingBox())!.y).toBeGreaterThan(field.y + 12);
  // From one menu straight to another.
  await goTo(page, 'B1');
  // The field is in its place a frame after the cell is chosen.
  const left = async () => (await page.locator('.sg-editor').boundingBox())!.x;
  await expect.poll(left).toBeGreaterThan(field.x);
  const right = await left();
  await goTo(page, 'A1');
  await page.mouse.click(field.x + 140 - 10, field.y + 12);
  await expect(other).toBeVisible();
  await page.mouse.click(right + 90 - 10, field.y + 12);
  await expect(menu).toBeVisible();
  await expect(other).toBeHidden();
  await page.mouse.click(field.x + 140 - 10, field.y + 12);
  await expect(other).toBeVisible();
  await other.getByLabel('Search the values').fill('mill');
  await expect(other.getByRole('checkbox')).toHaveCount(2);
  await other.getByRole('button', { name: 'Apply' }).click();
  await expect(cell(page, 'A5')).toHaveCount(0);
  await expect(cell(page, 'A4')).toHaveText(/^Mill Lane/);

  await page.keyboard.press('Alt+ArrowDown');
  await other.getByRole('button', { name: 'Clear filter' }).click();
  await expect(cell(page, 'A5')).toHaveText(/^Harbour Square/);
  await page.getByRole('button', { name: 'Undo' }).click();
  await expect(cell(page, 'A5')).toHaveCount(0);
});

test('a right click in a table sorts and filters it, and copies what formulas come to', async ({
  page,
  engine,
}) => {
  await page.context().grantPermissions(['clipboard-read', 'clipboard-write']);
  // The name has the keys too.
  const item = (name: string) =>
    page.getByRole('menuitem', { name: new RegExp(`^${name}($| Control)`) });
  const inTable = async (name: string) => {
    await page.keyboard.press('Shift+F10');
    await item('Sort and filter').click();
    await item(name).click();
    await expect(page.getByRole('menu')).toHaveCount(0);
  };
  /** Copies from the menu, and waits until the browser has it, as the page goes on meanwhile. */
  const copy = async () => {
    await page.evaluate(() => navigator.clipboard.writeText(''));
    await page.keyboard.press('Shift+F10');
    await item('Copy').click();
    await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).not.toBe('');
  };
  await goTo(page, 'B3');
  await inTable('Sort largest to smallest');
  await expect(cell(page, 'A2')).toHaveText(/^Harbour Square/);
  await goTo(page, 'B2');
  await inTable('Show only rows with this value');
  await expect(cell(page, 'A3')).toHaveCount(0);
  await inTable('Clear the filter of Bikes');
  await expect(cell(page, 'A3')).toHaveCount(1);
  await inTable('Choose what shows in Bikes');
  await expect(page.getByRole('dialog', { name: 'Sort and filter by Bikes' })).toBeVisible();
  await page.keyboard.press('Escape');

  await goTo(page, 'H2');
  await page.keyboard.type('=1/3');
  await page.keyboard.press('Enter');
  await goTo(page, 'H2');
  await copy();
  await goTo(page, 'H4');
  await page.keyboard.press('Shift+F10');
  await item('Paste values only').click();
  await expect.poll(() => held(engine, 'Stations!H4')).toContain('0.3333333333333333');
  // In a cell of percentages the value stays the same number.
  await goTo(page, 'H3');
  await page.keyboard.type('=3*4');
  await page.keyboard.press('Enter');
  await goTo(page, 'H5');
  await page.keyboard.type('5%');
  await page.keyboard.press('Enter');
  await goTo(page, 'H3');
  await copy();
  await goTo(page, 'H5');
  await page.keyboard.press('Shift+F10');
  await item('Paste values only').click();
  await expect.poll(() => held(engine, 'Stations!H5')).toMatch(/H5\s+12\b/);
  // The cells that a formula fills have values too.
  await goTo(page, 'H6');
  await page.keyboard.type('=SEQUENCE(3)');
  await page.keyboard.press('Enter');
  await goTo(page, 'H6:H8');
  await copy();
  await goTo(page, 'I6');
  await page.keyboard.press('Shift+F10');
  await item('Paste values only').click();
  await expect.poll(() => held(engine, 'Stations!I6:I8')).toMatch(/I6\s+1\s+I7\s+2\s+I8\s+3/);

  // A column fits what is in it.
  await page.keyboard.press('Control+Space');
  await page.keyboard.press('Shift+F10');
  await item('Fit width to contents').click();
  await item('Make a table').waitFor({ state: 'detached' });
});

test('the focus waits for a table that is made while the page still draws', async ({
  page,
  engine,
}) => {
  await type(page, 'F1', 'Van');
  await type(page, 'F2', 'Oak');
  await type(page, 'F3', 'Elm');
  await goTo(page, 'F2');
  await page.keyboard.press('ControlOrMeta+Alt+KeyT');
  const cells = panel(page).getByLabel('Cells');
  await expect(cells).toHaveValue('F1:F3');
  // Other cells get another outline on the sheet. The form is sent as soon as that is drawn, before
  // React has run the effects that come after it.
  await cells.evaluate((field: HTMLInputElement) => {
    const watch = new MutationObserver(() => {
      watch.disconnect();
      field.form!.requestSubmit();
    });
    const at = { subtree: true, childList: true, attributes: true, characterData: true };
    watch.observe(document.querySelector('.sc-sheet')!, at);
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(field, 'F1:F2');
    field.dispatchEvent(new Event('input', { bubbles: true }));
  });
  await expect(panel(page).getByRole('button', { name: /^Table1/ })).toBeFocused();
  await expect.poll(() => file(engine, 'table1')).toMatchObject({ ref: 'Stations!F1:F2' });
});

test('plain cells are sorted with their rows, and filtered as a table', async ({
  page,
  engine,
}) => {
  const rows = [
    ['Bikes at each stop', ''],
    ['Stop', 'Bikes'],
    ['Mill', '9'],
    ['Gate', '30'],
    ['Dock', '4'],
    ['All', '=SUM(I22:I24)'],
  ];
  for (const [i, [a, b]] of rows.entries()) {
    await type(page, `H${20 + i}`, a!);
    if (b) await type(page, `I${20 + i}`, b);
  }
  await cell(page, 'I23').waitFor();
  await goTo(page, 'I23');
  const pick = async (name: string) => {
    await page.keyboard.press('Shift+F10');
    await page.getByRole('menuitem', { name: 'Sort and filter' }).click();
    await page.getByRole('menuitem', { name }).click();
  };
  await pick('Sort largest to smallest');
  // The title, the headings and the total stay where they are.
  await expect.poll(() => held(engine, 'Stations!H20:I25')).toMatch(/Bikes at each stop[^]*Stop[^]*Gate[^]*Mill[^]*Dock[^]*All/); // prettier-ignore
  await page.keyboard.press('Control+z');
  await expect.poll(() => held(engine, 'Stations!H22')).toContain('Mill');
  await pick('Filter these cells as a table');
  await expect(page.getByRole('dialog', { name: 'Sort and filter by Bikes' })).toBeVisible();
});

test('selected words are sorted without the heading over them', async ({ page, engine }) => {
  for (const [i, word] of ['Name', 'Zoe', 'Mill', 'Bay'].entries())
    await type(page, `H${20 + i}`, word);
  await cell(page, 'H23').waitFor();
  await goTo(page, 'H21:H23');
  await page.keyboard.press('Shift+F10');
  await page.getByRole('menuitem', { name: 'Sort and filter' }).click();
  await page.getByRole('menuitem', { name: 'Sort A to Z' }).click();
  await expect.poll(() => held(engine, 'Stations!H20:H23')).toMatch(/Name[^]*Bay[^]*Mill[^]*Zoe/);
});
