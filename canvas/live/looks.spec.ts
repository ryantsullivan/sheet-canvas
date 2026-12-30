// Words in a cell with a look or a link of their own, on a real workbook.
import { expect, test as base, type Page } from '@playwright/test';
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
const held = async (engine: Engine, range: string) =>
  (await engine.tool<{ cells: string[] }>('read_range', { path: BOOK, range })).cells.join('\n');
const field = (page: Page, cell: string) => page.getByRole('textbox', { name: `Edit ${cell}` });
/** Selects a part of what is typed. */
const pick = (page: Page, cell: string, words: string) =>
  field(page, cell).evaluate((el: HTMLTextAreaElement, words) => {
    const at = el.value.indexOf(words);
    el.setSelectionRange(at, at + words.length);
  }, words);
const tool = (page: Page, name: string) =>
  page.getByRole('toolbar', { name: 'Format' }).getByRole('button', { name, exact: true });

test.beforeEach(async ({ page, engine, context }) => {
  // Nothing outside is asked for.
  await context.route(/\.example/, (route) => route.fulfill({ body: 'There' }));
  const book = await engine.tool<{ canvas: string }>('open_workbook', { path: BOOK });
  await page.goto(book.canvas);
  await page.getByRole('grid').waitFor();
  await page.getByRole('tab', { name: 'Stations' }).click();
  await page.getByRole('grid', { name: 'Stations' }).waitFor();
});

test('words are bold, colored and linked while they are typed', async ({ page, engine }) => {
  await goTo(page, 'H30');
  await page.keyboard.type('Late: see the invoice');
  await pick(page, 'H30', 'Late');
  await expect(tool(page, 'Bold')).toHaveAttribute('aria-pressed', 'false');
  await page.keyboard.press('Control+b');
  await expect(tool(page, 'Bold')).toHaveAttribute('aria-pressed', 'true');
  await tool(page, 'Text color').click();
  await page.getByRole('menuitemradio', { name: 'Accent' }).first().click();
  // The text is still being typed, with the same words selected.
  await expect(field(page, 'H30')).toBeFocused();
  await pick(page, 'H30', 'the invoice');
  await page.keyboard.press('Control+k');
  const dialog = page.getByRole('dialog', { name: 'Link these words' });
  await dialog.getByRole('textbox', { name: 'Where it leads' }).fill('tea.example/7');
  await page.keyboard.press('Enter');
  await expect(field(page, 'H30')).toBeFocused();
  await page.keyboard.press('Enter');
  await expect
    .poll(() => held(engine, 'Stations!H30'))
    .toMatch(
      /H30 {2}md"\[\*\*Late\*\*\]\{[^}]+\}: see \[the invoice\]\(https:\/\/tea\.example\/7\)"/,
    );

  await goTo(page, 'H30');
  await page.keyboard.press('F2');
  await page.keyboard.press('Escape');

  // The words lead there with Ctrl, the card of the cell does, and so does Alt+Enter.
  await goTo(page, 'H30');
  const card = page.getByRole('group', { name: 'Link' });
  const [opened] = await Promise.all([
    page.waitForEvent('popup'),
    card.getByRole('button', { name: 'tea.example/7' }).click(),
  ]);
  await expect(opened).toHaveURL('https://tea.example/7');
  await opened.close();
  await goTo(page, 'H30');
  const [again] = await Promise.all([page.waitForEvent('popup'), page.keyboard.press('Alt+Enter')]);
  await again.close();
});

test('a click with Ctrl opens the words under it', async ({ page, engine }) => {
  const { version } = await engine.tool<{ version: number }>('open_workbook', { path: BOOK });
  const values = [[{ md: '[one](https://one.example) [two](https://two.example)' }]];
  await engine.tool('write_range', {
    path: BOOK,
    version,
    mode: 'direct',
    blocks: [{ at: 'Stations!H30', values }],
  });
  await goTo(page, 'H30');
  const card = page.getByRole('group', { name: 'Links' });
  await expect(card.getByRole('button')).toHaveText(['one.example', 'two.example']);
  const cell = await page.locator('.sg-editor').boundingBox();
  const at = async (x: number) => {
    const [next] = await Promise.all([
      page.waitForEvent('popup'),
      page.mouse.click(cell!.x + x, cell!.y + cell!.height / 2),
    ]);
    const url = next.url();
    await next.close();
    return url;
  };
  await page.keyboard.down('Control');
  expect(await at(14)).toContain('one.example');
  expect(await at(42)).toContain('two.example');
  await page.keyboard.up('Control');
});

test('words from another program keep their look', async ({ page, engine }) => {
  await goTo(page, 'H30');
  await page.evaluate(() => {
    const data = new DataTransfer();
    data.setData('text/plain', 'Late invoice\t12\nAll bold\tsee here');
    data.setData(
      'text/html',
      `<style>.font5 { color: #c00000; font-weight: 700 }</style><table>
        <tr><td><font class="font5">Late</font>  invoice </td><td><b>12</b></td></tr>
        <tr><td><b>All <i>bold</i></b></td><td>see <a href="https://tea.example/a">here</a></td></tr></table>`,
    );
    document.activeElement!.dispatchEvent(
      new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true }),
    );
  });
  await expect
    .poll(() => held(engine, 'Stations!H30:I31'))
    .toContain('H30  md"[**Late**]{#c00000} invoice"');
  const cells = await held(engine, 'Stations!H30:I31');
  expect(cells).toContain('I30  12');
  expect(cells).toContain('H31  md"All *bold*"');
  expect(cells).toContain('I31  md"see [here](https://tea.example/a)"');
  // And from here to here.
  await goTo(page, 'H30');
  await page.keyboard.press('Control+c');
  await goTo(page, 'K30');
  await page.keyboard.press('Control+v');
  await expect
    .poll(() => held(engine, 'Stations!K30'))
    .toContain('K30  md"[**Late**]{#c00000} invoice"');
});
