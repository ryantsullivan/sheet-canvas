import { expect, test } from '@playwright/test';
import { at, click, drag, input, open, text, violations } from './helpers';

const bar = 'Go to a cell, range or name';

test('types in a cell, in the formula bar, and recalculates', async ({ page }) => {
  await open(page);
  await click(page, 'B4');
  await page.keyboard.type('20000');
  await page.keyboard.press('Enter');
  expect(await input(page, 'B4')).toBe('20000');
  expect(await text(page, 'B12')).toBe('850,000');
  await expect(page.getByLabel(bar)).toHaveValue('B5');

  const contents = page.getByLabel('Contents of B5');
  await contents.click();
  await contents.fill('0.5');
  await page.keyboard.press('Enter');
  expect(await input(page, 'B5')).toBe('0.5');
  await page.keyboard.press('ArrowRight');
  await expect(page.getByLabel(bar)).toHaveValue('C6');
});

test('points at cells with the mouse while typing a formula', async ({ page }) => {
  await open(page);
  await click(page, 'H4');
  await page.keyboard.type('=SUM(');
  await drag(page, 'B4', 'B6');
  await page.keyboard.type(',');
  await click(page, 'B8');
  const editor = page.getByLabel('Edit H4');
  await expect(editor).toHaveValue('=SUM(B4:B6,B8');
  await expect(editor).toBeFocused();
  // Each reference has its own colour, in the cell and in the bar.
  await expect(page.locator('.sg-editor [data-ref-color="1"]')).toHaveText('B8');
  await expect(page.locator('.sg-bar [data-ref-color="0"]')).toHaveText('B4:B6');
  await page.keyboard.press('F4');
  await page.keyboard.press('Enter');
  expect(await input(page, 'H4')).toBe('=SUM(B4:B6,$B$8)');
});

test('starts a formula in the bar and points from there', async ({ page }) => {
  await open(page);
  await click(page, 'H4');
  await page.getByLabel('Contents of H4').click();
  await page.keyboard.type('=');
  await click(page, 'B7');
  await page.keyboard.type('*2');
  await page.getByRole('button', { name: 'Enter' }).click();
  expect(await input(page, 'H4')).toBe('=B7*2');
  await expect(page.locator('.sg-editor textarea')).toBeFocused();
});

test('fills by dragging the handle', async ({ page }) => {
  await open(page);
  await click(page, 'H2');
  await page.keyboard.type('Jan');
  await page.keyboard.press('Enter');
  await click(page, 'H2');
  const from = await at(page, 'H2', 1, 1);
  const to = await at(page, 'H5');
  await page.mouse.move(from.x - 2, from.y - 2);
  await page.mouse.down();
  await page.mouse.move(to.x, to.y, { steps: 4 });
  await page.mouse.up();
  expect([await input(page, 'H3'), await input(page, 'H5')]).toEqual(['Feb', 'Apr']);
});

test('moves cells by their outline, copies them with Ctrl, and stops at Escape', async ({
  page,
}) => {
  await open(page);
  await click(page, 'H2');
  await page.keyboard.type('moved');
  await page.keyboard.press('Enter');
  await click(page, 'H2');
  const edge = async (cell: string) => {
    const { x, y } = await at(page, cell, 0, 0.5);
    await page.mouse.move(x + 2, y);
    await page.mouse.down();
  };
  const goTo = async (cell: string) => {
    const { x, y } = await at(page, cell);
    await page.mouse.move(x, y, { steps: 4 });
  };
  await edge('H2');
  await goTo('H5');
  await page.keyboard.press('Escape');
  await page.mouse.up();
  expect(await input(page, 'H2')).toBe('moved');
  await edge('H2');
  await goTo('H5');
  await page.mouse.up();
  expect([await input(page, 'H2'), await input(page, 'H5')]).toEqual(['', 'moved']);
  await edge('H5');
  await goTo('H7');
  await page.keyboard.down('Control');
  await page.mouse.up();
  await page.keyboard.up('Control');
  expect([await input(page, 'H5'), await input(page, 'H7')]).toEqual(['moved', 'moved']);
  // A click there is a click on the cell.
  await edge('H7');
  await page.mouse.up();
  await page.keyboard.type('typed');
  await page.keyboard.press('Enter');
  expect(await input(page, 'H7')).toBe('typed');
});

test('copies formulas within the sheet, and moves what was cut', async ({ page }) => {
  await open(page);
  await drag(page, 'B12', 'B13');
  await page.keyboard.press('ControlOrMeta+c');
  await click(page, 'H12');
  await page.keyboard.press('ControlOrMeta+v');
  expect(await input(page, 'H12')).toBe('=H11*Price');
  expect(await input(page, 'H13')).toBe('=H11*$B$7');
  await page.keyboard.press('ControlOrMeta+x');
  await click(page, 'I2');
  await page.keyboard.press('ControlOrMeta+v');
  expect([await input(page, 'I2'), await input(page, 'H12')]).toEqual(['=H11*Price', '']);
});

test('pastes a table as Excel puts it on the clipboard', async ({ page }) => {
  await open(page);
  await click(page, 'H2');
  await page.evaluate(() => {
    const html = `<html xmlns:x="urn:schemas-microsoft-com:office:excel"><body><table>
      <tr><td colspan=2>Two\n   words</td></tr>
      <tr><td x:num="1234.567">1,234.57</td><td>(12.5)</td></tr>
      <tr><td>a<br>b</td><td data-sheets-formula="=R[-1]C[-1]*2">2469.13</td></tr></table></body></html>`;
    const data = new DataTransfer();
    data.setData('text/html', html);
    data.setData('text/plain', 'unused');
    document.activeElement!.dispatchEvent(
      new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true }),
    );
  });
  expect(await input(page, 'H2')).toBe('Two words');
  expect(await input(page, 'H3')).toBe('1234.567');
  expect(await input(page, 'I3')).toBe('-12.5');
  expect(await input(page, 'H4')).toBe('a\nb');
  expect(await input(page, 'I4')).toBe('=H3*2');
  expect(await page.evaluate(() => window.sheet.merges())).toEqual([
    { top: 2, left: 8, bottom: 2, right: 9 },
  ]);
});

test('pastes only cells that were merged as merged, and none over another', async ({ page }) => {
  await open(page);
  await click(page, 'H22');
  await page.evaluate(() => {
    const html = `<table>
      <tr><td colspan=3 style='mso-ignore:colspan'>Long text that runs over</td></tr>
      <tr><td>a</td><td rowspan=2>b</td><td>c</td></tr>
      <tr><td colspan=2>d</td><td>e</td></tr></table>`;
    const data = new DataTransfer();
    data.setData('text/html', html);
    data.setData('text/plain', 'unused');
    document.activeElement!.dispatchEvent(
      new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true }),
    );
  });
  expect(await input(page, 'I23')).toBe('b');
  expect(await page.evaluate(() => window.sheet.merges())).toEqual([
    { top: 23, left: 9, bottom: 24, right: 9 },
  ]);
});

test('a paste keeps the fill under text that runs over the cells beside it', async ({ page }) => {
  await open(page);
  await click(page, 'H22');
  await page.evaluate(() => {
    const data = new DataTransfer();
    const title = `<td colspan=3 style='background:teal;color:white;mso-ignore:colspan'>Long text</td>`;
    data.setData('text/html', `<table><tr>${title}</tr></table>`);
    data.setData('text/plain', 'unused');
    document.activeElement!.dispatchEvent(
      new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true }),
    );
  });
  const fills = () => page.evaluate(() => [8, 9, 10].map((col) => window.sheet.cell(22, col)?.style?.fill)); // prettier-ignore
  expect(await fills()).toEqual(['#008080', '#008080', '#008080']);
});

test('takes text from an input method from its first key', async ({ page }) => {
  await open(page);
  await click(page, 'H2');
  const cdp = await page.context().newCDPSession(page);
  await cdp.send('Input.imeSetComposition', { text: 'に', selectionStart: 1, selectionEnd: 1 });
  await cdp.send('Input.imeSetComposition', { text: 'にほん', selectionStart: 3, selectionEnd: 3 });
  await cdp.send('Input.insertText', { text: '日本' });
  await page.keyboard.press('Enter');
  expect(await input(page, 'H2')).toBe('日本');
});

test('resizes, hides and fits columns', async ({ page }) => {
  await open(page);
  const size = (col: number) =>
    page.evaluate((c) => window.sheet.cols().exceptions.get(c) ?? window.sheet.cols().size, col);
  const edge = await at(page, 'B1', 1, 0);
  const y = edge.y - 12;
  await page.mouse.move(edge.x - 1, y);
  await page.mouse.down();
  await page.mouse.move(edge.x + 49, y, { steps: 3 });
  await page.mouse.up();
  expect(await size(2)).toBeGreaterThan(140);
  const wide = await at(page, 'B1', 1, 0);
  await page.mouse.dblclick(wide.x - 1, y);
  expect(await size(2)).toBeLessThan(90);
});

test('a click changes nothing, on the fill handle or beside a header edge', async ({ page }) => {
  await open(page);
  await click(page, 'B5');
  const corner = await at(page, 'B5', 1, 1);
  await page.mouse.click(corner.x + 1, corner.y + 1);
  await page.mouse.click(corner.x + 1, corner.y + 2);
  expect(await input(page, 'B6')).toBe('42.5');
  const edge = await at(page, 'B1', 1, 0);
  await page.mouse.click(edge.x - 3, edge.y - 12);
  expect(await page.evaluate(() => window.sheet.cols().exceptions.has(2))).toBe(false);
});

test('stays put when a frozen cell is clicked, and stops at the end of the sheet', async ({
  page,
}) => {
  await open(page, 'sheet=bookings&rows=1000');
  const scroller = page.locator('.sg-scroller');
  await scroller.evaluate((el) => el.scrollTo(700, 9000));
  await page.waitForTimeout(200);
  const a = await at(page, 'A1');
  await page.mouse.move(a.x, a.y);
  await page.mouse.down();
  await page.waitForTimeout(200);
  await page.mouse.up();
  expect(await scroller.evaluate((el) => [el.scrollLeft, el.scrollTop])).toEqual([700, 9000]);

  await scroller.evaluate((el) => el.scrollTo(0, 1e6));
  await page.waitForTimeout(200);
  const last = await at(page, 'C1000');
  await page.mouse.move(last.x, last.y);
  await page.mouse.down();
  await page.mouse.move(last.x, 1200);
  await page.waitForTimeout(600);
  await page.mouse.up();
  await at(page, 'C1000');
});

test('stays where it was scrolled to when a size changes', async ({ page }) => {
  await open(page, 'sheet=bookings&rows=5000');
  await click(page, 'B3');
  const scroller = page.locator('.sg-scroller');
  await scroller.evaluate((el) => el.scrollTo(0, 48_000));
  await page.waitForTimeout(200);
  await page.evaluate(() => window.grid.resize('col', 4, 150));
  await page.waitForTimeout(200);
  expect(await scroller.evaluate((el) => el.scrollTop)).toBe(48_000);
});

test('keeps the keyboard when the active column is hidden', async ({ page }) => {
  await open(page);
  await click(page, 'C4');
  await page.evaluate(() => window.grid.resize('col', 3, 0));
  await page.keyboard.press('ArrowRight');
  await expect(page.getByLabel(bar)).toHaveValue('D4');
});

test('takes the formula in hand when the name box goes elsewhere', async ({ page }) => {
  await open(page);
  await click(page, 'H4');
  await page.getByLabel('Contents of H4').click();
  await page.keyboard.type('=B4*2');
  await page.getByLabel(bar).fill('C5');
  await page.keyboard.press('Enter');
  await page.keyboard.type('7');
  await page.keyboard.press('Enter');
  expect([await input(page, 'H4'), await input(page, 'C5')]).toEqual(['=B4*2', '7']);
});

test('can be left with the keyboard', async ({ page }) => {
  await open(page);
  await page.getByLabel('Contents of A1').focus();
  await page.keyboard.press('Escape');
  await expect(page.locator('.sg-editor textarea')).toBeFocused();
  await page.keyboard.press('Escape');
  await page.keyboard.press('Shift+Tab');
  await expect(page.getByLabel('Contents of A1')).toBeFocused();
});

test('reads out cells: focus, value, formula and what overlays say', async ({ page }) => {
  await open(page, 'sheet=plan&overlays=1');
  await click(page, 'C12');
  const field = page.locator('.sg-editor textarea');
  await expect(field).toBeFocused();
  await expect(field).toHaveAccessibleName(
    'C12, 844,560, formula =C11*Price, the AI is working here',
  );
  await page.keyboard.press('ArrowDown');
  await expect(field).toBeFocused();
  await expect(field).toHaveAccessibleName(/^C13, 392,472, formula/);
  const cell = page.locator('[data-cell="C13"]');
  await expect(cell).toHaveAttribute('aria-colindex', '4');
  await expect(cell).toHaveAttribute('aria-selected', 'true');
  await expect(page.locator('[data-cell="B14"]')).toHaveText(/audit finding/);
  await page.keyboard.press('Shift+ArrowRight');
  await expect(page.locator('.sg-said[role=status]')).toHaveText('C13 to D13 selected');
});

test('keeps the mirror with the view after scrolling', async ({ page }) => {
  await open(page, 'sheet=bookings');
  await page.getByLabel(bar).fill('H50000');
  await page.keyboard.press('Enter');
  await expect(page.locator('.sg-editor textarea')).toBeFocused();
  await expect(page.locator('[data-cell="H49999"]')).toHaveText(/formula =D49999\*E49999/);
  await expect(page.locator('[data-cell="A1"]')).toHaveCount(1);
  expect(await page.locator('.sg-mirror [role=row]').count()).toBeLessThan(60);
  await page.keyboard.press('ControlOrMeta+ArrowDown');
  await expect(page.getByLabel(bar)).toHaveValue('H100000');
});

for (const theme of ['light', 'dark'])
  test(`has no accessibility violations in the ${theme} theme`, async ({ page }) => {
    await open(page, `sheet=plan&overlays=1&theme=${theme}`);
    expect(await violations(page)).toEqual([]);
    await click(page, 'H4');
    await page.keyboard.type('=B4*Price');
    expect(await violations(page)).toEqual([]);
  });

test('offers functions and names, and shows the arguments', async ({ page }) => {
  await open(page);
  await click(page, 'H5');
  await page.keyboard.type('=su');
  const list = page.getByRole('listbox', { name: 'Functions and names' });
  await expect(list.getByRole('option').first()).toHaveAttribute('aria-selected', 'true');
  const field = page.getByRole('textbox', { name: 'Edit H5' });
  await expect(field).toHaveAttribute('aria-activedescendant', /-0$/);
  await list.getByRole('option', { name: 'SUM Adds numbers' }).click();
  await expect(field).toHaveValue('=SUM(');
  await expect(field).toBeFocused();
  await expect(page.locator('.sg-help-arg[data-now]')).toHaveText('number');
  await expect(list).toBeHidden();

  // In the formula bar, by keyboard, with a name.
  await page.keyboard.press('Escape');
  await page.getByRole('textbox', { name: 'Contents of H5' }).click();
  await page.keyboard.type('=pri');
  await expect(list.getByRole('option').first()).toContainText('Price');
  expect(await violations(page)).toEqual([]);
  await page.keyboard.press('Tab');
  await page.keyboard.type('*2');
  await page.keyboard.press('Enter');
  expect(await input(page, 'H5')).toBe('=Price*2');
});

test('keeps the help beside its field as the grid scrolls, and for a long formula', async ({
  page,
}) => {
  await open(page);
  await click(page, 'C12');
  await page.keyboard.type('=SUM(');
  const help = page.locator('.sg-help');
  const gap = async (field: string) => {
    const [a, b] = [await page.locator(field).boundingBox(), await help.boundingBox()];
    return Math.round(b!.y - (a!.y + a!.height));
  };
  expect(await gap('.sg-editor')).toBe(4);
  await page.locator('.sg-scroller').evaluate((el) => el.scrollTo(0, 72));
  await page.waitForTimeout(200);
  expect(await gap('.sg-editor')).toBe(4);

  await page.keyboard.press('Escape');
  await page.getByRole('textbox', { name: 'Contents of C12' }).click();
  await page.keyboard.press('Control+a');
  await page.keyboard.insertText(`=1${'\n+1'.repeat(20)}\n+SUM(`);
  await expect(help).toBeVisible();
  expect(await gap('.sg-bar-input')).toBe(4);
});

test('fits a row to its wrapped text, and a column to its longest', async ({ page }) => {
  await open(page, 'sheet=styles');
  const size = (axis: 'rows' | 'cols', i: number) =>
    page.evaluate(([axis, i]) => window.grid.state[axis].sizeOf(i), [axis, i] as const);
  await page.evaluate(() => window.grid.resize('row', 11, 24));
  const edge = await at(page, 'A11', 0, 1);
  await page.mouse.dblclick(edge.x - 15, edge.y - 1);
  expect(await size('rows', 11)).toBe(42);
  const side = await at(page, 'B1', 1, 0);
  await page.mouse.dblclick(side.x - 1, side.y - 10);
  // The largest text in the column is the longest too.
  expect(await size('cols', 2)).toBeGreaterThan(280);
});

test('groups rows and columns, and closes them with their buttons', async ({ page }) => {
  await open(page);
  await page.evaluate(() => {
    const { grid } = window;
    grid.selectLines('row', 5, 8);
    grid.group('row', 1);
    grid.selectLines('row', 6, 7);
    grid.group('row', 1);
    grid.selectLines('col', 3, 5);
    grid.group('col', 1);
    grid.selectCell({ row: 1, col: 1 });
  });
  const groups = () =>
    page.evaluate(() => {
      const { rows, cols } = window.grid.state;
      return [...rows.groups, ...cols.groups].map((g) => `${g.level} ${g.from}-${g.to} ${g.closed}`); // prettier-ignore
    });
  const box = (await page.locator('.sg-grid').boundingBox())!;
  await expect(page.getByRole('rowheader', { name: /^9, rows 5 to 8 grouped, open$/ })).toHaveCount(1); // prettier-ignore
  const { y } = await at(page, 'A8');
  await page.mouse.move(box.x + 27, y);
  await expect(page.locator('.sg-scroller')).toHaveCSS('cursor', 'pointer');
  await page.mouse.click(box.x + 27, y);
  expect(await groups()).toEqual(['1 5-8 false', '2 6-7 true', '1 3-5 false']);
  // The first of the numbered buttons closes all of the columns.
  const x = (await at(page, 'A1', 0)).x;
  await page.mouse.click(x - 15, box.y + 9);
  expect(await groups()).toEqual(['1 5-8 false', '2 6-7 true', '1 3-5 true']);
  await expect(page.getByRole('columnheader', { name: /columns C to E grouped, closed/ })).toHaveCount(1); // prettier-ignore
  await page.mouse.click(x - 15, box.y + 27);
  expect(await groups()).toEqual(['1 5-8 false', '2 6-7 true', '1 3-5 false']);
  // The headers and cells beside the outline still take clicks.
  await click(page, 'B9');
  expect(await page.evaluate(() => window.grid.state.selection.active)).toEqual({ row: 9, col: 2 });
  expect(await violations(page)).toEqual([]);
});

test('shows the start of whole rows that it goes to', async ({ page }) => {
  await open(page);
  await page.getByLabel(bar).fill('4:4');
  await page.keyboard.press('Enter');
  await expect(page.getByLabel(bar)).toHaveValue('4:4');
  await expect(page.locator('[data-cell="C4"]')).toHaveCount(1);
});

test('the cells stay inside their place when it is no whole number of pixels', async ({ page }) => {
  await open(page);
  for (const size of [600.4, 600.7]) {
    await page.locator('.sg-grid').evaluate((el, size) => {
      el.style.width = el.style.height = `${size}px`;
    }, size);
    const over = () =>
      page.evaluate(() => {
        const [cells, place] = ['.sg-canvas', '.sg-scroller'].map((name) =>
          document.querySelector(name)!.getBoundingClientRect(),
        );
        return [place!.right - cells!.right, place!.bottom - cells!.bottom];
      });
    // The cells follow a frame after their place.
    await expect.poll(async () => (await over()).every((by) => by >= 0 && by < 20)).toBe(true);
  }
});
