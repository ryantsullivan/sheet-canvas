// What cells accept, on a real workbook: the check of what is typed, lists, and the panel that sets both.
import { expect, test as base, type Page } from '@playwright/test';
import { readFileSync } from 'node:fs';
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
/** The field over the active cell, which says what is in it. */
const field = (page: Page, name: string) =>
  page.getByRole('textbox', { name: new RegExp(`^${name},`) });
const held = async (engine: Engine, range: string) =>
  (await engine.tool<{ cells: string[] }>('read_range', { path: BOOK, range })).cells.join('\n');
const validation = (engine: Engine) => {
  const text = readFileSync(join(engine.root, BOOK, 'sheets/inputs.json'), 'utf8');
  return (JSON.parse(text) as { validation?: unknown[] }).validation ?? [];
};
const refused = (page: Page) => page.locator('.sg-help [role="alert"]');
const panel = (page: Page) => page.getByRole('region', { name: 'Data validation' });
const choices = (page: Page) => page.getByRole('listbox', { name: 'Choices' });

test.beforeEach(async ({ page, engine }) => {
  const book = await engine.tool<{ canvas: string }>('open_workbook', { path: BOOK });
  await page.goto(book.canvas);
  await page.getByRole('grid').waitFor();
});

test('a wrong entry stays open with the reason, until it is right', async ({ page, engine }) => {
  await type(page, 'B4', '30');
  await expect(refused(page)).toContainText('from 0 to 24');
  // Nothing is lost, and the next thing typed goes over it.
  const typed = page.getByRole('textbox', { name: 'Edit B4' });
  await expect(typed).toHaveValue('30');
  await expect(typed).toHaveAttribute('aria-invalid', 'true');
  await page.keyboard.type('29');
  await expect(refused(page)).toHaveCount(0);
  // Nor does a click elsewhere take it.
  await page.getByRole('tab', { name: 'Plan' }).click();
  await expect(refused(page)).toBeVisible();
  await expect(page.getByRole('grid', { name: 'Inputs' })).toBeVisible();
  await expect(typed).toBeFocused();
  // What a formula comes to is checked too, also when it was written on another sheet.
  await page.keyboard.type('=20+');
  await page.getByRole('tab', { name: 'Plan' }).click();
  await page.getByRole('grid', { name: 'Plan' }).waitFor();
  await page.keyboard.type('9');
  await page.keyboard.press('Enter');
  await expect(refused(page)).toBeVisible();
  await expect(page.getByRole('textbox', { name: 'Contents of B4' })).toHaveValue('=20+9');
  await page.keyboard.type('6.5');
  await page.keyboard.press('Enter');
  await expect(cell(page, 'B4')).toContainText('6.5');
  await expect.poll(() => held(engine, 'Inputs!B4')).toContain('6.5');
  await goTo(page, 'B4');
  await page.keyboard.type('99');
  await page.keyboard.press('Enter');
  await page.keyboard.press('Escape');
  await expect(field(page, 'B4')).toHaveAccessibleName(/^B4, 6.5/);
});

test('a list is made in the panel and chosen from in the cell', async ({ page, engine }) => {
  await goTo(page, 'F20:F22');
  await page.getByRole('button', { name: 'Data validation' }).click();
  await expect(panel(page).getByRole('button', { name: 'New validation' })).toBeFocused();
  await page.keyboard.press('Enter');
  await expect(panel(page).getByLabel('Cells', { exact: true })).toHaveValue('F20:F22');
  await panel(page).getByRole('button', { name: 'Add' }).click();
  await expect(panel(page).getByLabel('Choices, one on each line')).toBeFocused();
  await page.keyboard.type('On time\nLate\nVery late');
  await panel(page).getByRole('button', { name: 'Add' }).click();
  await expect(panel(page).getByText('On time, Late or Very late')).toBeVisible();
  await expect
    .poll(() => validation(engine))
    .toContainEqual({ range: 'F20:F22', type: 'list', values: ['On time', 'Late', 'Very late'] });
  await panel(page).getByRole('button', { name: 'Close' }).click();

  await goTo(page, 'F20');
  await page.getByRole('button', { name: 'Choose from the list for F20' }).click();
  await expect(choices(page).getByRole('option')).toHaveText(['On time', 'Late', 'Very late']);
  await choices(page).getByRole('option', { name: 'Very late' }).click();
  await expect(choices(page)).toHaveCount(0);
  await expect(field(page, 'F20')).toHaveAccessibleName('F20, Very late, has a list of choices');
  // With the keyboard: the one it holds is where the arrows start.
  await page.keyboard.press('Alt+ArrowDown');
  await expect(choices(page).getByRole('option', { name: 'Very late' })).toHaveAttribute('aria-selected', 'true'); // prettier-ignore
  await page.keyboard.press('ArrowUp');
  await page.keyboard.press('Enter');
  await expect(box(page)).toHaveValue('F20');
  await expect.poll(() => held(engine, 'Inputs!F20')).toContain('"Late"');
  // Typing offers what fits, and Enter takes it and goes on.
  await page.keyboard.press('ArrowDown');
  await page.keyboard.type('on');
  await expect(choices(page).getByRole('option')).toHaveText(['On time']);
  await page.keyboard.press('Enter');
  await expect(box(page)).toHaveValue('F22');
  await expect.poll(() => held(engine, 'Inputs!F21')).toContain('"On time"');
  await page.keyboard.type('never');
  await page.keyboard.press('Enter');
  await expect(refused(page)).toContainText('F22 takes On time, Late or Very late.');
  await page.keyboard.press('Escape');
  await expect(field(page, 'F22')).toHaveAccessibleName('F22, empty, has a list of choices');
});

test('a limit follows its cells, and is changed and deleted', async ({ page, engine }) => {
  await goTo(page, 'B4');
  await page.getByRole('button', { name: 'Data validation' }).click();
  // The one of the cell that the person is on.
  await expect(panel(page).getByLabel('Lowest')).toHaveValue('0');
  await expect(panel(page).getByLabel('Highest')).toHaveValue('24');
  await panel(page).getByLabel('Highest').fill('=B4+1');
  await panel(page).getByLabel('What to say about anything else').fill('');
  await panel(page).getByRole('button', { name: 'Done' }).click();
  await expect(panel(page).getByText('A number between 0 and B4+1')).toBeVisible();
  const kept = () => validation(engine).find((v) => (v as { type: string }).type === 'decimal');
  await expect.poll(kept).toMatchObject({ range: 'B4', to: '=B4+1' });
  await goTo(page, 'B2');
  await page.getByRole('grid').press('Shift+F10');
  await page.getByRole('menuitem', { name: 'Insert', exact: true }).click();
  await page.getByRole('menuitem', { name: 'Insert row above' }).click();
  await expect.poll(kept).toMatchObject({ range: 'B5', to: '=B5+1' });
  await panel(page).getByText('A number between 0 and B5+1').click();
  await panel(page).getByLabel('Lowest').fill('ten');
  await panel(page).getByRole('button', { name: 'Done' }).click();
  await expect(page.locator('.sc-refused')).toContainText('ten is not a number');
  await page.keyboard.press('Escape');
  await panel(page).getByText('A number between 0 and B5+1').hover();
  await panel(page)
    .getByRole('button', { name: /^Delete: a number between/ })
    .click();
  await expect.poll(kept).toBeUndefined();
  await type(page, 'B5', '300');
  await expect(cell(page, 'B5')).toContainText('300');
  await page.getByRole('button', { name: 'Undo' }).click();
  await page.getByRole('button', { name: 'Undo' }).click();
  await expect.poll(kept).toMatchObject({ range: 'B5' });
});

test('asked for again from behind another panel, it is about the cell of now', async ({ page }) => {
  const validation = page.getByRole('button', { name: /^Data validation/ }).first();
  const whatIf = page.getByRole('button', { name: 'What if' });
  const where = panel(page).getByRole('textbox', { name: 'Cells' });
  await goTo(page, 'B4');
  await validation.click();
  await expect(where).toHaveValue('B4');
  await whatIf.click();
  await expect(panel(page)).toHaveCount(0);
  await goTo(page, 'E2');
  await validation.click();
  await expect(panel(page)).toBeVisible();
  await expect(where).toHaveCount(0);

  // What was typed and could not be taken is still there, though.
  await goTo(page, 'B4');
  await whatIf.click();
  await validation.click();
  await where.fill('B4 to B5');
  await whatIf.click();
  await goTo(page, 'E2');
  await validation.click();
  await expect(where).toHaveValue('B4 to B5');
});

test('choices show their color, and checkboxes are ticked in place', async ({ page, engine }) => {
  await goTo(page, 'F20:F21');
  await page.getByRole('button', { name: 'Data validation' }).click();
  await panel(page).getByRole('button', { name: 'New validation' }).click();
  await panel(page).getByRole('button', { name: 'Add' }).click();
  await panel(page).getByLabel('Choices, one on each line').fill('Next\nDone');
  await panel(page).getByLabel('Show the choices in color').check();
  await panel(page).getByLabel('Color of Done').selectOption({ label: 'Green' });
  await panel(page).getByRole('button', { name: 'Add' }).click();
  await expect
    .poll(() => validation(engine))
    .toContainEqual(expect.objectContaining({ range: 'F20:F21', colors: expect.objectContaining({ Done: 'green' }) })); // prettier-ignore
  await panel(page).getByRole('button', { name: 'Close' }).click();
  await goTo(page, 'F20');
  await page.keyboard.press('Alt+ArrowDown');
  await expect(choices(page).locator('.sg-pill')).toHaveCount(2);
  await page.keyboard.press('Escape');

  await goTo(page, 'G20:G21');
  await page.getByRole('button', { name: 'Insert' }).click();
  await page.getByRole('menuitem', { name: 'Checkboxes' }).click();
  await expect
    .poll(() => validation(engine))
    .toContainEqual({ range: 'G20:G21', type: 'checkbox' });
  await goTo(page, 'G20');
  await expect(field(page, 'G20')).toHaveAccessibleName(/checkbox/);
  await page.keyboard.press('Space');
  await expect.poll(() => held(engine, 'Inputs!G20')).toContain('TRUE');
  await expect(field(page, 'G20')).toHaveAccessibleName(/checkbox, ticked/);
  const at = (await field(page, 'G20').boundingBox())!;
  // The box is in the middle of the cell under it, which is 96 wide.
  await page.mouse.click(at.x + 48, at.y + at.height * 1.5);
  await expect.poll(() => held(engine, 'Inputs!G21')).toContain('TRUE');
  // A click beside the box only selects the cell.
  await page.mouse.click(at.x + 6, at.y + at.height * 1.5);
  await expect(box(page)).toHaveValue('G21');
  await page.waitForTimeout(300);
  expect(await held(engine, 'Inputs!G21')).toContain('TRUE');
  await page.getByRole('button', { name: 'Undo' }).click();
  await expect.poll(() => held(engine, 'Inputs!G21')).not.toContain('TRUE');
});
