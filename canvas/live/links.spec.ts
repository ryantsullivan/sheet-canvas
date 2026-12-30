// Links in cells on a real workbook: made, followed, changed and taken away.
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
const card = (page: Page) => page.getByRole('group', { name: 'Link' });
const choose = async (page: Page, ...names: string[]) => {
  // A dialog that was closed gives the keys back a moment later.
  await expect(page.locator('.sc-sheet :focus')).toHaveCount(1);
  await page.keyboard.press('Shift+F10');
  for (const name of names)
    await page.getByRole('menuitem', { name: new RegExp(`^${name}($| Alt)`) }).click();
};

test.beforeEach(async ({ page, engine, context }) => {
  // Nothing outside is asked for.
  await context.route(/\.example/, (route) => route.fulfill({ body: 'There' }));
  const book = await engine.tool<{ canvas: string }>('open_workbook', { path: BOOK });
  await page.goto(book.canvas);
  await page.getByRole('grid').waitFor();
  await page.getByRole('tab', { name: 'Stations' }).click();
  await page.getByRole('grid', { name: 'Stations' }).waitFor();
});

test('a cell leads to a page on the web', async ({ page, engine }) => {
  await goTo(page, 'H30');
  await choose(page, 'Add a link');
  const field = page.getByRole('textbox', { name: 'Where it leads' });
  await field.fill('no address');
  await expect(page.getByText('This is no address')).toBeVisible();
  await field.fill('rides.example/map');
  await expect(page.getByText('Opens https://rides.example/map')).toBeVisible();
  await field.press('Enter');
  await expect
    .poll(() => held(engine, 'Stations!H30'))
    .toContain('"rides.example/map"  link:https://rides.example/map');
  await expect(card(page)).toBeVisible();

  const opened = async (act: () => Promise<void>) => {
    const [next] = await Promise.all([page.waitForEvent('popup'), act()]);
    await expect(next).toHaveURL('https://rides.example/map');
    await next.close();
  };
  await opened(() => card(page).getByRole('button', { name: 'rides.example/map' }).click());
  await goTo(page, 'H30');
  await opened(() => page.keyboard.press('Alt+Enter'));

  await card(page).getByRole('button', { name: 'Remove the link' }).click();
  await expect(card(page)).toBeHidden();
  await expect.poll(() => held(engine, 'Stations!H30')).not.toContain('link:');
});

test('a cell leads to other cells, and says when they are gone', async ({ page, engine }) => {
  await goTo(page, 'H30');
  await page.keyboard.type('Go');
  await page.keyboard.press('Enter');
  await goTo(page, 'H30');
  await choose(page, 'Add a link');
  await page.getByRole('textbox', { name: 'Where it leads' }).fill('A3');
  await expect(page.getByText('Goes to A3 on this sheet')).toBeVisible();
  await page.keyboard.press('Enter');
  await expect.poll(() => held(engine, 'Stations!H30')).toContain('"Go"  link:#A3');
  await choose(page, 'Link', 'Open the link');
  await expect(box(page)).toHaveValue('A3');

  await goTo(page, 'H30');
  await choose(page, 'Link', 'Change the link');
  const field = page.getByRole('textbox', { name: 'Where it leads' });
  await expect(field).toHaveValue('A3');
  await field.fill('Summary!A2');
  await field.press('Enter');
  await expect(card(page)).toContainText('Summary!A2');
  await page.getByRole('tab', { name: 'Summary' }).click({ button: 'right' });
  await page.getByRole('menuitem', { name: 'Delete' }).click();
  await expect(page.getByRole('tab', { name: 'Summary' })).toHaveCount(0);
  await page.getByRole('tab', { name: 'Stations' }).click();
  await goTo(page, 'H30');
  await page.keyboard.press('Alt+Enter');
  await expect(page.getByRole('alert')).toContainText('not in this workbook any more');
});

test('the card under the pointer changes the link of its own cell', async ({ page, engine }) => {
  await page.getByRole('tab', { name: 'Inputs' }).click();
  await goTo(page, 'A2');
  // Where the pointer has to be is where the field is when C5 is selected.
  await goTo(page, 'C5');
  await expect(card(page)).toBeVisible();
  const at = (await page.locator('.sg-editor').boundingBox())!;
  await goTo(page, 'A2');
  await expect(card(page)).toBeHidden();
  await page.mouse.move(at.x + 20, at.y + 10);
  await card(page).getByRole('button', { name: 'Change the link' }).click();
  const field = page.getByRole('textbox', { name: 'Where it leads' });
  await field.fill('rides.example/new');
  await field.press('Enter');
  await expect.poll(() => held(engine, 'Inputs!C5')).toContain('link:https://rides.example/new');
  expect(await held(engine, 'Inputs!A2')).not.toContain('link:');
});

test('a typed web address is a link, and Ctrl+click opens it', async ({ page }) => {
  await goTo(page, 'H30');
  await page.keyboard.type('https://rides.example');
  await page.keyboard.press('Enter');
  await goTo(page, 'H30');
  await expect(card(page)).toBeVisible();
  // It is what the cell says, so there is nothing to take away.
  await expect(card(page).getByRole('button')).toHaveCount(1);
  // The cell is near the end of the page, so its card is over it.
  const at = (await card(page).boundingBox())!;
  const opened = page.waitForEvent('popup');
  await page.keyboard.down('Control');
  await page.mouse.click(at.x + 40, at.y + at.height + 18);
  await page.keyboard.up('Control');
  await expect(await opened).toHaveURL('https://rides.example/');
});

test('a link in another file opens the chart, sheet or table that it shows', async ({
  page,
  engine,
}) => {
  const { canvas } = await engine.tool<{ canvas: string }>('open_workbook', { path: BOOK });
  const open = async (at: string) => {
    const url = new URL(canvas);
    url.searchParams.set('at', at);
    await page.goto(url.href);
    await page.getByRole('grid').waitFor();
  };
  await open('chart:rides-by-month');
  await expect(page.locator('[data-float="rides-by-month"]')).toBeVisible();
  await open('Inputs');
  await expect(page.getByRole('tab', { name: 'Inputs' })).toHaveAttribute('aria-selected', 'true');
  await expect(page.getByText('which is not in this workbook')).toHaveCount(0);
  await open('chart:gone');
  await expect(page.getByText(/chart:gone, which is not in this workbook/).first()).toBeVisible();
});
