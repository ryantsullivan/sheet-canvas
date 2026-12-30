// The page of all workbooks, on a real project folder: a person makes, opens, renames, copies and deletes
// workbooks there without Claude.
import { AxeBuilder } from '@axe-core/playwright';
import { expect, test as base, type Page } from '@playwright/test';
import { existsSync, mkdtempSync, readFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { Engine, hook, project } from './engine';

const test = base.extend<{ engine: Engine }>({
  // eslint-disable-next-line no-empty-pattern
  engine: async ({}, run) => {
    const engine = await Engine.join(mkdtempSync(join(tmpdir(), 'sheet-home-')));
    await run(engine);
    await engine.stop();
  },
});

/** The address of the page, with the sign-in that a link of Claude's carries. */
const home = async (engine: Engine, book: string) => {
  const { canvas } = await engine.tool<{ canvas: string }>('open_workbook', { path: book });
  const url = new URL(canvas);
  url.searchParams.delete('sheet');
  return url.href;
};
const card = (page: Page, title: string) => page.getByRole('link', { name: new RegExp(`^${title}, `) }); // prettier-ignore
const title = (page: Page) => page.getByRole('textbox', { name: 'Title of a new workbook' });

test('a person makes a workbook from its title and begins in it', async ({ page, engine }) => {
  // Any link signs the browser in, and here there is no workbook to have one of.
  await engine.tool('new_workbook', { path: 'first.sheet', name: 'First' });
  await page.goto(await home(engine, 'first.sheet'));
  await card(page, 'First').press('Delete');
  await expect(page.getByText('There are no workbooks in this project yet.')).toBeVisible();
  expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);

  await title(page).fill('Café budget: 2027');
  await title(page).press('Enter');
  await expect(page.getByRole('grid', { name: 'Sheet1' })).toBeVisible();
  await expect(page).toHaveTitle('Café budget: 2027');
  expect(existsSync(join(engine.root, 'café-budget-2027.sheet/workbook.json'))).toBe(true);

  const steps = page.getByRole('region', { name: 'Where to begin' });
  await expect(steps.getByRole('button')).toHaveText(['Ask AI to build it', 'Start with a small budget', 'Open an Excel file', '']); // prettier-ignore
  await steps.getByRole('button', { name: 'Start with a small budget' }).click();
  await expect(page.locator('[data-cell="D5"]')).toContainText('0');
  await expect(steps).toBeHidden();
  await page.keyboard.press('Control+z');
  await expect(steps).toBeVisible();
  await steps.getByRole('button', { name: 'Close' }).click();
  await page.reload();
  await page.getByRole('grid').waitFor();
  await expect(steps).toBeHidden();
});

test('workbooks are renamed, copied and deleted on their page', async ({ page, engine }) => {
  const { version } = await engine.tool<{ version: string }>('new_workbook', { path: 'plans/one.sheet', name: 'One' }); // prettier-ignore
  await engine.tool('write_range', { path: 'plans/one.sheet', version, blocks: [{ at: 'Sheet1!A1', values: [['Rent', 1200]] }] }); // prettier-ignore
  await page.goto(await home(engine, 'plans/one.sheet'));
  await expect(card(page, 'One')).toHaveAccessibleName(/1 sheet, changed just now/);
  await expect
    .poll(() =>
      page.locator('.dc-file-picture img').evaluate((img: HTMLImageElement) => img.naturalWidth),
    ) // prettier-ignore
    .toBe(640);

  await card(page, 'One').press('F2');
  await page.getByRole('textbox', { name: 'Title of the workbook' }).fill('Rent and food');
  await page.keyboard.press('Enter');
  await expect(card(page, 'Rent and food')).toBeFocused();
  await expect
    .poll(() => readFileSync(join(engine.root, 'plans/one.sheet/workbook.json'), 'utf8'))
    .toContain('Rent and food');
  // Claude hears that it was the person.
  const read = await engine.tool<{ changedByOthers?: unknown }>('read_range', { path: 'plans/one.sheet', range: 'Sheet1!A1' }); // prettier-ignore
  expect(JSON.stringify(read.changedByOthers ?? null)).toMatch(/title|name/);

  await page.getByRole('button', { name: 'More for Rent and food' }).click();
  await page.getByRole('menuitem', { name: 'Duplicate' }).click();
  await expect(card(page, 'Rent and food copy')).toBeFocused();
  const copy = join(engine.root, 'plans/rent-and-food-copy.sheet');
  expect(readFileSync(join(copy, 'sheets/sheet1.cells'), 'utf8')).toContain('1200');

  await page.keyboard.press('Delete');
  await expect(card(page, 'Rent and food copy')).toHaveCount(0);
  expect(existsSync(copy)).toBe(false);
  await page.getByRole('button', { name: 'Undo' }).click();
  await expect(card(page, 'Rent and food copy')).toBeVisible();
  expect(existsSync(copy)).toBe(true);

  // Claude's new ones show up by themselves.
  await engine.tool('new_workbook', { path: 'two.sheet', name: 'Two' });
  await expect(card(page, 'Two')).toBeVisible({ timeout: 10_000 });
});

test('an Excel file opens as a workbook', async ({ page, engine }) => {
  const root = project('examples/bike-share.sheet');
  const other = await Engine.join(root);
  const made = await other.tool<{ file: string }>('export', { path: 'bike-share.sheet' });
  const bytes = readFileSync(join(root, made.file));
  await other.stop();
  await engine.tool('new_workbook', { path: 'first.sheet', name: 'First' });
  await page.goto(await home(engine, 'first.sheet'));

  const choose = page.locator('input[type=file]');
  await choose.setInputFiles({
    name: 'notes.pdf',
    mimeType: 'application/pdf',
    buffer: Buffer.from('a'),
  });
  await expect(page.getByRole('alert')).toContainText('notes.pdf is not an Excel file.');
  await choose.setInputFiles({ name: 'old.xls', mimeType: '', buffer: Buffer.from('a') });
  await expect(page.getByRole('alert')).toContainText('save it as an Excel workbook (.xlsx)');
  await choose.setInputFiles({ name: 'bad.xlsx', mimeType: '', buffer: Buffer.from('a') });
  await expect(page.getByRole('alert')).toContainText('was not imported');
  await choose.setInputFiles({ name: 'Bike plan.xlsx', mimeType: '', buffer: bytes });
  await expect(page.getByRole('tab', { name: 'Inputs' })).toBeVisible({ timeout: 20_000 });
  await expect(page).toHaveTitle('Bike plan');
  expect(existsSync(join(engine.root, 'bike-plan.sheet/workbook.json'))).toBe(true);
});

test('the page of all files makes, renames, copies and deletes workbooks too', async ({
  page,
  engine,
}) => {
  await engine.tool('new_workbook', { path: 'plans/one.sheet', name: 'One', sheets: ['A', 'B'] });
  const { canvas } = await engine.tool<{ canvas: string }>('open_workbook', { path: 'plans/one.sheet' }); // prettier-ignore
  await page.goto(canvas);
  const all = page.getByRole('link', { name: 'All files' });
  await expect(all).toHaveAttribute('href', /\/k\/home\//);
  await all.click();
  await expect(card(page, 'One')).toHaveAccessibleName(/2 sheets/);

  await page.getByRole('textbox', { name: /^Title of a new/ }).fill('Trip costs');
  await page.keyboard.press('Enter');
  await expect(page.getByRole('grid', { name: 'Sheet1' })).toBeVisible();
  await expect(page).toHaveTitle('Trip costs');
  const made = page.url();
  expect(existsSync(join(engine.root, 'trip-costs.sheet/workbook.json'))).toBe(true);

  await page.getByRole('link', { name: 'All files' }).click();
  await card(page, 'One').press('F2');
  await page.keyboard.press('Control+a');
  await page.keyboard.type('Two');
  await page.keyboard.press('Enter');
  await expect(card(page, 'Two')).toBeVisible();
  await page.getByRole('button', { name: 'More for Two' }).click();
  await page.getByRole('menuitem', { name: 'Duplicate' }).click();
  await expect(card(page, 'Two copy')).toBeVisible();
  expect(existsSync(join(engine.root, 'plans/two-copy.sheet/sheets/a.cells'))).toBe(true);

  // Claude has it open, and nobody shows it.
  await engine.tool('open_workbook', { path: 'trip-costs.sheet' });
  await card(page, 'Trip costs').press('Delete');
  await expect(card(page, 'Trip costs')).toHaveCount(0);
  expect(existsSync(join(engine.root, 'trip-costs.sheet'))).toBe(false);

  // Its link says so, and opens it again once it is back.
  const old = await page.context().newPage();
  await old.goto(made);
  await expect(old.getByRole('heading', { name: 'This workbook is not here.' })).toBeVisible();
  await page.getByRole('button', { name: 'Undo' }).first().click();
  await expect(card(page, 'Trip costs')).toBeVisible();
  await old.bringToFront();
  await expect(old.getByRole('grid', { name: 'Sheet1' })).toBeVisible({ timeout: 15_000 });
});

test('the page of all files opens an Excel file, finds a cell in it and goes there', async ({
  page,
  engine,
}) => {
  const root = project('examples/bike-share.sheet');
  const other = await Engine.join(root);
  const made = await other.tool<{ file: string }>('export', { path: 'bike-share.sheet' });
  const bytes = readFileSync(join(root, made.file));
  await other.stop();
  const { canvas } = await engine.tool<{ canvas: string }>('new_workbook', { path: 'first.sheet', name: 'First' }); // prettier-ignore
  await page.goto(canvas);
  await page.getByRole('link', { name: 'All files' }).click();
  await expect(card(page, 'First')).toBeVisible();
  const drop = (name: string, body: string) =>
    page.evaluate(
      ([name, body]) => {
        const dataTransfer = new DataTransfer();
        dataTransfer.items.add(new File([Uint8Array.from(atob(body), (c) => c.charCodeAt(0))], name)); // prettier-ignore
        document.body.dispatchEvent(new DragEvent('drop', { dataTransfer, bubbles: true, cancelable: true })); // prettier-ignore
      },
      [name, body] as const,
    );
  await drop('Damaged.xlsx', btoa('no zip'));
  await expect(page.getByRole('alert')).toContainText('was not imported');
  await drop('Bike plan.xlsx', bytes.toString('base64'));
  await expect(page.getByRole('tab', { name: 'Inputs' })).toBeVisible({ timeout: 20_000 });
  await expect(page).toHaveTitle('Bike plan');

  await page.getByRole('link', { name: 'All files' }).click();
  await page.getByRole('searchbox').fill('fixed cost');
  await page.getByRole('link', { name: /Inputs, row 7/ }).click();
  await expect(page.getByRole('textbox', { name: 'Go to a cell, range or name' })).toHaveValue(/^A7/); // prettier-ignore
  expect(page.url()).not.toContain('at=');
  // A workbook that opens with a dashboard goes there too.
  const plan = new URL(page.url());
  plan.searchParams.set('at', 'Inputs!B4:C4');
  await page.getByRole('tab', { name: 'Summary' }).click();
  await page.goto(plan.href);
  await expect(page.getByRole('textbox', { name: 'Go to a cell, range or name' })).toHaveValue(/^B4/); // prettier-ignore
});

test('what is asked on the page of all files wakes AI, and its answer comes back', async ({
  page,
  engine,
}) => {
  const { canvas } = await engine.tool<{ canvas: string }>('new_workbook', { path: 'first.sheet', name: 'First' }); // prettier-ignore
  const listens = hook(engine, 'listen', { hook_event_name: 'SessionStart' });
  await page.goto(canvas);
  await page.getByRole('link', { name: 'All files' }).click();
  await page.getByRole('button', { name: 'Ask AI' }).click();
  await page.keyboard.type('Which workbook has the rent?');
  await page.keyboard.press('Control+Enter');
  const woken = await listens;
  expect(woken.code).toBe(2);
  expect(woken.text).toContain('Which workbook has the rent?');
  void hook(engine, 'listen', {
    hook_event_name: 'Stop',
    last_assistant_message: 'It is in First.',
  });
  await expect(page.getByText('It is in First.')).toBeVisible({ timeout: 10_000 });
});
