// Nothing that a person types is lost: not when the page reloads in the middle of a word, and not while
// the engine is away.
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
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
const field = (page: Page, cell: string) =>
  page.getByRole('textbox', { name: new RegExp(`^(Edit|Contents of) ${cell}$`) });
const read = async (engine: Engine, range: string) =>
  (
    await engine.tool<{ cells: string[] }>('read_range', { path: BOOK, range: `Inputs!${range}` })
  ).cells.join('\n');
const away = (page: Page) =>
  page
    .getByText('The canvas has stopped. Your workbook stays here, and is saved once it is back.')
    .first();

test.beforeEach(async ({ page, engine }) => {
  const book = await engine.tool<{ canvas: string }>('open_workbook', { path: BOOK });
  await page.goto(book.canvas);
  await page.getByRole('grid').waitFor();
});

test('what is typed in a cell stays when the page reloads', async ({ page, engine }) => {
  await goTo(page, 'H20');
  await expect(page.getByText('Saved', { exact: true })).toBeVisible();
  await page.keyboard.type('half a word');
  await expect(page.getByText('Not saved', { exact: true })).toBeVisible();
  await page.reload();
  await page.getByRole('grid').waitFor();
  await expect.poll(() => read(engine, 'H20')).toContain('half a word');

  // A formula may be half written, so it opens again as it was.
  await goTo(page, 'H21');
  await page.keyboard.type('=SUM(B2');
  await page.reload();
  await expect(field(page, 'H21').first()).toHaveValue('=SUM(B2');
  expect(await read(engine, 'H21')).not.toContain('SUM');
  await page.keyboard.type(':B4)');
  await page.keyboard.press('Enter');
  await expect.poll(() => read(engine, 'H21')).toContain('=SUM(B2:B4)');
  await page.reload();
  await page.getByRole('grid').waitFor();
  await expect(page.getByText('Saved', { exact: true })).toBeVisible();
});

test('a question that was not sent stays when the page reloads', async ({ page }) => {
  await goTo(page, 'B3');
  await page.keyboard.press('Alt+a');
  const question = page.getByRole('textbox', { name: /^Ask AI about/ });
  await question.fill('Why is this so');
  await page.reload();
  await expect(question).toHaveValue('Why is this so');
  await question.press('End');
  await question.pressSequentially(' low?');
  await question.press('Control+Enter');
  await expect(page.getByText('Why is this so low?')).toBeVisible();
  await page.reload();
  await page.getByRole('grid').waitFor();
  await expect(question).toBeHidden();
});

test('work goes on while the engine is away, and is saved once it is back', async ({
  page,
  engine,
}) => {
  await goTo(page, 'H20');
  await page.keyboard.type('before and ');
  engine.crash();
  await expect(away(page)).toBeVisible();
  await page.keyboard.type('after');
  await page.keyboard.press('Enter');
  await page.keyboard.type('12');
  await page.keyboard.press('Enter');
  await page.keyboard.type('=H21*2');
  await page.keyboard.press('Enter');
  await expect(page.locator('.sc-sheet [data-cell="H22"]')).toContainText('24');
  await expect(page.getByText('Offline', { exact: true })).toBeVisible();

  // The browser asks before it closes the only page that has this.
  const asked = page.waitForEvent('dialog');
  const closing = page.close({ runBeforeUnload: true });
  await (await asked).dismiss();
  await closing;

  const next = await Engine.join(engine.root);
  try {
    await next.tool('open_workbook', { path: BOOK });
    await expect(page.getByText('Saved', { exact: true })).toBeVisible({ timeout: 20_000 });
    await expect.poll(() => read(next, 'H20:H22')).toMatch(/before and after[^]*12[^]*=H21\*2/);
    await expect(page.getByRole('alert')).toHaveCount(0);
  } finally {
    next.crash();
  }
});

test('an edit right before the engine and the page go away is there again', async ({
  page,
  context,
  engine,
}) => {
  const address = page.url();
  await goTo(page, 'H20');
  await page.keyboard.type('saved before');
  await page.keyboard.press('Enter');
  const file = join(engine.root, BOOK, 'sheets/inputs.cells');
  await expect.poll(() => readFileSync(file, 'utf8')).toContain('saved before');
  await page.keyboard.type('at the last moment');
  await page.keyboard.press('Enter');
  engine.crash();
  await expect(away(page)).toBeVisible();
  await page.close({ runBeforeUnload: false });
  expect(readFileSync(file, 'utf8')).not.toContain('at the last moment');

  const next = await Engine.join(engine.root);
  try {
    await next.tool('open_workbook', { path: BOOK });
    const again = await context.newPage();
    await again.goto(address);
    await expect(again.getByText('Saved', { exact: true })).toBeVisible();
    await expect.poll(() => read(next, 'H20:H21')).toMatch(/saved before[^]*at the last moment/);
    await expect(again.getByRole('alert')).toHaveCount(0);
  } finally {
    next.crash();
  }
});

test('the notice of a stopped canvas has the whole line, and panels keep their heading', async ({
  page,
  engine,
}) => {
  await page.getByRole('button', { name: 'Conditional formats' }).click();
  engine.crash();
  await expect(away(page)).toBeVisible();
  const { width } = page.viewportSize()!;
  await expect(page.locator('.dc-connection-banner')).toHaveCSS('width', `${width}px`);
  await page
    .getByRole('button', { name: /^Close/ })
    .first()
    .click();
  await expect(page.getByRole('region', { name: 'Conditional formats' })).toBeHidden();
});

test('finished edits are there again when the page closed while the engine was away', async ({
  page,
  context,
  engine,
}) => {
  const address = page.url();
  await goTo(page, 'H20');
  engine.crash();
  await expect(away(page)).toBeVisible();
  await page.keyboard.type('kept');
  await page.keyboard.press('Enter');
  await page.keyboard.type('=6*7');
  await page.keyboard.press('Enter');
  await expect(page.locator('.sc-sheet [data-cell="H21"]')).toContainText('42');
  await page.close({ runBeforeUnload: false });

  const next = await Engine.join(engine.root);
  try {
    await next.tool('open_workbook', { path: BOOK });
    const again = await context.newPage();
    await again.goto(address);
    await expect(again.getByText('Saved', { exact: true })).toBeVisible();
    await expect.poll(() => read(next, 'H20:H21')).toMatch(/kept[^]*=6\*7/);
    await expect(again.getByRole('alert')).toHaveCount(0);
    // It can be taken back, and does not come a second time.
    await again.getByRole('button', { name: 'Undo', exact: true }).click();
    await expect.poll(() => read(next, 'H20:H21')).not.toContain('=6*7');
    await again.reload();
    await expect(again.getByText('Saved', { exact: true })).toBeVisible();
    expect(await read(next, 'H20:H21')).not.toContain('=6*7');
  } finally {
    next.crash();
  }
});
