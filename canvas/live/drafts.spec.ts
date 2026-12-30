// A first draft by Claude: asked for from an empty workbook, and written around what the person types.
import { AxeBuilder } from '@axe-core/playwright';
import { expect, test as base, type Page } from '@playwright/test';
import { existsSync, mkdtempSync, readFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { Engine, hook } from './engine';

const BOOK = 'vans.sheet';
interface Written {
  version: string;
  suggestion?: string;
}
interface Asks {
  asks: { id: string; text: string; begins?: boolean; files?: string[]; file: { path: string } }[];
}

const test = base.extend<{ engine: Engine }>({
  // Every test begins on the page of an empty workbook.
  engine: [
    async ({ page }, run) => {
      const engine = await Engine.join(mkdtempSync(join(tmpdir(), 'sheet-drafts-')));
      const { canvas } = await engine.tool<{ canvas: string }>('new_workbook', { path: BOOK, name: 'Vans' }); // prettier-ignore
      await page.goto(canvas);
      await page.getByRole('grid').waitFor();
      await run(engine);
      await engine.stop();
    },
    { auto: true },
  ],
});
const cell = (page: Page, name: string) => page.locator(`.sc-sheet [data-cell="${name}"]`);
const type = async (page: Page, at: string, text: string) => {
  const box = page.getByRole('textbox', { name: 'Go to a cell, range or name' });
  await box.fill(at);
  await box.press('Enter');
  await expect(page.locator('.sc-sheet :focus')).toHaveCount(1);
  await page.keyboard.type(text);
  await page.keyboard.press('Enter');
  await expect(page.getByText('Saved', { exact: true })).toBeVisible();
};
const write = async (engine: Engine, at: string, values: unknown) => {
  const { version } = await engine.tool<Written>('read_range', { path: BOOK, range: 'Sheet1!A1:F9' }); // prettier-ignore
  return engine.tool<Written>('write_range', { path: BOOK, version, reason: 'The draft', blocks: [{ at, values }] }); // prettier-ignore
};
const asks = async (page: Page) =>
  ((await (await page.request.get(new URL('/api/home/asks', page.url()).href)).json()) as Asks)
    .asks;
const need = (page: Page) => page.getByRole('textbox', { name: 'What do you need?' });
const openForm = (page: Page) => page.getByRole('button', { name: 'Ask AI to build it' }).click(); // prettier-ignore

test('asking for the whole workbook sends the words and the files', async ({ page, engine }) => {
  await openForm(page);
  await expect(need(page)).toBeFocused();
  expect((await new AxeBuilder({ page }).include('.sc-draft').analyze()).violations).toEqual([]);
  const send = page.getByRole('button', { name: 'Draft the workbook' });
  await send.click();
  await expect(page.getByRole('alert')).toContainText('Say what you need, or give the AI files');

  // The words stay when the form is left, and when the page loads again.
  await need(page).fill('A budget for two vans');
  // This key accepts a suggestion, and sends nothing.
  await page.keyboard.press('Control+Alt+Enter');
  await expect(need(page)).toBeEditable();
  expect(await asks(page)).toEqual([]);
  await page.keyboard.press('Escape');
  await expect(need(page)).toBeHidden();
  await page.reload();
  await openForm(page);
  await expect(need(page)).toHaveValue('A budget for two vans');

  await page.getByLabel('Files for the AI to work from').setInputFiles([
    { name: 'prices.csv', mimeType: 'text/csv', buffer: Buffer.from('van,price\nA,24000\n') },
    { name: 'old.csv', mimeType: 'text/csv', buffer: Buffer.from('a\n1\n') },
  ]);
  await page.getByRole('button', { name: 'Take out old.csv' }).click();

  // What does not go through is still there to send again.
  await page.route('**/api/home/ask', (route) => route.abort());
  await send.click();
  await expect(page.getByRole('alert')).toContainText('The AI was not asked');
  await expect(need(page)).toHaveValue('A budget for two vans');
  await page.unroute('**/api/home/ask');
  await page.keyboard.press('Control+Enter');

  await expect(need(page)).toBeHidden();
  await expect(page.getByRole('region', { name: 'First version by the AI' })).toContainText('A first version from 1 file'); // prettier-ignore
  await expect(page.locator('.sc-sheet :focus')).toHaveCount(1);
  const [ask, ...others] = await asks(page);
  expect(others).toEqual([]);
  expect(ask).toMatchObject({ text: 'A budget for two vans', begins: true, file: { path: BOOK } });
  expect(readFileSync(join(engine.root, ask!.files![0]!), 'utf8')).toContain('24000');
  // It is not a comment on a cell.
  expect(existsSync(join(engine.root, BOOK, 'comments'))).toBe(false);
});

test('what a person types while AI drafts stays, and the draft goes on', async ({
  page,
  engine,
}) => {
  await openForm(page);
  await need(page).fill('A budget for two vans');
  await page.keyboard.press('Control+Enter');
  await expect(need(page)).toBeHidden();
  // Before Claude has begun, and even after a turn that was about something else.
  await type(page, 'E1', 'My note');
  void hook(engine, 'listen');
  await page.waitForTimeout(1500);

  const first = await write(engine, 'Sheet1!A1', [['Item', 'Cost'], ['Van', 24000]]); // prettier-ignore
  expect(first.suggestion).toBeUndefined();
  await expect(cell(page, 'B2')).toContainText('24000');
  await type(page, 'E2', 'Ask about tires');
  const second = await write(engine, 'Sheet1!A3', [['Tools', 3000], ['Total', '=SUM(B2:B3)']]); // prettier-ignore
  expect(second.suggestion).toBeUndefined();
  await expect(cell(page, 'B4')).toContainText('27000');

  // What would take the person's words away waits for them.
  const over = await write(engine, 'Sheet1!E1', 'Notes');
  expect(over.suggestion).toBeTruthy();
  await expect(cell(page, 'E1')).toContainText('My note');
  await expect(cell(page, 'E2')).toContainText('Ask about tires');
});

test('a request that is taken back leaves the workbook to the person', async ({ page, engine }) => {
  await openForm(page);
  await need(page).fill('A budget for two vans');
  const expected = page.waitForResponse('**/api/sheet/draft');
  await page.keyboard.press('Control+Enter');
  expect((await expected).ok()).toBe(true);
  await type(page, 'E1', 'My budget');
  const [ask] = await asks(page);
  // From the page, since the canvas takes such a request from nowhere else.
  const dropped = await page.evaluate(async (id) => {
    const headers = { 'content-type': 'application/json' };
    const body = JSON.stringify({ id });
    return (await fetch('/api/home/ask/drop', { method: 'POST', headers, body })).ok;
  }, ask!.id);
  expect(dropped).toBe(true);
  // The turn that made this workbook ends too. Alone it would leave the request as it is.
  void hook(engine, 'listen');
  await page.waitForTimeout(1500);
  const later = await write(engine, 'Sheet1!A1', 'Item');
  expect(later.suggestion).toBeTruthy();
});

test('once the turn of a draft is over, changes wait for the person again', async ({
  page,
  engine,
}) => {
  const first = await write(engine, 'Sheet1!A1', [['Item', 'Cost'], ['Van', 24000]]); // prettier-ignore
  expect(first.suggestion).toBeUndefined();
  await type(page, 'E1', 'My note');
  // The hook runs as the turn ends.
  void hook(engine, 'listen');
  await page.waitForTimeout(1500);
  const later = await write(engine, 'Sheet1!A3', 'Tools');
  expect(later.suggestion).toBeTruthy();
});

test('a turn that ends right after it made the workbook counts as well', async ({ page }) => {
  const engine = await Engine.join(mkdtempSync(join(tmpdir(), 'sheet-drafts-')));
  try {
    const { canvas } = await engine.tool<{ canvas: string }>('new_workbook', { path: BOOK, name: 'Vans' }); // prettier-ignore
    await write(engine, 'Sheet1!A1', 'Item');
    void hook(engine, 'listen');
    await page.goto(canvas);
    await type(page, 'E1', 'My note');
    await page.waitForTimeout(1500);
    const later = await write(engine, 'Sheet1!A3', 'Tools');
    expect(later.suggestion).toBeTruthy();
  } finally {
    await engine.stop();
  }
});

test('a workbook that was begun from files keeps what is typed before AI begins', async ({
  page,
  engine,
}) => {
  const all = await page.getByRole('link', { name: 'All files' }).getAttribute('href');
  await page.goto(new URL(all!, page.url()).href);
  await page.getByRole('button', { name: 'Start from files' }).click();
  await page.getByRole('textbox', { name: 'Title of the new file' }).fill('Two vans');
  await page.getByLabel('Files for the AI', { exact: true }).first().setInputFiles({ name: 'a.csv', mimeType: 'text/csv', buffer: Buffer.from('a') }); // prettier-ignore
  const expected = page.waitForResponse('**/api/sheet/draft');
  await page.getByRole('button', { name: /ask the AI$/ }).click();
  expect((await expected).ok()).toBe(true);
  await type(page, 'E1', 'My note');
  const path = 'two-vans.sheet';
  const { version } = await engine.tool<Written>('open_workbook', { path });
  const first = await engine.tool<Written>('write_range', { path, version, reason: 'The draft', blocks: [{ at: 'Sheet1!A1', values: 'Item' }] }); // prettier-ignore
  expect(first.suggestion).toBeUndefined();
  await expect(cell(page, 'E1')).toContainText('My note');
});
