// What people do in a spreadsheet every day, as the best-known ones do it, on a real workbook.
import { cp, readdir, readFile } from 'node:fs/promises';
import { expect, test as base, type Page } from '@playwright/test';
import { Engine, repo } from './engine';

const BOOK = 'bike-share.sheet';
const test = base.extend<{ engine: Engine }>({
  // eslint-disable-next-line no-empty-pattern
  engine: async ({}, run) => {
    const engine = await Engine.start(`examples/${BOOK}`);
    // What the workbook's pivot reads.
    await cp(`${repo}/examples/data`, `${engine.root}/examples/data`, { recursive: true });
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
const command = async (page: Page, name: string) => {
  await page.keyboard.press('Control+k');
  await page.getByRole('combobox', { name: /command/i }).fill(name);
  await page.getByRole('option', { name }).first().click();
};
/** Types down a column from a cell. */
const type = async (page: Page, from: string, words: string[]) => {
  await goTo(page, from);
  for (const text of words) {
    await page.keyboard.type(text);
    await page.keyboard.press('Enter');
  }
};
const bar = (page: Page) => page.getByRole('textbox', { name: /^Contents of/ });
/** The cells of the sheet that a test added. */
const added = async (engine: Engine) => {
  const folder = `${engine.root}/${BOOK}/sheets`;
  const file = (await readdir(folder)).find((name) => /^sheet-.*\.cells$/.test(name));
  return file ? readFile(`${folder}/${file}`, 'utf8') : '';
};
const holds = async (page: Page, cell: string, text: string | RegExp) => {
  await goTo(page, cell);
  await expect(bar(page)).toHaveValue(text);
};
const fresh = async (page: Page) => {
  await page.getByRole('button', { name: 'Add a sheet' }).click();
  await expect(page.getByRole('tab', { selected: true })).toHaveText(/Sheet/);
};

test.beforeEach(async ({ page, engine, context }) => {
  await context.grantPermissions(['clipboard-read', 'clipboard-write']);
  const book = await engine.tool<{ canvas: string }>('open_workbook', { path: BOOK });
  await page.goto(book.canvas);
  await page.getByRole('grid').waitFor();
});

test('replacing keeps to the selected cells and leaves dates alone', async ({ page }) => {
  await fresh(page);
  await type(page, 'A1', ['HK-2', 'HK-3', '1/5/2026']);
  await type(page, 'B1', ['HK-4']);
  await goTo(page, 'A1:A3');
  await page.keyboard.press('Control+h');
  await expect(page.getByRole('checkbox', { name: 'Selected cells only' })).toBeChecked();
  await page.getByRole('textbox', { name: /^Find/ }).fill('-');
  await page.getByRole('textbox', { name: /^Replace/ }).fill('');
  await expect(page.getByText(/of 2$/)).toBeVisible();
  await page.getByRole('button', { name: 'Replace all' }).click();
  await expect(page.getByText('Replaced in 2 cells')).toBeVisible();
  await page.keyboard.press('Escape');
  await holds(page, 'A1', 'HK2');
  await holds(page, 'A3', '2026-01-05');
  await holds(page, 'B1', 'HK-4');
});

test('times and foreign money read as they were typed', async ({ page, engine }) => {
  await fresh(page);
  await type(page, 'A1', ['9:15', '17:45', '=A2-A1']);
  await holds(page, 'A1', '9:15');
  const cells = () => added(engine);
  const styles = () => readFile(`${engine.root}/${BOOK}/styles.json`, 'utf8');
  await expect.poll(styles).toContain('[h]:mm');
  await type(page, 'C1', ['€20', '€5.50', '=SUM(C1:C2)', 'x']);
  await expect.poll(cells).toMatch(/C1 +20 /);
  await expect.poll(styles).toContain('[$€] #,##0');
});

test('a look is copied by itself, and rows can become columns', async ({ page, engine }) => {
  await fresh(page);
  const cells = () => added(engine);
  await type(page, 'A1', ['1', '2', '3']);
  await goTo(page, 'A1');
  await page.keyboard.press('Control+b');
  await page.getByRole('button', { name: 'Copy formatting' }).click();
  await page.keyboard.press('ArrowDown');
  await page.keyboard.press('Enter');
  await expect.poll(cells).toMatch(/A2 +2 .*style:/);
  await expect(page.getByRole('button', { name: 'Copy formatting' })).toHaveAttribute(
    'aria-pressed',
    'false',
  );
  await goTo(page, 'A1:A3');
  await page.keyboard.press('Control+c');
  await goTo(page, 'C5');
  await command(page, 'Paste rows as columns');
  await expect.poll(cells).toMatch(/E5 +3/);
});

test('a cell gets a name in the box beside the formula bar', async ({ page }) => {
  await fresh(page);
  await type(page, 'G1', ['0.2']);
  await goTo(page, 'G1');
  await box(page).fill('TaxRate');
  await box(page).press('Enter');
  await expect(page.getByText(/TaxRate is the name of 'Sheet \d'!G1 now/)).toBeVisible();
  await expect(box(page)).toHaveValue('TaxRate');
  await type(page, 'A1', ['=TaxRate*10']);
  await holds(page, 'A1', '=TaxRate*10');

  // The list has every name of the workbook, and changes one.
  await command(page, 'Names of cells');
  const panel = page.getByRole('region', { name: 'Names' });
  await expect(panel.getByRole('button', { name: /TotalProfit/ }).first()).toBeVisible();
  await panel.locator('[data-name="TaxRate"]').click();
  await panel.getByRole('textbox', { name: 'Name' }).fill('Vat');
  await panel.getByRole('button', { name: 'Save' }).click();
  await holds(page, 'A1', '=Vat*10');
  await expect(box(page)).toHaveValue('A1');
});

test('a sheet prints as pages, without the page around it', async ({ page }) => {
  await fresh(page);
  await goTo(page, 'A1');
  await page.evaluate(() =>
    navigator.clipboard.writeText(Array.from({ length: 120 }, (_, i) => `Row ${i + 1}`).join('\n')),
  );
  await page.keyboard.press('Control+v');
  await holds(page, 'A120', 'Row 120');
  await page.evaluate(() => dispatchEvent(new Event('beforeprint')));
  await page.emulateMedia({ media: 'print' });
  await expect(page.locator('.sc-print-page')).toHaveCount(4);
  await expect(page.locator('.sc-print text').filter({ hasText: /^Row 120$/ })).toBeVisible();
  await expect(page.getByText('Page 4 of 4')).toBeVisible();
  await expect(page.getByRole('tablist')).toBeHidden();
  await page.emulateMedia({ media: null });
  await page.evaluate(() => dispatchEvent(new Event('afterprint')));
  await expect(page.locator('.sc-print')).toHaveCount(0);

  // Only what is selected, when that is asked for.
  await page.evaluate(() => {
    window.print = () => dispatchEvent(new Event('beforeprint'));
  });
  await goTo(page, 'A3:A4');
  await command(page, 'Print selected cells');
  await expect(page.locator('.sc-print text')).toHaveText(['Row 3', 'Row 4']);
});

test('what the workbook refuses is not said to be done', async ({ page }) => {
  await goTo(page, 'Summary!E4');
  await expect(page.getByRole('tab', { name: 'Summary' })).toHaveAttribute('aria-selected', 'true');
  await command(page, 'Delete row');
  await expect(page.getByText(/RidesByMonth/).first()).toBeVisible();
  await expect(page.getByText(/^Deleted/)).toHaveCount(0);
});

test('keys go to the cells after a command from the button', async ({ page }) => {
  await fresh(page);
  await goTo(page, 'B2');
  await page.getByRole('button', { name: 'View', exact: true }).click();
  await page.getByRole('menuitem', { name: 'Command menu' }).click();
  await page.getByRole('combobox', { name: /command/i }).fill('Bold');
  await page.getByRole('option', { name: /^Bold/ }).first().click();
  await expect(page.locator('.sc-sheet :focus')).toHaveCount(1);
  await page.keyboard.type('here');
  await page.keyboard.press('Enter');
  await holds(page, 'B2', 'here');
});
