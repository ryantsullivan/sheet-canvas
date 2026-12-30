// What people know from other spreadsheets and expect here too, on a real workbook.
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

/** Two blocks with the same rows: months and food, without the rent between them. */
const spending = async (page: Page) => {
  await fresh(page);
  await type(page, 'A1', ['Month', 'Jan', 'Feb', 'Mar']);
  await type(page, 'B1', ['Rent', '900', '900', '950']);
  await type(page, 'C1', ['Food', '310', '290', '330']);
  await goTo(page, 'A1:A4,C1:C4');
};

test('two blocks are copied side by side', async ({ page }) => {
  await spending(page);
  await page.keyboard.press('Control+c');
  await goTo(page, 'E1');
  await page.keyboard.press('Control+v');
  await holds(page, 'E2', 'Jan');
  await holds(page, 'F1', 'Food');
  await holds(page, 'F4', '330');
  // What does not go together says so, and nothing is copied by half.
  await goTo(page, 'A1:A2,C3:C4');
  await page.keyboard.press('Control+c');
  await expect(page.getByText(/have the same rows, or the same columns/)).toBeVisible();
});

test('two blocks make one chart, and a series can have its own scale', async ({ page, engine }) => {
  await spending(page);
  const charts = async () => {
    const folder = `${engine.root}/${BOOK}/charts`;
    const names = await readdir(folder);
    return Promise.all(names.map((name) => readFile(`${folder}/${name}`, 'utf8')));
  };
  await command(page, 'Pie chart of the selected cells');
  await expect.poll(async () => (await charts()).join()).toMatch(/pie[^]*C2:C4/);
  await goTo(page, 'A1:C4');
  await command(page, 'Combo chart of the selected cells');
  await expect(page.locator('.sg-float :focus, .sg-float:focus')).toHaveCount(1);
  await page.keyboard.press('Shift+F10');
  await page.getByRole('menuitem', { name: 'Change the chart' }).click();
  const panel = page.getByRole('region', { name: 'Chart', exact: true });
  await panel.getByRole('checkbox', { name: 'Own scale on the right' }).last().check();
  await expect.poll(async () => (await charts()).join()).toContain('"axis": "secondary"');
  await expect(panel.getByRole('textbox', { name: 'Title of the right axis' })).toBeVisible();
  await panel.getByRole('textbox', { name: 'Cells' }).fill('A1:A4, C1:C4');
  await panel.getByRole('textbox', { name: 'Cells' }).press('Enter');
  await expect(panel.getByRole('textbox', { name: 'Cells' })).toHaveValue('A1:A4, C1:C4');
});

test('a whole column can be sorted, and has the other commands', async ({ page }) => {
  await fresh(page);
  await type(page, 'A1', ['Name', 'Cy', 'Ann', 'Bo']);
  await type(page, 'B1', ['Score', '3', '1', '2']);
  await goTo(page, 'A:A');
  for (const words of ['conditional', 'validation', 'Make a table', 'Names of cells']) {
    await page.keyboard.press('Control+k');
    await page.getByRole('combobox', { name: /command/i }).fill(words);
    await expect(page.getByRole('option').first()).toBeVisible();
    await page.keyboard.press('Escape');
  }
  await command(page, 'Sort A to Z');
  await holds(page, 'A2', 'Ann');
  await holds(page, 'B2', '1');
  await holds(page, 'A1', 'Name');
});

test('a typed sign of money counts, and a sum can begin with a plus', async ({ page }) => {
  await fresh(page);
  await type(page, 'A1', ['$30']);
  await type(page, 'A1', ['€45', '+5+3', '-A2']);
  await holds(page, 'A2', '=+5+3');
  await holds(page, 'A3', '=-A2');
  await goTo(page, 'C1');
  await expect(page.locator('.sc-sheet [data-cell="A1"]')).toHaveText(/^€ ?45/);
});

test('a suggestion does not open the panel while someone works', async ({ page, engine }) => {
  const review = page.getByRole('button', { name: /^Review/ });
  // One waits in the example, so the panel is open from the start.
  await expect(review).toHaveAttribute('aria-expanded', 'true');
  await review.click();
  await expect(review).toHaveAttribute('aria-expanded', 'false');
  const { version } = await engine.tool<{ version: string }>('open_workbook', { path: BOOK });
  await engine.tool('write_range', {
    path: BOOK,
    version,
    blocks: [{ at: 'Inputs!B2', values: 2000 }],
    reason: 'More stations',
  });
  await expect(page.getByRole('button', { name: /^Review.*2 suggestions/ })).toBeVisible();
  await expect(review).toHaveAttribute('aria-expanded', 'false');
});

test.describe('with a German browser', () => {
  test.use({ locale: 'de-DE' });
  test('a decimal comma and a date with dots are read', async ({ page }) => {
    await fresh(page);
    await type(page, 'A1', ['3,5', '1.234,50', '=A1*2', '31.12.2026', '12.500', '1.100 €']);
    await holds(page, 'A1', '3.5');
    await holds(page, 'A2', '1234.5');
    await holds(page, 'A4', /2026/);
    await holds(page, 'A5', '12500');
    await holds(page, 'A6', '1100');
  });
});

test('a formula begun with a sign moves along with Ctrl+Enter', async ({ page }) => {
  await fresh(page);
  await type(page, 'A1', ['5', '6', '7']);
  await goTo(page, 'C1:C3');
  await page.keyboard.type('+A1*2');
  await page.keyboard.press('Control+Enter');
  await holds(page, 'C3', '=+A3*2');
  await type(page, 'E1', ["'-A1"]);
  await holds(page, 'E1', "'-A1");
});

test('Ctrl+Shift+V pastes exact values, and leaves cut cells for a plain paste', async ({
  page,
}) => {
  await fresh(page);
  await type(page, 'A1', ['2', '=A1/3']);
  await goTo(page, 'A2');
  await page.keyboard.press('Control+c');
  await goTo(page, 'C1');
  await page.keyboard.press('Control+Shift+v');
  await holds(page, 'C1', /^0\.66666666\d+$/);
  await goTo(page, 'A1');
  await page.keyboard.press('Control+x');
  await goTo(page, 'D1');
  await page.keyboard.press('Control+Shift+v');
  await expect(page.getByText('Cells that were cut move whole.').first()).toBeVisible();
  await holds(page, 'D1', '');
});

test('whole rows sort only themselves', async ({ page }) => {
  await fresh(page);
  await type(page, 'A1', ['Name', 'Pear', 'Fig', 'Kiwi', 'Apple']);
  await type(page, 'B1', ['Count', '1', '2', '3', '4']);
  await goTo(page, 'A3:A4');
  await page.keyboard.press('Shift+Space');
  await command(page, 'Sort Z to A');
  await expect(page.locator('.sc-sheet [data-cell="A4"]')).toContainText('Fig');
  await holds(page, 'A2', 'Pear');
  await holds(page, 'A3', 'Kiwi');
  await holds(page, 'B3', '3');
  await holds(page, 'A5', 'Apple');
});

test('a request to AI keeps the comment that was not sent', async ({ page }) => {
  await fresh(page);
  await type(page, 'A1', ['Name', 'Pear']);
  await goTo(page, 'A1:A2');
  await page.keyboard.press('Alt+a');
  const field = page.getByRole('textbox', { name: /^Ask AI about/ });
  await field.fill('Is this right?');
  await goTo(page, 'A2');
  await command(page, 'Ask AI to remove duplicates');
  await expect(field).toHaveValue(/^Is this right\?\n\nRemove the rows/);
});

test('F6 goes through the parts of the page, charts included', async ({ page }) => {
  await spending(page);
  await command(page, 'Pie chart of the selected cells');
  await expect(page.locator('[data-float]')).toHaveCount(1);
  await goTo(page, 'A9');
  const inside = (part: string) => page.locator(`${part}:focus-within, ${part}:focus`);
  await page.keyboard.press('F6');
  await expect(inside('[data-float]')).toHaveCount(1);
  await page.keyboard.press('F6');
  await expect(inside('.sc-tabs')).toHaveCount(1);
  await page.keyboard.press('Shift+F6');
  await page.keyboard.press('Shift+F6');
  await page.keyboard.type('here');
  await page.keyboard.press('Enter');
  await holds(page, 'A9', 'here');
  await page.keyboard.press('Shift+F6');
  await expect(inside('.sg-bar')).toHaveCount(1);
});

test('the review panel gives way in a narrow window', async ({ page }) => {
  await page.setViewportSize({ width: 720, height: 800 });
  await page.reload();
  await page.getByRole('grid').waitFor();
  const button = page.getByRole('button', { name: /^Review/ });
  const panel = page.getByRole('complementary', { name: 'Suggestions and comments' });
  await button.click();
  await expect(panel).toBeFocused();
  await page.keyboard.press('Escape');
  await expect(panel).toBeHidden();
  await button.click();
  await page.locator('.sc-sheet').click({ position: { x: 100, y: 200 } });
  await expect(panel).toBeHidden();
});

test('cells of another program keep how they look', async ({ page }) => {
  await fresh(page);
  await page.evaluate(() => {
    const html = `<style>.xl1 {font-weight:700; background:#FFF2CC; color:black}</style><table><tr>
      <td class=xl1>Name</td><td style="font-weight:bold;color:#b3243a">Count</td><td>Plain</td></tr>
      <tr><td><b>Pear</b></td><td style="color:rgb(32,33,34);background-color:rgb(255,255,255)">+A1*2</td></tr></table>`;
    const types = { 'text/html': new Blob([html], { type: 'text/html' }), 'text/plain': new Blob(['x'], { type: 'text/plain' }) }; // prettier-ignore
    return navigator.clipboard.write([new ClipboardItem(types)]);
  });
  await goTo(page, 'B2');
  await page.keyboard.press('Control+v');
  const bold = page.getByRole('button', { name: 'Bold', exact: true });
  await holds(page, 'B2', 'Name');
  await expect(bold).toHaveAttribute('aria-pressed', 'true');
  await holds(page, 'B3', 'Pear');
  await expect(bold).toHaveAttribute('aria-pressed', 'true');
  await holds(page, 'D2', 'Plain');
  await expect(bold).toHaveAttribute('aria-pressed', 'false');
  await page.screenshot({ path: '/tmp/shots/pasted.png' });
});

test('an address with the name of the open sheet leaves the keys in the cells', async ({
  page,
}) => {
  await page.getByRole('tab', { name: 'Plan' }).click();
  await page.getByRole('grid', { name: 'Plan' }).waitFor();
  const place = page.getByRole('textbox', { name: 'Go to a cell, range or name' });
  await place.fill('Plan!B14');
  await place.press('Enter');
  await expect(page.locator('.sc-sheet :focus')).toHaveCount(1);
  await page.keyboard.type('500');
  await page.keyboard.press('Enter');
  await holds(page, 'B14', '500');
});

test('find and replace has all of its buttons in a narrow window', async ({ page }) => {
  await page.setViewportSize({ width: 720, height: 900 });
  await goTo(page, 'A1:B3');
  await page.keyboard.press('Control+h');
  const bar = page.getByRole('search');
  for (const name of ['Replace', 'Replace all', 'Close'])
    await expect(bar.getByRole('button', { name, exact: true })).toBeInViewport({ ratio: 1 });
});

test('the search of a long filter finds a value past the first ones', async ({ page }) => {
  await fresh(page);
  await goTo(page, 'A1');
  await page.evaluate(async () => {
    const rows = Array.from(
      { length: 3000 },
      (_, i) => `O-${String(i + 1).padStart(5, '0')}\t${i}`,
    );
    await navigator.clipboard.writeText(['Order\tCount', ...rows].join('\n'));
  });
  await page.keyboard.press('Control+v');
  await expect(page.locator('.sc-sheet [data-cell="B3"]')).toContainText('1');
  await goTo(page, 'A1');
  await command(page, 'Filter');
  const search = page.getByRole('searchbox', { name: 'Search the values' });
  // By their place, since looking for a name among thousands of boxes keeps the page itself busy for seconds.
  const boxes = page.locator('.sc-values input');
  const find = async (words: string, count: number) => {
    await search.fill(words);
    await expect(boxes).toHaveCount(count + 1);
  };
  await find('o-02999', 1);
  await expect(page.getByRole('checkbox', { name: 'O-02999' })).toBeChecked();
  await search.press('Enter');
  await expect(page.getByText('1 of 3,000 rows show.').first()).toBeAttached();
  // Values ticked in searches stay ticked, and "All" means every value of the column.
  const again = async (steps: () => Promise<void>, rows: string) => {
    await goTo(page, 'A1');
    await page.keyboard.press('Alt+ArrowDown');
    await steps();
    await page.getByRole('button', { name: 'Apply' }).click();
    await expect(page.getByText(`${rows} of 3,000 rows show.`).first()).toBeAttached();
  };
  const all = boxes.first();
  await again(async () => {
    await find('o-02998', 1);
    await page.getByRole('checkbox', { name: 'O-02998' }).check();
    await find('', 2000);
  }, '2');
  await again(async () => {
    await all.check();
    await all.uncheck();
    await find('o-02999', 1);
    await expect(page.getByRole('checkbox', { name: 'O-02999' })).not.toBeChecked();
    await find('', 2000);
    await boxes.nth(1).check();
  }, '1');
  // One that was unticked in a search is not meant by a search that finds too many to list.
  await again(async () => {
    await all.check();
    await all.uncheck();
    await find('o-02999', 1);
    await boxes.nth(1).check();
    await find('', 2000);
  }, '1');
  await again(async () => {
    await find('o-02999', 1);
    await boxes.nth(1).uncheck();
    await find('o-', 2000);
    await boxes.nth(1).check();
  }, '1');
  // More than one filter can name is not cut short in silence.
  await goTo(page, 'A1');
  await page.keyboard.press('Alt+ArrowDown');
  await search.fill('o-');
  await expect(page.locator('.sc-values label').first()).toHaveText('All that were found');
  await all.check();
  await search.press('Enter');
  await expect(page.getByText(/Too many values have this in them/)).toBeVisible();
});
