import { AxeBuilder } from '@axe-core/playwright';
import { expect, test, type Page } from '@playwright/test';
import type { MockWorkbook } from '../mock/MockWorkbook';

declare global {
  interface Window {
    workbook: MockWorkbook;
  }
}

const open = async (page: Page, query = '') => {
  await page.goto(`/?${query}`);
  await page.getByRole('grid').waitFor();
};
const tab = (page: Page, name: string) => page.getByRole('tab', { name });
const names = (page: Page) => page.getByRole('tab').allInnerTexts();
const box = (page: Page) => page.getByRole('textbox', { name: 'Go to a cell, range or name' });
const goTo = async (page: Page, where: string) => {
  await box(page).fill(where);
  await box(page).press('Enter');
};
const clickSheet = async (page: Page) => {
  const { x, y } = (await page.locator('.sc-sheet').boundingBox())!;
  await page.mouse.click(x + 400, y + 200);
};
const option = async (page: Page, name: string) => {
  await page.getByRole('button', { name: 'Sheet options' }).click();
  await page.getByRole('menuitem', { name }).click();
  // It fades out, and a click on its button in that moment would not open it again.
  await expect(page.getByRole('menu')).toHaveCount(0);
};

test('moves between sheets, and keeps each one’s place', async ({ page }) => {
  await open(page);
  await goTo(page, 'C12');
  await tab(page, 'Bookings').click();
  await expect(page.getByRole('grid', { name: 'Bookings' })).toBeVisible();
  await expect(box(page)).toHaveValue('A1');
  // A click on a tab is followed by typing into the sheet.
  await page.keyboard.press('ArrowDown');
  await expect(box(page)).toHaveValue('A2');
  await page.keyboard.press('Control+Alt+PageUp');
  await expect(box(page)).toHaveValue('C12');
  await page.keyboard.press('Control+Alt+PageDown');
  await page.keyboard.press('Control+Alt+PageUp');
  await expect(box(page)).toHaveValue('C12');
  // With the arrows, the focus stays on the tabs.
  await tab(page, 'Plan').focus();
  await page.keyboard.press('ArrowRight');
  await page.keyboard.press('ArrowRight');
  await expect(tab(page, 'Styles')).toBeFocused();
  await expect(page.getByRole('grid', { name: 'Styles' })).toBeVisible();
});

test('adds, renames, moves, hides and deletes sheets, and undoes it', async ({ page }) => {
  await open(page);
  await page.getByRole('button', { name: 'Add a sheet' }).click();
  await expect.poll(() => names(page)).toEqual(['Plan', 'Sheet 4', 'Bookings', 'Styles']);
  await page.keyboard.type('12');
  await page.keyboard.press('Enter');
  await expect(box(page)).toHaveValue('A2');

  await tab(page, 'Sheet 4').dblclick();
  const field = page.getByRole('textbox', { name: 'New name for Sheet 4' });
  await field.fill('plan');
  await expect(page.getByText('Another sheet has this name.')).toBeVisible();
  await field.press('Enter');
  await field.fill('Costs');
  await field.press('Enter');
  await expect(tab(page, 'Costs')).toBeFocused();

  await option(page, 'Move right');
  await expect.poll(() => names(page)).toEqual(['Plan', 'Bookings', 'Costs', 'Styles']);
  await option(page, 'Hide');
  await expect.poll(() => names(page)).toEqual(['Plan', 'Bookings', 'Styles']);
  await expect(tab(page, 'Styles')).toHaveAttribute('aria-selected', 'true');
  await option(page, 'Show Costs');
  await expect(tab(page, 'Costs')).toHaveAttribute('aria-selected', 'true');
  await option(page, 'Delete');
  await expect.poll(() => names(page)).toEqual(['Plan', 'Bookings', 'Styles']);
  await page.getByRole('button', { name: 'Undo' }).click();
  await expect.poll(() => names(page)).toEqual(['Plan', 'Bookings', 'Costs', 'Styles']);
});

test('says what the selected cells come to, and tells AI where they are', async ({ page }) => {
  await open(page);
  await goTo(page, 'B12:C12');
  const summary = page.locator('.sc-summary');
  await expect(summary).toContainText('Count2');
  await expect(summary).toContainText('Sum1,626,560');
  await expect
    .poll(() => page.evaluate(() => window.workbook.place))
    .toEqual({
      sheet: 'plan',
      ranges: [{ top: 12, left: 2, bottom: 12, right: 3 }],
      cell: { row: 12, col: 2 },
    });
  await goTo(page, 'B12');
  await expect(summary).toBeHidden();
});

test('shows where AI is, and goes there', async ({ page }) => {
  await open(page);
  await page.evaluate(() =>
    window.workbook.set({
      claude: {
        status: 'Checking the totals',
        sheet: 'bookings',
        range: { top: 900, left: 8, bottom: 910, right: 8 },
      },
    }),
  );
  await expect(page.getByText('Checking the totals')).toBeVisible();
  await expect(page.getByRole('tab', { name: /Bookings.*the AI is working here/ })).toBeVisible();
  await page.getByRole('button', { name: 'Show me' }).click();
  await expect(page.locator('[data-cell="H900"]')).toContainText('the AI is working here');
});

test('keeps what is being typed while the engine is away', async ({ page }) => {
  await open(page);
  await goTo(page, 'H5');
  await page.keyboard.type('half a thou');
  await page.evaluate(() => window.workbook.set({ connection: 'offline' }));
  await expect(page.getByText('The canvas has stopped.')).toBeVisible();
  await page.keyboard.type('ght');
  await page.keyboard.press('Enter');
  expect(await page.evaluate(() => window.workbook.sheet('plan').input(5, 8))).toBe(
    'half a thought',
  );
});

test('leaves the focus where the person put it', async ({ page }) => {
  await open(page);
  // A click on the sheet ends a rename, and the typing goes into the cell.
  await tab(page, 'Plan').dblclick();
  await page.keyboard.type('Costs');
  await clickSheet(page);
  await page.waitForTimeout(100);
  await page.keyboard.type('12');
  await page.keyboard.press('Enter');
  await expect(tab(page, 'Costs')).toBeVisible();
  expect(await page.evaluate(() => window.workbook.getState().canUndo)).toBe(true);
  // Something else changing does not end a rename.
  await tab(page, 'Costs').dblclick();
  await page.keyboard.type('Co');
  await page.evaluate(() => window.workbook.set({ claude: { status: 'Reading' } }));
  await page.keyboard.type('st');
  await page.keyboard.press('Enter');
  await expect(tab(page, 'Cost')).toBeFocused();
  // A sheet that goes away while it is renamed leaves the tabs whole, and the keyboard in the sheet.
  await tab(page, 'Bookings').dblclick();
  await page.evaluate(() => window.workbook.apply({ type: 'remove', id: 'bookings' }));
  await expect(tab(page, 'Styles')).toHaveAttribute('aria-selected', 'true');
  await page.keyboard.press('ArrowDown');
  await expect(box(page)).toHaveValue('A2');
});

test('undoes from anywhere, and shows the sheet it changed', async ({ page }) => {
  await open(page);
  await goTo(page, 'H5');
  await page.keyboard.type('500');
  await option(page, 'Hide');
  // A menu does what was chosen just after it has closed.
  await expect
    .poll(() => page.evaluate(() => window.workbook.sheet('plan').input(5, 8)))
    .toBe('500');
  await page.keyboard.press('Control+z');
  await expect(page.getByRole('grid', { name: 'Plan' })).toBeVisible();
  await tab(page, 'Bookings').click();
  await page.keyboard.press('Control+z');
  await expect(page.getByRole('grid', { name: 'Plan' })).toBeVisible();
  expect(await page.evaluate(() => window.workbook.sheet('plan').input(5, 8))).toBe('');
});

test('keeps a name being typed when the page fails', async ({ page }) => {
  await open(page);
  await tab(page, 'Plan').dblclick();
  await page.keyboard.type('Costs');
  await page.evaluate(() => window.workbook.set({ stopped: true }));
  await page.keyboard.press('Enter');
  const field = page.getByRole('textbox', { name: 'New name for Plan' });
  await expect(field).toHaveValue('Costs');
  await clickSheet(page);
  await expect(field).toHaveValue('Costs');
  await page.evaluate(() => window.workbook.set({ stopped: false }));
  await expect(tab(page, 'Costs')).toBeVisible();
});

test('offers to go to AI only where the person can go', async ({ page }) => {
  await open(page);
  const range = { top: 2, left: 2, bottom: 2, right: 2 };
  await page.evaluate((range) => {
    window.workbook.apply({ type: 'hide', id: 'bookings', hidden: true });
    window.workbook.set({ claude: { status: 'Reading', sheet: 'bookings', range } });
  }, range);
  await expect(page.getByText('Reading')).toBeVisible();
  await expect(page.getByRole('button', { name: 'Show me' })).toBeHidden();
});

test('formats cells from the toolbar and the keyboard', async ({ page }) => {
  await open(page);
  const cell = () => page.evaluate(() => window.workbook.sheet('plan').cell(4, 2));
  const tool = (name: string | RegExp) => page.getByRole('toolbar').getByRole('button', { name });
  const choose = async (menu: RegExp, name: string) => {
    await tool(menu).click();
    await page.getByRole('menuitemradio', { name, exact: true }).click();
    // The keyboard is back in the sheet once the menu is gone.
    await expect(page.getByRole('menu')).toHaveCount(0);
    await expect(page.locator('.sc-sheet :focus')).toHaveCount(1);
  };
  await goTo(page, 'B4');
  await expect(tool('Cell style: Input')).toBeVisible();
  await choose(/^Number format/, 'Currency');
  await expect(tool('Number format: Currency')).toBeVisible();
  expect(await cell()).toMatchObject({ text: '$18,400.00', format: '$#,##0.00' });
  // The focus is back in the sheet after a menu, and never left it for a button.
  await page.keyboard.press('Control+b');
  await expect(tool('Bold')).toHaveAttribute('aria-pressed', 'true');
  await tool('Fewer decimals').click();
  await page.keyboard.press('Control+i');
  await choose(/^Fill/, 'Highlight');
  expect(await cell()).toMatchObject({
    text: '$18,400.0',
    style: { bold: true, italic: true, fill: 'highlight' },
  });
  await tool('Clear formatting').click();
  expect((await cell())?.style).toBeUndefined();
  await page.keyboard.press('Control+z');
  expect((await cell())?.style).toBeDefined();
  await choose(/^Cell style/, 'Output');
  expect((await cell())?.role).toBe('output');
  await page.keyboard.press('Control+Shift+Digit5');
  expect((await cell())?.format).toBe('0%');

  // Typed text counts for the decimals, and a plain active cell does not hide what others have.
  await goTo(page, 'H4');
  await page.keyboard.type('12.345');
  await tool('More decimals').click();
  const text = (row: number) =>
    page.evaluate((row) => window.workbook.sheet('plan').cell(row, 8), row);
  expect((await text(4))?.text).toBe('12.3450');
  await choose(/^Number format/, 'Staff');
  expect((await text(4))?.text).toBe('12 staff');
  await goTo(page, 'H5');
  await page.keyboard.press('Control+b');
  await goTo(page, 'H4:H5');
  await tool('Clear formatting').click();
  expect((await text(5))?.style).toBeUndefined();

  // One stop for Tab, and arrows between the tools.
  await tool(/^Cell style/).focus();
  await page.keyboard.press('ArrowLeft');
  await expect(tool('Find')).toBeFocused();
  await page.keyboard.press('Home');
  await page.keyboard.press('ArrowRight');
  await expect(tool(/^Number format/)).toBeFocused();
  await page.evaluate(() => window.workbook.set({ stopped: true }));
  await expect(tool('Bold')).toBeDisabled();
});

test('points at cells on other sheets while a formula is typed', async ({ page }) => {
  await open(page);
  const field = page.getByRole('textbox', { name: 'Contents of H5' });
  const input = () => page.evaluate(() => window.workbook.sheet('plan').input(5, 8));
  await goTo(page, 'H5');
  await page.keyboard.type('=SUM(');
  await tab(page, 'Bookings').click();
  await expect(page.getByRole('grid', { name: 'Bookings' })).toBeVisible();
  await expect(field).toBeFocused();
  await clickSheet(page);
  await expect(field).toHaveValue(/^=SUM\(Bookings![A-Z]\d+$/);
  await page.keyboard.press('Shift+ArrowDown');
  await expect(field).toHaveValue(/^=SUM\(Bookings![A-Z]\d+:[A-Z]\d+$/);
  // Another tab replaces the reference being pointed at, and its own tab writes a plain one.
  await page.keyboard.press('Control+Alt+PageDown');
  await expect(page.getByRole('grid', { name: 'Styles' })).toBeVisible();
  await clickSheet(page);
  await expect(field).toHaveValue(/^=SUM\(Styles![A-Z]\d+$/);
  await expect(page.getByRole('button', { name: 'Add a sheet' })).toBeDisabled();
  await page.keyboard.press('Enter');
  await expect(page.getByRole('grid', { name: 'Plan' })).toBeVisible();
  await expect(box(page)).toHaveValue('H6');
  expect(await input()).toMatch(/^=SUM\(Styles![A-Z]\d+\)$/);
  await page.keyboard.type('4');
  await page.keyboard.press('Enter');
  await expect(box(page)).toHaveValue('H7');
  // Escape gives it up, and comes back too.
  await page.keyboard.type('=');
  await tab(page, 'Styles').click();
  await clickSheet(page);
  await page.keyboard.press('Escape');
  await expect(page.getByRole('grid', { name: 'Plan' })).toBeVisible();
  await expect(box(page)).toHaveValue('H7');
  expect(await page.evaluate(() => window.workbook.sheet('plan').input(7, 8))).toBe('');
});

test('leaves the sheet it points at alone', async ({ page }) => {
  await open(page);
  const field = page.getByRole('textbox', { name: 'Contents of H5' });
  await goTo(page, 'H5');
  // The caret stays between the brackets on the way to the other sheet.
  await page.keyboard.press('Alt+=');
  await expect(page.getByRole('textbox', { name: 'Edit H5' })).toHaveValue('=SUM()');
  await tab(page, 'Bookings').dblclick();
  await expect(field).toBeFocused();
  await clickSheet(page);
  await expect(field).toHaveValue(/^=SUM\(Bookings![A-Z]\d+\)$/);
  const before = await page.evaluate(() => window.workbook.sheet('bookings').input(1, 1));
  await page.locator('.sc-sheet textarea').focus();
  await page.keyboard.press('Delete');
  await page.keyboard.type('+1');
  await expect(field).toBeFocused();
  await expect(field).toHaveValue(/\+1/);
  expect(await page.evaluate(() => window.workbook.sheet('bookings').input(1, 1))).toBe(before);
  // The formula's own sheet goes away, and the one that shows stays.
  await tab(page, 'Styles').click();
  await expect(page.getByRole('grid', { name: 'Styles' })).toBeVisible();
  await page.evaluate(() => window.workbook.apply({ type: 'remove', id: 'plan' }));
  await expect(tab(page, 'Plan')).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Add a sheet' })).toBeEnabled();
  await expect(page.getByRole('grid', { name: 'Styles' })).toBeVisible();
});

test('inserts, deletes and hides rows from the menu of a right click', async ({ page }) => {
  await open(page);
  const input = (row: number, col: number) =>
    page.evaluate(([row, col]) => window.workbook.sheet('plan').input(row!, col!), [row, col]);
  const choose = async (name: string) => {
    await page.getByRole('menuitem', { name }).click();
    await expect(page.getByRole('menu')).toHaveCount(0);
    await expect(page.locator('.sc-sheet :focus')).toHaveCount(1);
  };
  const { x, y } = (await page.locator('.sc-sheet').boundingBox())!;
  const revenue = await input(12, 2);
  // On a row's number, the whole row is selected, and only rows are offered.
  await page.mouse.click(x + 15, y + 24 * 4 + 10, { button: 'right' });
  await expect(box(page)).toHaveValue('4:4');
  await expect(page.getByRole('menuitem', { name: /column/ })).toHaveCount(0);
  await choose('Insert row above');
  expect(await input(5, 1)).toBe('Rentals in the first year');
  expect(await input(13, 2)).not.toBe(revenue);
  // A click on another field only closes the menu. The next one goes to the field.
  await page.keyboard.press('Shift+F10');
  await expect(page.getByRole('menu')).toBeVisible();
  await box(page).click();
  await expect(page.getByRole('menu')).toHaveCount(0);
  await expect(page.locator('.sc-sheet .sg-input-field')).toBeFocused();
  await box(page).click();
  await expect(box(page)).toBeFocused();
  await page.keyboard.press('Escape');
  // Without the focus back in the sheet, the menu would close again at once.
  await expect(page.locator('.sc-sheet :focus')).toHaveCount(1);
  // The keyboard opens it too, on the selected cells.
  await page.keyboard.press('Shift+F10');
  await choose('Delete row');
  expect(await input(12, 2)).toBe(revenue);
  await goTo(page, 'B5:B6');
  await page.keyboard.press('Shift+F10');
  await page.getByRole('menuitem', { name: 'Hide and group', exact: true }).click();
  await choose('Hide 2 rows');
  await goTo(page, 'A4:A8');
  await page.keyboard.press('Shift+F10');
  await expect(page.getByRole('menu')).toBeVisible();
  await page.waitForTimeout(300);
  const axe = new AxeBuilder({ page }).disableRules('region');
  expect((await axe.analyze()).violations).toEqual([]);
  await page.getByRole('menuitem', { name: 'Hide and group', exact: true }).click();
  await choose('Show hidden rows');
  expect(await page.evaluate(() => window.workbook.sheet('plan').rows().exceptions.has(5))).toBe(
    false,
  );
});

test('cuts, copies and pastes from the menu of a right click', async ({ page }) => {
  await open(page);
  const input = (row: number, col: number) =>
    page.evaluate(([row, col]) => window.workbook.sheet('plan').input(row!, col!), [row, col]);
  const choose = async (name: string) => {
    await expect(page.locator('.sc-sheet :focus')).toHaveCount(1);
    await page.keyboard.press('Shift+F10');
    // The name has the keys too.
    await page.getByRole('menuitem', { name: new RegExp(`^${name}($| Control)`) }).click();
    await expect(page.locator('.sc-sheet :focus')).toHaveCount(1);
  };
  const formula = await input(12, 2);
  expect(formula).toMatch(/^=/);
  await goTo(page, 'B12');
  await choose('Copy');
  await goTo(page, 'F30');
  await choose('Paste');
  await expect.poll(() => input(30, 6)).toMatch(/^=/);
  await goTo(page, 'G30');
  await choose('Paste values only');
  await expect.poll(() => input(30, 7)).toMatch(/^[\d.,$]+$/);
  await goTo(page, 'F30');
  await choose('Cut');
  await goTo(page, 'F32');
  await choose('Paste');
  await expect.poll(() => input(32, 6)).toMatch(/^=/);
  expect(await input(30, 6)).toBe('');
});

test('pastes nothing over cells when the clipboard has none, or the person went on', async ({
  page,
}) => {
  await open(page);
  const input = () => page.evaluate(() => window.workbook.sheet('plan').input(12, 2));
  const before = await input();
  const paste = async () => {
    await goTo(page, 'B12');
    await expect(page.locator('.sc-sheet :focus')).toHaveCount(1);
    await page.keyboard.press('Shift+F10');
    await page.getByRole('menuitem', { name: /^Paste Control/ }).click();
  };
  await page.evaluate(() => {
    const picture = new Blob(['<img src="x">'], { type: 'text/html' });
    navigator.clipboard.read = () => Promise.resolve([new ClipboardItem({ 'text/html': picture })]);
  });
  await paste();
  await expect(
    page.getByText('There is nothing on the clipboard that cells can hold.'),
  ).toBeVisible();
  expect(await input()).toBe(before);
  await page.evaluate(() => {
    const words = new Blob(['late'], { type: 'text/plain' });
    navigator.clipboard.read = () =>
      new Promise((done) =>
        Object.assign(window, { allow: () => done([new ClipboardItem({ 'text/plain': words })]) }),
      );
  });
  await paste();
  await page.waitForFunction(() => 'allow' in window);
  await goTo(page, 'F10');
  await page.evaluate(() => (window as unknown as { allow: () => void }).allow());
  await expect(page.getByText('Other cells were chosen before the paste was ready.')).toBeVisible();
  expect(await page.evaluate(() => window.workbook.sheet('plan').input(10, 6))).not.toBe('late');
});

test('says so when the browser keeps the clipboard to itself', async ({ page }) => {
  await open(page);
  await page.evaluate(() => {
    navigator.clipboard.read = () => Promise.reject(new Error('no'));
  });
  await goTo(page, 'B12');
  await expect(page.locator('.sc-sheet :focus')).toHaveCount(1);
  await page.keyboard.press('Shift+F10');
  await page.getByRole('menuitem', { name: /^Paste Control/ }).click();
  await expect(page.getByText('Use the keys for paste.')).toBeVisible();
});

test('a right click on a tab opens its sheet and its menu', async ({ page }) => {
  await open(page);
  await tab(page, 'Bookings').click({ button: 'right' });
  await expect(tab(page, 'Bookings')).toHaveAttribute('aria-selected', 'true');
  const menu = page.getByRole('menu', { name: 'Sheet options' });
  await expect(menu).toBeVisible();
  await page.waitForTimeout(300);
  const axe = new AxeBuilder({ page }).disableRules('region');
  expect((await axe.analyze()).violations).toEqual([]);
  await menu.getByRole('menuitem', { name: 'Move left' }).click();
  await expect.poll(() => names(page)).toEqual(['Bookings', 'Plan', 'Styles']);
  await expect(tab(page, 'Bookings')).toBeFocused();
  // The keyboard opens it too, and the field of a new name takes the focus from it.
  await page.keyboard.press('Shift+F10');
  await menu.getByRole('menuitem', { name: 'Rename' }).click();
  await expect(page.getByRole('textbox', { name: 'New name for Bookings' })).toBeFocused();
  await page.keyboard.type('Trips');
  await page.keyboard.press('Enter');
  await expect(tab(page, 'Trips')).toBeFocused();
});

test('a right click beside the sheet has the menu of the page', async ({ page }) => {
  await open(page);
  await goTo(page, 'B2');
  await page.keyboard.type('5');
  await page.keyboard.press('Enter');
  await page.getByText('Saved', { exact: true }).click({ button: 'right' });
  const menu = page.getByRole('menu', { name: 'This page' });
  await expect(menu.getByRole('menuitem', { name: /^Redo/ })).toBeDisabled();
  await menu.getByRole('menuitem', { name: /^Undo/ }).click();
  await expect
    .poll(() => page.evaluate(() => window.workbook.sheet('plan').input(2, 2)))
    .not.toBe('5');
  await page.getByText('Saved', { exact: true }).click({ button: 'right' });
  await menu.getByRole('menuitem', { name: /^Find/ }).click();
  await expect(page.getByRole('textbox', { name: 'Find', exact: true })).toBeFocused();
});

test('merges cells from the toolbar and splits them from the menu', async ({ page }) => {
  await open(page);
  await goTo(page, 'A5:C6');
  const tool = page.getByRole('button', { name: 'More ways to merge' });
  await tool.click();
  await expect(page.getByText('A merged cell keeps only the first value')).toBeVisible();
  await page.getByRole('menuitem', { name: 'Merge and center' }).click();
  await expect(page.getByRole('menu')).toHaveCount(0);
  // One cell to a screen reader too, wherever in it the person clicks.
  const merged = page.locator('[data-cell="A5"]');
  await expect(merged).toHaveAttribute('aria-colspan', '3');
  await expect(merged).toHaveAttribute('aria-rowspan', '2');
  await expect(page.locator('[data-cell="B6"]')).toHaveCount(0);
  await goTo(page, 'E9');
  const { x, y } = (await page.locator('.sg-canvas').boundingBox())!;
  await page.mouse.click(x + 40 + 220 + 96 + 40, y + 24 * 6 + 10);
  await expect(box(page)).toHaveValue('A5');
  await page.keyboard.press('Shift+F10');
  await page.getByRole('menuitem', { name: 'Unmerge cells' }).click();
  await expect(page.locator('[data-cell="B6"]')).toHaveCount(1);
});

test('draws borders and sets the text size from the toolbar', async ({ page }) => {
  await open(page);
  const style = () => page.evaluate(() => window.workbook.sheet('plan').cell(18, 5)?.style ?? null);
  await goTo(page, 'E18');
  await page.getByRole('button', { name: 'Borders' }).click();
  await page.getByRole('menuitem', { name: 'Top and double bottom border' }).click();
  expect(await style()).toEqual({ border: { top: { line: 'thin' }, bottom: { line: 'double' } } });
  await expect(page.getByRole('menu')).toHaveCount(0);
  await page.getByRole('button', { name: 'Text size: 10' }).click();
  await page.getByRole('menuitemradio', { name: '18' }).click();
  await expect(page.getByRole('button', { name: 'Text size: 18' })).toBeVisible();
  // The keyboard is back in the sheet.
  await expect(page.locator('.sc-sheet :focus')).toHaveCount(1);
  await page.keyboard.press('Control+Shift+_');
  expect(await style()).toEqual({ size: 18 });
  // Text on more lines gets the height of them all.
  const height = await page.evaluate(() => {
    const sheet = window.workbook.sheet('plan');
    const ranges = [{ top: 18, left: 5, bottom: 18, right: 5 }];
    sheet.apply([
      { type: 'set', cells: [{ row: 18, col: 5, input: 'Kayaks for hire by the hour' }] },
      { type: 'look', ranges, style: { wrap: true } },
    ]);
    return sheet.rows().exceptions.get(18)!;
  });
  await page.getByRole('button', { name: 'Text size: 18' }).click();
  await page.getByRole('menuitemradio', { name: '20' }).click();
  await expect
    .poll(() => page.evaluate(() => window.workbook.sheet('plan').rows().exceptions.get(18)))
    .toBeGreaterThan(height * 2);
});

test('finds text on the sheet and replaces it', async ({ page }) => {
  await open(page);
  const input = (row: number, col: number) =>
    page.evaluate(([row, col]) => window.workbook.sheet('plan').input(row!, col!), [row, col]);
  await goTo(page, 'A1');
  await expect(page.locator('.sc-sheet :focus')).toHaveCount(1);
  await page.keyboard.press('Control+f');
  const bar = page.getByRole('search');
  const find = bar.getByRole('textbox', { name: 'Find' });
  await expect(find).toBeFocused();
  await page.keyboard.type('fixed costs');
  await expect(bar.getByRole('status')).toHaveText('1 of 2');
  await expect(box(page)).toHaveValue('A8');
  await page.keyboard.press('Enter');
  await expect(bar.getByRole('status')).toHaveText('2 of 2');
  await page.keyboard.press('Enter');
  await expect(box(page)).toHaveValue('A8');
  await expect(find).toBeFocused();
  await page.keyboard.press('Control+h');
  await bar.getByRole('textbox', { name: 'Replace with' }).fill('Overheads');
  await bar.getByRole('button', { name: 'Replace', exact: true }).click();
  expect([await input(8, 1), await input(14, 1)]).toEqual(['Overheads', 'Fixed costs']);
  await expect(box(page)).toHaveValue('A14');
  await bar.getByRole('button', { name: 'Replace all' }).click();
  await expect(bar.getByRole('status')).toHaveText('Replaced in 1 cell');
  expect(await input(14, 1)).toBe('Overheads');
  const axe = new AxeBuilder({ page }).disableRules('region');
  expect((await axe.analyze()).violations).toEqual([]);
  // It goes on with the same text on another sheet, and does not hold up a large one.
  await find.fill('HK-004999');
  await expect(bar.getByRole('status')).toHaveText('Nothing found');
  await page.getByRole('tab', { name: 'Bookings' }).click();
  await expect(bar.getByRole('status')).toHaveText('1 found', { timeout: 15_000 });
  await page.getByRole('button', { name: 'Next match' }).click();
  await expect(box(page)).toHaveValue('A5000');
  await find.focus();
  // Escape closes it, and the keyboard is back in the sheet.
  await page.keyboard.press('Escape');
  await expect(bar).toHaveCount(0);
  await expect(page.locator('.sc-sheet :focus')).toHaveCount(1);
});

test('finds and replaces on all sheets', async ({ page }) => {
  await open(page);
  const places = [['plan', 30, 1], ['bookings', 9, 2], ['bookings', 4000, 2], ['styles', 5, 3]] as const; // prettier-ignore
  await page.evaluate((places) => {
    for (const [id, row, col] of places)
      window.workbook.sheet(id).apply([{ type: 'set', cells: [{ row, col, input: 'Old pier' }] }]);
  }, places);
  const inputs = () =>
    page.evaluate((places) => places.map(([id, row, col]) => window.workbook.sheet(id).input(row, col)), places); // prettier-ignore
  const at = async (sheet: string, cell: string) => {
    await expect(page.getByRole('grid', { name: sheet })).toBeVisible();
    await expect(box(page)).toHaveValue(cell);
  };
  await tab(page, 'Bookings').click();
  await goTo(page, 'A100');
  await page.keyboard.press('Control+f');
  const bar = page.getByRole('search');
  const [find, status] = [bar.getByRole('textbox', { name: 'Find' }), bar.getByRole('status')];
  await page.keyboard.type('old pier');
  await expect(status).toHaveText('2 of 2');
  await goTo(page, 'A4500');
  await bar.getByRole('checkbox', { name: 'All sheets' }).check();
  // From where the person was, over the end of the sheet and on to the next.
  await expect(status).toHaveText('4 of 4');
  await at('Styles', 'C5');
  await find.press('Enter');
  await expect(status).toHaveText('1 of 4');
  await at('Plan', 'A30');
  await find.press('Shift+Enter');
  await at('Styles', 'C5');
  await expect(find).toBeFocused();
  // A cell that comes into view on a sheet opened just now.
  await find.press('Shift+Enter');
  await at('Bookings', 'B4000');
  await expect(page.locator('.sc-sheet [data-cell="B4000"]')).toBeAttached();
  await page.keyboard.press('Control+h');
  await bar.getByRole('textbox', { name: 'Replace with' }).fill('New pier');
  await bar.getByRole('button', { name: 'Replace', exact: true }).click();
  await at('Styles', 'C5');
  expect(await inputs()).toEqual(['Old pier', 'Old pier', 'New pier', 'Old pier']);
  await bar.getByRole('button', { name: 'Replace all' }).click();
  await expect(status).toHaveText('Replaced in 3 cells on 3 sheets');
  expect(await inputs()).toEqual(Array(4).fill('New pier'));
  await page.getByRole('button', { name: 'Undo' }).click();
  expect(await inputs()).toEqual(['Old pier', 'Old pier', 'New pier', 'Old pier']);
  await expect(page.getByRole('grid', { name: 'Plan' })).toBeVisible();
  // Half a formula, typed on another sheet, keeps the page and the keyboard where they are.
  await goTo(page, 'E40');
  await page.keyboard.type('=1+');
  await tab(page, 'Bookings').click();
  await find.focus();
  await find.press('Shift+Enter');
  await expect(find).toBeFocused();
  await expect(page.getByRole('grid', { name: 'Bookings' })).toBeVisible();
  await tab(page, 'Plan').click();
  await page.keyboard.press('Escape');
  // A hidden sheet is left out.
  await page.evaluate(() => window.workbook.apply({ type: 'hide', id: 'styles', hidden: true }));
  await expect(status).toHaveText(/2( found)?$/);
  expect((await new AxeBuilder({ page }).disableRules('region').analyze()).violations).toEqual([]);
});

test('a longer search on all sheets still begins where the person was', async ({ page }) => {
  await open(page, 'rows=100000');
  await page.evaluate(() => {
    const put = (id: string, row: number, input: string) =>
      window.workbook.sheet(id).apply([{ type: 'set', cells: [{ row, col: 2, input }] }]);
    put('bookings', 90_000, 'quay north');
    put('styles', 5, 'quay south, quay north');
  });
  await tab(page, 'Bookings').click();
  await goTo(page, 'A100');
  await page.keyboard.press('Control+f');
  const bar = page.getByRole('search');
  const [find, status] = [bar.getByRole('textbox', { name: 'Find' }), bar.getByRole('status')];
  await bar.getByRole('checkbox', { name: 'All sheets' }).check();
  await find.fill('quay south');
  await expect(page.getByRole('grid', { name: 'Styles' })).toBeVisible({ timeout: 20_000 });
  await find.fill('quay north');
  await expect(status).toHaveText('1 of 2', { timeout: 20_000 });
  await expect(box(page)).toHaveValue('B90000');
});

test('keeps up while the sheet changes under a search', async ({ page }) => {
  await open(page, 'rows=100000');
  await goTo(page, 'A1');
  await page.keyboard.press('Control+f');
  const bar = page.getByRole('search');
  const [find, status] = [bar.getByRole('textbox', { name: 'Find' }), bar.getByRole('status')];
  // The button goes, so the keyboard goes on in the field it opens.
  await bar.getByRole('button', { name: 'Replace' }).press('Enter');
  await expect(bar.getByRole('textbox', { name: 'Replace with' })).toBeFocused();
  await page.keyboard.type('Overheads');
  await find.fill('fixed costs');
  await expect(status).toHaveText('1 of 2');
  // Another way to look starts from the cell the person went to since.
  await goTo(page, 'A10');
  await bar.getByRole('button', { name: 'Match the whole cell' }).click();
  await expect(box(page)).toHaveValue('A14');
  // What it says it did goes once that is undone.
  await bar.getByRole('button', { name: 'Replace all' }).click();
  await expect(status).toHaveText('Replaced in 2 cells');
  await page.getByRole('button', { name: 'Undo' }).click();
  await expect(status).toHaveText('2 of 2');

  // Edits that never stop do not keep a search on a large sheet from its end.
  await page.getByRole('tab', { name: 'Bookings' }).click();
  await page.evaluate(() => {
    const sheet = window.workbook.sheet('bookings');
    let n = 0;
    const cells = () => [{ row: 2, col: 9, input: String(n++) }];
    setInterval(() => sheet.apply([{ type: 'set', cells: cells() }]), 200);
  });
  await find.fill('HK-099999');
  await page.getByRole('button', { name: 'Next match' }).click();
  await expect(box(page)).toHaveValue('A100000', { timeout: 20_000 });
});

for (const theme of ['light', 'dark'])
  test(`has no accessibility violations in the ${theme} theme`, async ({ page }) => {
    await open(page, `claude=1&theme=${theme}`);
    await page.evaluate(() =>
      window.workbook.set({ notice: 'The kit acme is not installed here.' }),
    );
    await goTo(page, 'B4:B8');
    expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
    await page.getByRole('button', { name: 'Fill color' }).click();
    await page.waitForTimeout(300);
    // The design system puts open menus at the end of the page, outside its landmarks.
    expect((await new AxeBuilder({ page }).disableRules('region').analyze()).violations).toEqual(
      [],
    );
    await page.keyboard.press('Escape');
    await tab(page, 'Plan').dblclick();
    await page.keyboard.type('a/b');
    await expect(page.locator('[data-radix-popper-content-wrapper]')).toHaveCount(0);
    expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
  });

test('the workbook is renamed where its title stands', async ({ page }) => {
  await open(page);
  const title = page.getByRole('textbox', { name: 'Workbook title' });
  await expect(title).toHaveValue('Harbour Kayaks');
  await title.fill('Next season');
  await title.press('Escape');
  await title.blur();
  await expect(title).toHaveValue('Harbour Kayaks');
  await title.fill('Next season');
  await title.press('Enter');
  await expect(title).not.toBeFocused();
  await expect(page.getByRole('heading', { level: 1 })).toHaveText('Next season');
  // The keyboard goes on in the sheet.
  await expect(page.locator('.sc-sheet :focus')).toHaveCount(1);
  await page.keyboard.press('ControlOrMeta+z');
  await expect(title).toHaveValue('Harbour Kayaks');
});

test('every action is found by name, and every key is on one sheet', async ({ page }) => {
  await open(page);
  await goTo(page, 'B5');
  await page.keyboard.press('ControlOrMeta+k');
  const menu = page.getByRole('dialog', { name: 'Command menu' });
  await expect(menu).toBeVisible();
  await page.waitForTimeout(300);
  const axe = new AxeBuilder({ page }).disableRules('region');
  expect((await axe.analyze()).violations).toEqual([]);
  await page.keyboard.type('bold');
  await expect(menu.getByRole('option').first()).toContainText('Bold');
  await page.keyboard.press('Enter');
  await expect(menu).toHaveCount(0);
  await expect(page.locator('.sc-sheet :focus')).toHaveCount(1);
  await expect(page.getByRole('button', { name: 'Bold' })).toHaveAttribute('aria-pressed', 'true');

  // What is being typed goes into its cell first.
  await goTo(page, 'H20');
  await page.keyboard.type('Kept');
  await page.getByRole('button', { name: 'View', exact: true }).click();
  await page.getByRole('menuitem', { name: 'Command menu' }).click();
  // It opens once the menu it was chosen from has closed.
  await expect(menu.getByRole('combobox')).toBeFocused();
  await page.keyboard.type('insert row');
  await expect(menu.getByRole('option').first()).toContainText('Insert row above');
  await page.keyboard.press('Escape');
  await expect(menu).toHaveCount(0);
  expect(await page.evaluate(() => window.workbook.sheet('plan').input(20, 8))).toBe('Kept');
  await expect(page.locator('.sc-sheet :focus')).toHaveCount(1);

  await page.keyboard.press('ControlOrMeta+/');
  const keys = page.getByRole('dialog', { name: 'Keyboard shortcuts' });
  await expect(keys.getByText('Add up the cells above')).toBeVisible();
  await expect(keys.getByText('Strikethrough')).toBeVisible();
  await page.waitForTimeout(300);
  expect((await axe.analyze()).violations).toEqual([]);
  await page.keyboard.press('Escape');
  await expect(keys).toHaveCount(0);
});

test('the page waits behind the command menu and the sheet of keys', async ({ page }) => {
  await open(page);
  await goTo(page, 'H20');
  await page.keyboard.type('Kept');
  await page.keyboard.press('Enter');
  const kept = () => page.evaluate(() => window.workbook.sheet('plan').input(20, 8));

  await page.keyboard.press('ControlOrMeta+/');
  const keys = page.getByRole('dialog', { name: 'Keyboard shortcuts' });
  await expect(keys).toBeVisible();
  await page.keyboard.press('ControlOrMeta+z');
  await page.keyboard.press('Alt+m');
  expect(await kept()).toBe('Kept');
  // Its own key closes it.
  await page.keyboard.press('ControlOrMeta+/');
  await expect(keys).toHaveCount(0);
  await expect(page.locator('.sc-sheet :focus')).toHaveCount(1);
  await page.keyboard.press('ControlOrMeta+k');
  const menu = page.getByRole('dialog', { name: 'Command menu' });
  await expect(menu).toBeVisible();
  await page.keyboard.press('ControlOrMeta+f');
  await expect(page.getByRole('textbox', { name: 'Find', exact: true })).toHaveCount(0);
  const ids = await menu
    .getByRole('option')
    .evaluateAll((all) => all.map((one) => one.getAttribute('data-value')));
  expect(new Set(ids).size).toBe(ids.length);
  await page.keyboard.press('ControlOrMeta+k');
  await expect(menu).toHaveCount(0);
  await expect(page.locator('.sc-sheet :focus')).toHaveCount(1);
  await page.keyboard.press('ControlOrMeta+z');
  await expect.poll(kept).toBe('');
});

test('a key that types a slash with Shift and 7 still draws a border in the cells', async ({
  page,
}) => {
  await open(page);
  await goTo(page, 'H20');
  const press = () =>
    page.evaluate(() =>
      document.activeElement!.dispatchEvent(
        new KeyboardEvent('keydown', {
          key: '/',
          code: 'Digit7',
          ctrlKey: true,
          shiftKey: true,
          bubbles: true,
          cancelable: true,
        }),
      ),
    );
  const undo = page.getByRole('button', { name: 'Undo', exact: true });
  await expect(undo).toBeDisabled();
  await press();
  await expect(undo).toBeEnabled();
  const keys = page.getByRole('dialog', { name: 'Keyboard shortcuts' });
  await expect(keys).toHaveCount(0);
  await page.getByRole('textbox', { name: 'Workbook title' }).focus();
  await press();
  await expect(keys).toBeVisible();
});
