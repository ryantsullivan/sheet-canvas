// What a person meets in a workbook that they make themselves: no kit of roles, no watched outputs, more
// sheets than fit, and Claude suggesting changes to it.
import { mkdtempSync, readFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { expect, test as base, type Page } from '@playwright/test';
import { Engine } from './engine';

const BOOK = 'budget.sheet';
const test = base.extend<{ engine: Engine }>({
  // Also for the tests that only need its page.
  engine: [
    async ({ page }, run) => {
      const engine = await Engine.join(mkdtempSync(join(tmpdir(), 'sheet-own-')));
      await engine.tool('new_workbook', { path: BOOK, name: 'Budget' });
      const book = await engine.tool<{ canvas: string }>('open_workbook', { path: BOOK });
      await page.goto(book.canvas);
      await page.getByRole('button', { name: 'Start with a small budget' }).click();
      await expect(cell(page, 'B5')).toContainText('1,800');
      await run(engine);
      await engine.stop();
    },
    { auto: true },
  ],
});
const cell = (page: Page, name: string) => page.locator(`.sc-sheet [data-cell="${name}"]`);
const box = (page: Page) => page.getByRole('textbox', { name: 'Go to a cell, range or name' });
const goTo = async (page: Page, where: string) => {
  await box(page).fill(where);
  await box(page).press('Enter');
  await expect(page.locator('.sc-sheet :focus')).toHaveCount(1);
};
const type = async (page: Page, at: string, text: string) => {
  await goTo(page, at);
  await page.keyboard.type(text);
  await page.keyboard.press('Enter');
};
const command = async (page: Page, name: string) => {
  await page.keyboard.press('Control+k');
  await page.getByRole('combobox', { name: /command/i }).fill(name);
  await page.getByRole('option', { name }).first().click();
};
const suggest = async (engine: Engine, at: string, values: unknown, reason: string) => {
  const { version } = await engine.tool<{ version: string }>('open_workbook', { path: BOOK });
  return engine.tool('write_range', { path: BOOK, version, blocks: [{ at, values }], reason, mode: 'suggest' }); // prettier-ignore
};
const cells = (engine: Engine) =>
  readFileSync(join(engine.root, BOOK, 'sheets/sheet1.cells'), 'utf8');

test('a row added above a total counts in it', async ({ page }) => {
  await goTo(page, 'A5');
  await page.keyboard.press('Shift+F10');
  await page.getByRole('menuitem', { name: 'Insert', exact: true }).click();
  await page.getByRole('menuitem', { name: 'Insert row above' }).click();
  await type(page, 'A5', 'Phone');
  await type(page, 'B5', '60');
  // The active cell is a field, and shows no text of its own.
  await goTo(page, 'E1');
  await expect(cell(page, 'B6')).toContainText('1,860');
});

test('the keys stay with a chart after its panel closes, and undo takes back what was chosen there', async ({
  page,
}) => {
  await goTo(page, 'A1:B4');
  await command(page, 'Column chart of the selected cells');
  const chart = page.locator('.sg-float');
  await expect(chart).toBeFocused();
  await page.keyboard.press('Shift+F10');
  await page.getByRole('menuitem', { name: 'Change the chart' }).click();
  const panel = page.getByRole('region', { name: 'Chart', exact: true });
  const line = panel.getByRole('radio', { name: 'Line', exact: true });
  await line.click({ force: true });
  await expect(line).toBeChecked();
  await page.keyboard.press('Control+z');
  await expect(line).not.toBeChecked();
  await page.keyboard.press('Escape');
  await expect(panel).toHaveCount(0);
  await expect(chart).toBeFocused();
  await page.keyboard.press('Delete');
  await expect(chart).toHaveCount(0);
  await expect(cell(page, 'B4')).not.toHaveText(/^$|, empty/);
});

test('a suggestion names the results it changes where nobody chose outputs', async ({
  page,
  engine,
}) => {
  await suggest(engine, 'Sheet1!B2', 1300, 'The rent goes up');
  await page.getByRole('button', { name: /^Review 1\b/ }).click();
  const card = page.getByRole('article', { name: /The rent goes up/ });
  await expect(card.getByRole('table', { name: 'What it does to the outputs' })).toContainText(/Sheet1!B5.*1,?800.*1,?900/s); // prettier-ignore
});

test('a comment opens in sight below many suggestions, and the keys stay in the panel', async ({
  page,
  engine,
}) => {
  // The later ones stand higher on the sheet.
  for (const row of [4, 3, 2])
    for (const col of ['C', 'B']) await suggest(engine, `Sheet1!${col}${row}`, row, `${col}${row} is new`); // prettier-ignore
  const panel = page.getByRole('complementary', { name: 'Suggestions and comments' });
  await page.getByRole('button', { name: /^Review 6\b/ }).click();
  const cards = panel.getByRole('article', { name: /is new/ });
  await expect(cards).toHaveCount(6);
  const names = await cards.evaluateAll((all) =>
    all.map((el) => /[BC]\d/.exec(el.textContent!)?.[0]),
  );
  expect(names).toEqual(['B2', 'C2', 'B3', 'C3', 'B4', 'C4']);
  await goTo(page, 'A2');
  await page.keyboard.press('Alt+m');
  const field = panel.getByRole('textbox', { name: /^Comment on/ });
  await expect(field).toBeFocused();
  await expect(field).toBeInViewport({ ratio: 1 });
  await field.fill('Is this right?');
  await page.keyboard.press('Control+Enter');
  const thread = panel.getByRole('article', { name: /^Comment on/ });
  await expect(thread).toBeVisible();
  await thread.getByRole('button', { name: 'Resolve' }).press('Enter');
  await expect(panel.getByRole('button', { name: 'Show 1 resolved' })).toBeFocused();
});

test('a person chooses the outputs of What if', async ({ page, engine }) => {
  await goTo(page, 'B2');
  await page.getByRole('button', { name: 'What if', exact: true }).click();
  const panel = page.getByRole('complementary', { name: 'What if' });
  await panel.getByRole('button', { name: 'New scenario' }).click();
  await panel.getByRole('textbox', { name: /^Rent.* in New scenario$/ }).fill('1300');
  await page.keyboard.press('Enter');
  // Without a choice, those at the end of the calculation.
  await expect(panel).toContainText('these are the last totals');
  const total = panel.getByRole('row', { name: /B5/ });
  await expect(total).toContainText('1,900');
  await goTo(page, 'B5');
  await panel.getByRole('button', { name: 'Add B5 as an output' }).click();
  await expect(panel).not.toContainText('these are the last totals');
  await expect.poll(() => readFileSync(join(engine.root, BOOK, 'workbook.json'), 'utf8')).toContain('watched'); // prettier-ignore
  await panel.getByRole('button', { name: 'Take Sheet1!B5 off the outputs' }).click();
  await expect(panel).toContainText('these are the last totals');
  await expect(panel).toBeFocused();
});

test('text that breaks into lines makes its row higher', async ({ page, engine }) => {
  await goTo(page, 'F2');
  await page.keyboard.type('one');
  await page.keyboard.press('Alt+Enter');
  await page.keyboard.type('two');
  await page.keyboard.press('Alt+Enter');
  await page.keyboard.type('three');
  await page.keyboard.press('Enter');
  await expect.poll(() => cells(engine)).toMatch(/F2 .*style:/);
  await goTo(page, 'F2');
  const high = async () => (await page.locator('.sg-editor').boundingBox())!.height;
  await expect.poll(high).toBeGreaterThan(50);
  await page.keyboard.press('Delete');
  await expect.poll(high).toBeLessThan(30);
});

test('another sheet is one address, name or command away', async ({ page }) => {
  for (let i = 0; i < 9; i++) await page.getByRole('button', { name: 'Add a sheet' }).click();
  const tab = (name: string) => page.getByRole('tab', { name, exact: true });
  await expect(tab('Sheet10')).toHaveAttribute('aria-selected', 'true');
  await goTo(page, 'sheet1!b4');
  await expect(tab('Sheet1')).toHaveAttribute('aria-selected', 'true');
  await expect(box(page)).toHaveValue('B4');
  await goTo(page, 'Sheet7');
  await expect(tab('Sheet7')).toHaveAttribute('aria-selected', 'true');
  await box(page).fill('Nowhere!B4');
  await box(page).press('Enter');
  await expect(page.getByText('There is no cell, name or sheet like this in the workbook.')).toBeVisible(); // prettier-ignore
  await page.keyboard.press('Escape');
  await command(page, 'Go to Sheet3');
  await expect(tab('Sheet3')).toHaveAttribute('aria-selected', 'true');
  await page.getByRole('button', { name: 'All sheets' }).click();
  await page.getByRole('menuitemradio', { name: 'Sheet9' }).click();
  await expect(tab('Sheet9')).toHaveAttribute('aria-selected', 'true');
});

test('a pasted web table keeps the addresses of its links', async ({ page, engine }) => {
  await goTo(page, 'F2');
  await page.evaluate(() => {
    const data = new DataTransfer();
    data.setData('text/plain', 'Shop\tPrice');
    data.setData(
      'text/html',
      '<table><tr><td><a href="https://shop.example/tea">Shop</a></td><td><a href="/here">Price</a></td></tr></table>',
    );
    const paste = new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true }); // prettier-ignore
    document.activeElement!.dispatchEvent(paste);
  });
  await expect(cell(page, 'G2')).toContainText('Price');
  await expect.poll(() => cells(engine)).toMatch(/F2 .*link:https:\/\/shop\.example\/tea/);
  expect(cells(engine)).not.toMatch(/G2 .*link:/);
});

test('lines take a color, and text goes to the middle of a high row', async ({ page, engine }) => {
  const tool = (name: string) => page.getByRole('toolbar', { name: 'Format' }).getByRole('button', { name, exact: true }); // prettier-ignore
  const look = () => cells(engine);
  await goTo(page, 'B2');
  await tool('Borders').click();
  await page.getByRole('menuitem', { name: 'Bottom border', exact: true }).click();
  await tool('Borders').click();
  await page.getByRole('menuitemradio', { name: 'Medium red' }).click();
  await tool('Borders').click();
  await expect(page.getByRole('menuitemradio', { name: 'Medium red' })).toBeChecked();
  await page.keyboard.press('Escape');
  await tool('Alignment').click();
  await page.getByRole('menuitemradio', { name: 'Middle', exact: true }).click();
  await expect.poll(look).toContain('middle');
  const styles = () => readFileSync(join(engine.root, BOOK, 'styles.json'), 'utf8').toLowerCase();
  await expect.poll(styles).toContain('#e5626f');
});

test('a table changes as its panel does', async ({ page }) => {
  await goTo(page, 'A1');
  await page.getByRole('button', { name: 'Insert', exact: true }).click();
  await page.getByRole('menuitem', { name: /^Table/ }).click();
  const panel = page.getByRole('region', { name: 'Tables', exact: true });
  await panel.getByRole('button', { name: 'Make table' }).click();
  await panel.getByRole('listitem').getByRole('button').first().click();
  await panel.getByRole('checkbox', { name: 'Shade every other row' }).uncheck();
  await expect(page.getByRole('status').filter({ hasText: 'Table changed.' })).toHaveCount(1);
  await panel.getByRole('textbox', { name: 'Name' }).fill('Costs');
  await panel.getByRole('button', { name: 'Done' }).click();
  await expect(panel.getByRole('listitem')).toContainText('Costs');
});

test('what was said about a change goes when it is undone', async ({ page }) => {
  await goTo(page, 'A2:B2');
  await page.getByRole('button', { name: 'Merge and center' }).click();
  const said = page.getByText('The merged cell keeps only the first value.');
  await expect(said).toBeVisible();
  await page.keyboard.press('Control+z');
  await expect(said).toHaveCount(0);
});

test('looking at another kind of rule keeps what was typed for the first', async ({ page }) => {
  await goTo(page, 'B2:B4');
  await page.getByRole('button', { name: 'Conditional formats' }).click();
  const panel = page.getByRole('region', { name: 'Conditional formats' });
  const kind = panel.getByLabel('Format', { exact: true });
  await kind.selectOption('Greater than');
  await panel.getByLabel('Value', { exact: true }).fill('400');
  await panel.getByRole('button', { name: 'Add', exact: true }).click();
  await panel.getByRole('button', { name: /^Greater than 400/i }).click();
  await kind.selectOption('A color scale');
  await expect(page.getByRole('status').filter({ hasText: 'format changed' })).toHaveCount(1);
  await kind.selectOption('Greater than');
  await expect(panel.getByLabel('Value', { exact: true })).toHaveValue('400');
  // On more cells it is two, which the list has.
  await panel.getByLabel('Cells', { exact: true }).fill('B2:B4, D2:D4');
  await panel.getByRole('button', { name: 'Done' }).click();
  await expect(panel.getByRole('listitem')).toHaveText([/B2:B4/, /D2:D4/]);
});
