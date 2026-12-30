// What a person does on the page beyond typing, on a real workbook: where the live document has to do
// more than the page's sample data does.
import { AxeBuilder } from '@axe-core/playwright';
import { expect, test as base, type Page } from '@playwright/test';
import { readdirSync, readFileSync, writeFileSync } from 'node:fs';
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
/** The field that lies over the selected cell. */
const field = (page: Page) => page.locator('.sg-editor');
/** Where the selected cell is. The field is new in each cell, and is put in its place a frame later. */
const spot = async (page: Page) => {
  await expect(field(page)).toHaveAttribute('style', /translate/);
  return (await field(page).boundingBox())!;
};
const read = async (engine: Engine, range: string) =>
  (await engine.tool<{ cells: string[] }>('read_range', { path: BOOK, range })).cells.join('\n');
/** The settings of all the sheets, as the files have them. */
const settings = (engine: Engine) => {
  const folder = join(engine.root, BOOK, 'sheets');
  const files = readdirSync(folder).filter((name) => name.endsWith('.json'));
  return files.map((name) => readFileSync(join(folder, name), 'utf8')).join('\n');
};
const pick = async (page: Page, tool: string | RegExp, choice: string) => {
  await page.getByRole('button', { name: tool }).click();
  const item = { name: choice, exact: true };
  await page.getByRole('menuitem', item).or(page.getByRole('menuitemradio', item)).click();
  await expect(page.getByRole('menu')).toHaveCount(0);
};

test.beforeEach(async ({ page, engine }) => {
  const book = await engine.tool<{ canvas: string }>('open_workbook', { path: BOOK });
  await page.goto(book.canvas);
  await page.getByRole('grid').waitFor();
});

test('formulas follow a value that merging moves', async ({ page, engine }) => {
  await type(page, 'C20', '7');
  await type(page, 'E20', '=C20*2');
  // One that reads the empty first cell reads what the merged cell holds from now on.
  await type(page, 'F20', '=B20+1');
  await goTo(page, 'B20:C20');
  await pick(page, 'More ways to merge', 'Merge');
  await expect(cell(page, 'E20')).toHaveText(/^14/);
  await expect(cell(page, 'F20')).toHaveText(/^8/);
  await expect.poll(() => read(engine, 'Inputs!E20')).toContain('=B20*2');
  await page.keyboard.press('Control+z');
  await expect(cell(page, 'C20')).toHaveText(/^7/);
  await expect(cell(page, 'E20')).toHaveText(/^14/);
});

test('finds what shows, and replaces what was typed', async ({ page, engine }) => {
  await page.getByRole('tab', { name: 'Plan' }).click();
  await page.getByRole('grid', { name: 'Plan' }).waitFor();
  await goTo(page, 'A1');
  await page.keyboard.press('Control+f');
  const bar = page.getByRole('search');
  await page.keyboard.type('cost');
  await expect(bar.getByRole('status')).toHaveText('1 of 4');
  await expect(box(page)).toHaveValue('A5');
  await page.keyboard.press('Control+h');
  await bar.getByRole('textbox', { name: 'Find' }).fill('BikesStart');
  await expect(bar.getByRole('status')).toHaveText('1 of 1');
  await bar.getByRole('textbox', { name: 'Replace with' }).fill('BikesAdded');
  await bar.getByRole('button', { name: 'Replace all' }).click();
  await expect(bar.getByRole('status')).toHaveText('Replaced in 1 cell');
  await expect.poll(() => read(engine, 'Plan!B2')).toContain('=BikesAdded');
  await page.getByRole('button', { name: 'Undo' }).click();
  await expect.poll(() => read(engine, 'Plan!B2')).toContain('=BikesStart');
});

test('replaces in dates and times as they show, and makes nothing else of them', async ({
  page,
  engine,
}) => {
  await type(page, 'H20', '555-0134');
  await type(page, 'H21', '1/5/2026');
  await type(page, 'H22', '9:15');
  await page.keyboard.press('Control+h');
  const bar = page.getByRole('search');
  const replace = async (text: string, by: string, said: string) => {
    await bar.getByRole('textbox', { name: 'Find' }).fill(text);
    await bar.getByRole('textbox', { name: 'Replace with' }).fill(by);
    await expect(bar.getByRole('status')).toHaveText(/ of /);
    await bar.getByRole('button', { name: 'Replace all' }).click();
    await expect(bar.getByRole('status')).toHaveText(said);
  };
  const stays = 'One date or time stays as it is';
  // The start of the plan shows as 2027-01-01.
  await replace('-01', '01', `Replaced in 1 cell. ${stays}`);
  await expect.poll(() => read(engine, 'Inputs!H20:H21')).toMatch(/5550134[^]*2026-01-05/);
  await replace('1/5/', '1/6/', 'Replaced in 1 cell');
  await replace(':15', ':45', 'Replaced in 1 cell');
  await expect.poll(() => read(engine, 'Inputs!H22')).toContain('0.40625');
  await replace('/6/', '', stays);
  await expect.poll(() => read(engine, 'Inputs!H21')).toContain('2026-01-06');
});

test('after a click on Undo the keys work in the sheet again', async ({ page, engine }) => {
  await type(page, 'H20', 'one');
  const button = (name: string) => page.getByRole('button', { name, exact: true });
  await button('Undo').click();
  await expect.poll(() => read(engine, 'Inputs!H20:H21')).not.toContain('one');
  await button('Redo').click();
  await expect.poll(() => read(engine, 'Inputs!H20:H21')).toContain('one');
  await button('Undo').click();
  await page.keyboard.type('two');
  await page.keyboard.press('Enter');
  await expect.poll(() => read(engine, 'Inputs!H20:H21')).toContain('two');

  // What is being typed above the sheet goes on there.
  await goTo(page, 'H22');
  const bar = page.locator('.sg-bar textarea, .sg-bar-input').first();
  await bar.click();
  await page.keyboard.type('half');
  await button('Undo').click();
  await page.keyboard.type(' and half');
  await page.keyboard.press('Enter');
  await expect.poll(() => read(engine, 'Inputs!H22')).toContain('half and half');
});

test('replaces on all sheets in one step', async ({ page, engine }) => {
  await type(page, 'H20', 'Old pier');
  await page.getByRole('tab', { name: 'Plan' }).click();
  await page.getByRole('grid', { name: 'Plan' }).waitFor();
  await type(page, 'H30', 'Old pier');
  await page.keyboard.press('Control+h');
  const bar = page.getByRole('search');
  await bar.getByRole('checkbox', { name: 'All sheets' }).check();
  await bar.getByRole('textbox', { name: 'Find' }).fill('old pier');
  await expect(bar.getByRole('status')).toHaveText(/ of 2$/);
  // The panel of conditional formats changes with the sheet, and leaves the focus where it is.
  await page.getByRole('button', { name: 'Conditional formats' }).click();
  for (const name of ['Plan', 'Inputs']) {
    await bar.getByRole('textbox', { name: 'Find' }).press('Enter');
    await expect(page.getByRole('grid', { name })).toBeVisible();
    await page.waitForTimeout(100);
    await expect(bar.getByRole('textbox', { name: 'Find' })).toBeFocused();
  }
  await bar.getByRole('textbox', { name: 'Replace with' }).fill('New pier');
  await bar.getByRole('button', { name: 'Replace all' }).click();
  await expect(bar.getByRole('status')).toHaveText('Replaced in 2 cells on 2 sheets');
  const both = async () =>
    [await read(engine, 'Inputs!H20'), await read(engine, 'Plan!H30')].join();
  await expect.poll(both).toMatch(/New pier.*New pier/s);
  await page.getByRole('button', { name: 'Undo' }).click();
  await expect.poll(both).toMatch(/Old pier.*Old pier/s);
});

test('dragged cells take their formulas, looks and readers along', async ({ page, engine }) => {
  await type(page, 'D20', '12%');
  await type(page, 'D21', '=D20*2');
  await goTo(page, 'D20');
  await pick(page, 'Borders', 'Top and double bottom border');
  await pick(page, /^Text size/, '14');
  const drag = async (from: string, to: string, copy = false) => {
    await goTo(page, from);
    const at = await spot(page);
    await goTo(page, to);
    const end = await spot(page);
    await goTo(page, from);
    await page.mouse.move(at.x + 3, at.y + at.height / 2);
    await page.mouse.down();
    await page.mouse.move(end.x + end.width / 2, end.y + end.height / 2, { steps: 4 });
    if (copy) await page.keyboard.down('Control');
    await page.mouse.up();
    if (copy) await page.keyboard.up('Control');
  };
  await drag('D20', 'F20');
  await expect.poll(() => read(engine, 'Inputs!D21')).toContain('=F20*2');
  await expect(cell(page, 'D21')).toHaveText(/^0.24|^24%/);
  await drag('F20', 'G22', true);
  await expect.poll(() => read(engine, 'Inputs!G22')).toContain('0.12');
  const lines = [await read(engine, 'Inputs!F20'), await read(engine, 'Inputs!G22')];
  const look = (line: string) => line.match(/(fmt|style):\S+/g);
  expect(look(lines[1]!)).toEqual(look(lines[0]!));
  expect(look(lines[0]!)).toHaveLength(2);
});

test('groups rows from the menu, and keeps them in the files', async ({ page, engine }) => {
  await goTo(page, '3:5');
  await page.keyboard.press('Shift+F10');
  await page.getByRole('menuitem', { name: 'Group and freeze' }).click();
  await page.getByRole('menuitem', { name: 'Group 3 rows' }).click();
  await goTo(page, 'A4');
  await page.keyboard.press('Alt+Shift+ArrowUp');
  await expect(box(page)).toHaveValue('A6');
  await expect(page.getByRole('rowheader', { name: '6, rows 3 to 5 grouped, closed' })).toHaveCount(1); // prettier-ignore
  await expect.poll(() => settings(engine)).toMatch(/"level": 1,\s*"collapsed": true/);
  await page.keyboard.press('Shift+F10');
  await page.getByRole('menuitem', { name: 'Hide and group', exact: true }).click();
  await page.getByRole('menuitem', { name: 'Open the group of rows 3 to 5' }).click();
  await expect.poll(() => settings(engine)).not.toContain('collapsed');
});

test('shows what conditional formats give, and brings it up to date', async ({ page, engine }) => {
  const file = join(engine.root, BOOK, 'sheets', 'plan.json');
  const plan = JSON.parse(readFileSync(file, 'utf8')) as { conditional: object[] };
  plan.conditional.push({ range: 'B3:D3', rule: 'icons', set: 'arrows3' });
  writeFileSync(file, JSON.stringify(plan, null, 2) + '\n');
  await page.getByRole('tab', { name: 'Plan' }).click();
  await page.getByRole('grid', { name: 'Plan' }).waitFor();
  await expect(cell(page, 'B3')).toContainText('down arrow');
  await expect(cell(page, 'D3')).toContainText('up arrow');
  await type(page, 'D3', '1');
  await expect(cell(page, 'D3')).toContainText('down arrow');
  await expect(cell(page, 'C3')).toContainText('up arrow');
});

test('conditional formats fit several ranges, and leave the keyboard alone', async ({ page }) => {
  for (const [where, input] of [['H20', 'TRUE'], ['H21', 'FALSE'], ['J20', '9'], ['J21', '1']] as const)
    await type(page, where, input);
  await goTo(page, 'H20:H21');
  await page.getByRole('button', { name: 'Conditional formats' }).click();
  const panel = page.getByRole('region', { name: 'Conditional formats' });
  const kind = panel.getByLabel('Format', { exact: true });
  const cells = panel.getByLabel('Cells', { exact: true });
  await kind.selectOption('Equal to');
  await panel.getByLabel('Value', { exact: true }).fill('true');
  await panel.getByRole('button', { name: 'Add' }).click();
  await expect(panel.getByRole('listitem')).toHaveText(['123Equal to TRUEH20:H21']);
  await panel.getByRole('button', { name: 'New conditional format' }).click();
  await kind.selectOption('There more than once');
  await cells.fill('H20:H21, J20:J21');
  await panel.getByRole('button', { name: 'Add' }).click();
  await expect(panel.getByText('Type only one.')).toBeVisible();
  await kind.selectOption('A formula is true');
  await panel.getByLabel('Formula', { exact: true }).fill('H20>5');
  await panel.getByRole('button', { name: 'Add' }).click();
  await expect(panel.getByRole('listitem')).toHaveText([/=H20>5/, /=J20>5/, /TRUE/]);
  // Another sheet shows its own, and the focus stays where it was.
  await page.getByRole('tab', { name: 'Plan' }).click();
  await expect(panel.getByRole('listitem')).toHaveText([/Less than 0/]);
  await page.waitForTimeout(100);
  await expect(panel.locator(':focus')).toHaveCount(0);
}); // prettier-ignore

test('makes, changes, orders and deletes conditional formats', async ({ page, engine }) => {
  const rules = () => {
    const file = join(engine.root, BOOK, 'sheets', 'plan.json');
    const plan = JSON.parse(readFileSync(file, 'utf8')) as { conditional?: Record<string, unknown>[] }; // prettier-ignore
    return (plan.conditional ?? []).map((rule) => `${String(rule.range)} ${String(rule.rule)}`);
  };
  await page.getByRole('tab', { name: 'Plan' }).click();
  await page.getByRole('grid', { name: 'Plan' }).waitFor();
  await goTo(page, 'B3:D3');
  await page.getByRole('button', { name: 'Conditional formats' }).click();
  const panel = page.getByRole('region', { name: 'Conditional formats' });
  await expect(panel.getByRole('listitem')).toHaveText(['123Less than 0B8:D8']);
  await panel.getByRole('button', { name: 'New conditional format' }).click();
  await expect(panel.getByLabel('Format', { exact: true })).toBeFocused();
  await expect(panel.getByLabel('Cells', { exact: true })).toHaveValue('B3:D3');
  await panel.getByRole('button', { name: 'Add' }).click();
  await expect(panel.getByLabel('Value', { exact: true })).toBeFocused();
  await expect(panel.getByText('Type a value.')).toBeVisible();
  await panel.getByLabel('Format', { exact: true }).selectOption('Icons');
  await panel.getByRole('radio', { name: 'Traffic lights' }).check({ force: true });
  await page.keyboard.press('Enter');
  await expect(panel.getByRole('listitem')).toHaveText([/^Icons\s*B3:D3/, /Less than 0/]);
  await expect(cell(page, 'C3')).toContainText('yellow light');
  await expect.poll(rules).toEqual(['B3:D3 icons', 'B8:D8 cell']);

  await panel.getByRole('button', { name: 'Move down: Icons, B3:D3' }).press('Enter');
  await expect(panel.getByRole('button', { name: 'Move down: Icons, B3:D3' })).toBeDisabled();
  await expect(panel.getByRole('button', { name: /^Icons/ })).toBeFocused();
  await expect.poll(rules).toEqual(['B8:D8 cell', 'B3:D3 icons']);
  // Rows that come in while a rule is open do not undo where it has gone.
  await panel.getByRole('button', { name: /^Icons/ }).click();
  await panel.getByRole('radio', { name: 'Signs' }).check({ force: true });
  await goTo(page, '2:2');
  await page.keyboard.press('Shift+F10');
  await page.getByRole('menuitem', { name: 'Insert row above' }).click();
  await expect(cell(page, 'C4')).toContainText('yellow sign');
  await expect(panel.getByLabel('Cells', { exact: true })).toHaveValue('B4:D4');
  await expect(cell(page, 'C4')).toContainText('yellow sign');
  await panel.getByRole('button', { name: 'Done' }).click();
  await expect.poll(rules).toEqual(['B9:D9 cell', 'B4:D4 icons']);

  await panel.getByRole('button', { name: 'New conditional format' }).click();
  await panel.getByLabel('Format', { exact: true }).selectOption('A formula is true');
  await panel.getByLabel('Formula', { exact: true }).fill('=SUM(');
  await page.keyboard.press('Enter');
  await expect(page.getByRole('alert')).toContainText('The formula does not read');
  await page.keyboard.press('Escape');
  await panel.getByRole('button', { name: 'Delete: Icons, B4:D4' }).click();
  await expect(cell(page, 'C4')).not.toContainText('yellow sign');
  await expect.poll(rules).toEqual(['B9:D9 cell']);
  await page.keyboard.press('Escape');
  await expect(panel).toHaveCount(0);
  await expect(page.locator('.sc-sheet :focus')).toHaveCount(1);
}); // prettier-ignore

test('whoever opens a workbook can type at once', async ({ page }) => {
  await page.reload();
  await page.getByRole('grid').waitFor();
  await expect(page.locator('.sc-sheet :focus')).toHaveCount(1);
  await page.keyboard.press('ArrowDown');
  await expect(box(page)).toHaveValue('A2');
});

test('a total takes the format of what it adds, and undo takes both back', async ({ page }) => {
  await type(page, 'H20', '$1,200.50');
  await type(page, 'H21', '$80');
  await type(page, 'H22', '=SUM(H20:H21)');
  await expect(cell(page, 'H22')).toHaveText(/^\$1,280\.50/);
  await page.keyboard.press('Control+z');
  await expect(cell(page, 'H22')).toHaveText(/empty/);
});

test('dates keep their style, and formats and colors are chosen by their look', async ({
  page,
}) => {
  await type(page, 'H20', '1/5/2027');
  await expect(cell(page, 'H20')).toHaveText(/^1\/5\/2027/);
  await type(page, 'H21', '1234.5');
  await goTo(page, 'H21');
  await page.getByRole('button', { name: /^Number format/ }).click();
  const currency = page.getByRole('menuitemradio', { name: 'Currency', exact: true });
  await expect(currency).toContainText('$1,234.50');
  await expect(page.getByRole('menuitemradio', { name: 'Date' }).last()).toContainText('3/31/');
  await currency.click();
  await expect(page.getByRole('button', { name: 'Number format: Currency' })).toBeVisible();
  await page.getByRole('button', { name: 'Fill color' }).click();
  await expect(page.getByRole('menu')).toBeFocused();
  // Down over the kit's colors into the others, along a row and to the next one.
  const swatch = (name: string) => page.getByRole('menuitemradio', { name, exact: true });
  await page.keyboard.press('End');
  await expect(page.getByRole('menuitem', { name: 'Another color' })).toBeFocused();
  await page.keyboard.press('ArrowUp');
  await expect(swatch('Dark pink')).toBeFocused();
  await page.keyboard.press('ArrowUp');
  await expect(swatch('Medium pink')).toBeFocused();
  await page.keyboard.press('ArrowLeft');
  await expect(swatch('Medium purple')).toBeFocused();
  await page.keyboard.press('Enter');
  await page.getByRole('button', { name: 'Fill color' }).click();
  await expect(page.getByRole('menuitemradio', { name: 'Medium purple' })).toBeChecked();
});

test('an error says on its cell what it means, and puts a misspelled name right', async ({
  page,
}) => {
  const card = page.getByRole('group', { name: /^Why this cell shows/ });
  await type(page, 'H20', '12');
  await type(page, 'H21', '=SUMM(H20,1)');
  await type(page, 'H22', '=H21*2');
  await type(page, 'H23', '=H20/H24');

  // Selected, and closed with Escape.
  await goTo(page, 'H23');
  await expect(card).toContainText('Divided by zero');
  await expect(card).toContainText('H24, which is empty.');
  await expect(page.locator('.sg-said')).toContainText('Divided by zero');
  // Closed with the pointer still on the cell, it stays closed when the selection moves on.
  const at = await spot(page);
  await page.mouse.move(at.x + at.width / 2, at.y + at.height / 2);
  await page.waitForTimeout(400);
  await page.keyboard.press('Escape');
  await expect(card).toBeHidden();
  await page.keyboard.press('ArrowDown');
  await page.waitForTimeout(400);
  await expect(card).toBeHidden();

  // From a cell that only passes the error on to the one where it began.
  await goTo(page, 'H22');
  await card.getByRole('button', { name: /^Go to .*H21$/ }).click();
  await goTo(page, 'H21');
  await expect(card).toContainText('There is no function called SUMM.');
  const { violations } = await new AxeBuilder({ page }).include('.sc-cell-card').analyze();
  expect(violations).toEqual([]);
  await card.getByRole('button', { name: 'Change to SUM' }).click();
  await expect(cell(page, 'H22')).toHaveText(/^26/);
  await expect(card).toBeHidden();
  await page.keyboard.press('Control+z');
  await expect(cell(page, 'H22')).toHaveText(/^#NAME\?/);
});

test('a value typed over a formula is marked, and the formula can be put back', async ({
  page,
}) => {
  const card = page.getByRole('group', { name: 'Typed over a formula' });
  for (const [i, col] of ['H', 'I', 'J'].entries()) {
    await type(page, `${col}20`, `${i + 1}`);
    await type(page, `${col}21`, `=${col}20*10`);
  }
  await type(page, 'I21', '99');
  await goTo(page, 'I21');
  await expect(card).toContainText('Filled from H21, this one would be =I20*10.');
  await goTo(page, 'H20');
  await expect(cell(page, 'I21')).toHaveText(/typed over/);
  await goTo(page, 'I21');
  await card.getByRole('button', { name: 'Put the formula back' }).click();
  await expect(card).toBeHidden();
  await goTo(page, 'H20');
  await expect(cell(page, 'I21')).toHaveText(/^20.*formula =I20\*10/);
  await expect(cell(page, 'I21')).not.toHaveText(/typed over/);
});
