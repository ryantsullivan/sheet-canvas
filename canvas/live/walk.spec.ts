import { readFile, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { AxeBuilder } from '@axe-core/playwright';
import { expect, test as base, type Page } from '@playwright/test';
import { Engine } from './engine';
import { openWalkthroughs } from './menus';

const BIKES = 'bike-share.sheet';
const KAYAKS = 'harbour-kayaks.sheet';

const test = base.extend<{ book: string; engine: Engine }>({
  book: [BIKES, { option: true }],
  engine: async ({ book }, run) => {
    const engine = await Engine.start(`examples/${book}`);
    await run(engine);
    await engine.stop();
  },
});

const show = async (page: Page, engine: Engine, path: string) => {
  const { canvas } = await engine.tool<{ canvas: string }>('open_workbook', { path });
  await page.goto(canvas);
  await page.getByRole('tab').first().waitFor();
};
const walk = (engine: Engine, args: object) =>
  engine.tool<{ shown: boolean; canvas?: string }>('walk_through', args);
const card = (page: Page) => page.locator('.sc-walk');
const press = (page: Page, name: string) =>
  card(page).getByRole('button', { name, exact: true }).click();
const goBox = (page: Page) => page.getByRole('textbox', { name: 'Go to a cell, range or name' });

/** What is lit, and the card, neither of which covers the other. */
const isClear = (page: Page) =>
  page.evaluate(() => {
    const own = document.querySelector('.sc-walk')!.getBoundingClientRect();
    const rings = [...document.querySelectorAll('.sc-walk-ring')];
    const boxes = rings.map((ring) => ring.getBoundingClientRect());
    return (
      boxes.length > 0 &&
      boxes.every(
        (box) =>
          own.left >= box.right || own.right <= box.left || own.top >= box.bottom || own.bottom <= box.top, // prettier-ignore
      )
    );
  });

const STOPS = [
  { at: 'Inputs!A2:B4', say: 'It starts with [the fleet](Inputs!B2).' },
  { at: 'Plan!A8:D8', say: 'Profit reaches [this](Plan!D8) in the third year.' },
  { at: ['chart:revenue-and-cost'], say: 'The chart has both lines.' },
  { at: 'TotalProfit', say: 'That is [the profit](TotalProfit) of three years.' },
];

test('AI walks the person through cells and a chart, and they step', async ({ page, engine }) => {
  await show(page, engine, BIKES);
  const out = await walk(engine, { path: BIKES, stops: STOPS });
  expect(out.shown).toBe(true);
  expect(out.canvas).toBeUndefined();

  await expect(card(page)).toContainText('1 of 4');
  await expect(card(page)).toContainText('It starts with the fleet 400.');
  await expect(page.getByRole('tab', { name: 'Inputs' })).toHaveAttribute('aria-selected', 'true');
  await expect.poll(() => isClear(page)).toBe(true);
  // It took no keys from where the person was.
  expect(await card(page).evaluate((el) => el.contains(document.activeElement))).toBe(false);
  await expect(card(page).getByRole('button', { name: 'Back' })).toHaveCount(0);

  await press(page, 'Next');
  await expect(page.getByRole('tab', { name: 'Plan' })).toHaveAttribute('aria-selected', 'true');
  await expect(goBox(page)).toHaveValue(/A8/);
  await expect.poll(() => isClear(page)).toBe(true);
  const { violations } = await new AxeBuilder({ page }).include('.sc-walk').analyze();
  expect(violations).toEqual([]);

  // The arrows step as well, from the card.
  await card(page).getByRole('button', { name: 'Next' }).press('ArrowRight');
  await expect(card(page)).toContainText('3 of 4');
  await expect.poll(() => isClear(page)).toBe(true);
  await card(page).getByRole('button', { name: 'Next' }).press('ArrowRight');
  await expect(card(page)).toContainText('4 of 4');
  await card(page).getByRole('button', { name: 'Done' }).press('ArrowLeft');
  await expect(card(page)).toContainText('3 of 4');
  // Back goes away at the first stop, and the keys stay on the card.
  await press(page, 'Back');
  await card(page).getByRole('button', { name: 'Back' }).press('Enter');
  await expect(card(page)).toContainText('1 of 4');
  await expect(card(page).getByRole('button', { name: 'Next' })).toBeFocused();
  for (let i = 0; i < 3; i++) await press(page, 'Next');

  // A value in the words is the cell's own, now.
  const profit = card(page).locator('.sc-walk-chip');
  const was = await profit.innerText();
  const { version } = await engine.tool<{ version: string }>('read_workbook', { path: BIKES });
  await engine.tool('write_range', {
    path: BIKES,
    version,
    mode: 'direct',
    blocks: [{ at: 'Inputs!B2', values: 800 }],
  });
  await expect(profit).not.toHaveText(was);

  await press(page, 'Done');
  await expect(card(page)).toHaveCount(0);
  await expect(page.locator('.sc-sheet :focus')).toHaveCount(1);
  // It is over, also when the page opens again.
  await page.reload();
  await page.getByRole('tab', { name: 'Plan' }).waitFor();
  await page.waitForTimeout(500);
  await expect(card(page)).toHaveCount(0);
});

test('one that AI made before the page opened waits there, and stays where it was left', async ({
  page,
  engine,
}) => {
  const out = await walk(engine, { path: BIKES, stops: STOPS });
  expect(out.shown).toBe(false);
  await page.goto(out.canvas!);
  await expect(card(page)).toContainText('1 of 4');
  await press(page, 'Next');
  await expect(card(page)).toContainText('2 of 4');
  await page.reload();
  await expect(card(page)).toContainText('2 of 4');
  await expect(page.getByRole('tab', { name: 'Plan' })).toHaveAttribute('aria-selected', 'true');
  // Another takes its place, from its start.
  await walk(engine, { path: BIKES, stops: STOPS.slice(3) });
  await expect(card(page)).toContainText('1 of 1');
});

test('it waits for what is being typed, and goes along with new rows', async ({ page, engine }) => {
  await show(page, engine, BIKES);
  await page.getByRole('tab', { name: 'Stations' }).click();
  await page.keyboard.press('ArrowDown');
  await page.keyboard.type('Half a na');
  await walk(engine, { path: BIKES, stops: STOPS.slice(1) });
  await page.waitForTimeout(500);
  await expect(card(page)).toHaveCount(0);
  await page.keyboard.type('me');
  await page.keyboard.press('Enter');
  await expect(card(page)).toContainText('1 of 3');
  await expect(card(page).locator('.sc-walk-where')).toHaveText('Plan!A8:D8');

  const { version } = await engine.tool<{ version: string }>('read_workbook', { path: BIKES });
  await engine.tool('edit_rows', {
    path: BIKES,
    version,
    mode: 'direct',
    sheet: 'Plan',
    action: 'insert',
    rows: '2:4',
  });
  await expect(card(page).locator('.sc-walk-where')).toHaveText('Plan!A11:D11');
  // Its cells are out of sight elsewhere, and a press brings them back.
  await page.getByRole('tab', { name: 'Inputs' }).click();
  await expect(page.locator('.sc-walk-ring')).toHaveCount(0);
  await press(page, 'Plan!A11:D11');
  await expect(page.getByRole('tab', { name: 'Plan' })).toHaveAttribute('aria-selected', 'true');
  await expect.poll(() => isClear(page)).toBe(true);
});

test('it waits for a field beside the sheet, and says when its cells are hidden or empty', async ({
  page,
  engine,
}) => {
  const settings = join(engine.root, BIKES, 'sheets/plan.json');
  const plan = JSON.parse(await readFile(settings, 'utf8')) as object;
  const rows = [{ range: '5:7', hidden: true }];
  await writeFile(settings, JSON.stringify({ ...plan, rows }));
  await show(page, engine, BIKES);
  await page.getByRole('tab', { name: 'Stations' }).click();
  await page.keyboard.press('Control+k');
  await page.keyboard.type('Names of cells');
  await page.keyboard.press('Enter');
  await page.getByRole('button', { name: 'New name' }).click();
  const field = page.locator('.sc-beside .sc-rules input').first();
  await field.fill('Half');
  await walk(engine, {
    path: BIKES,
    stops: [
      { at: 'Plan!A5:D7', say: 'Costs grow. Type a note in [this cell](Plan!B20).' },
      { at: 'Plan!A8', say: 'Profit.' },
    ],
  });
  await page.waitForTimeout(500);
  await expect(card(page)).toHaveCount(0);
  await expect(field).toHaveValue('Half');
  await page.getByRole('tab', { name: 'Stations' }).click();
  await expect(card(page)).toContainText('Type a note in this cell.');
  await expect(card(page)).toContainText('These cells are hidden on this sheet now.');
  await press(page, 'Next');
  await expect(card(page)).not.toContainText('hidden');
});

test('a kept one is there for anyone, and can be asked about and removed', async ({
  page,
  engine,
}) => {
  await show(page, engine, BIKES);
  await openWalkthroughs(page);
  await page.getByRole('menuitem', { name: 'How profit comes about' }).click();
  await expect(card(page)).toContainText('How profit comes about');
  const next = card(page).getByRole('button', { name: 'Next' });
  await expect(next).toBeFocused();
  await next.press('Enter');
  await expect(card(page)).toContainText('2 of 4');

  await press(page, 'Ask about this');
  await expect(page.getByText('Plan!A3:D4').last()).toBeVisible();
  await page.getByRole('textbox', { name: /ask|question|comment/i }).last().fill('Why so many?'); // prettier-ignore
  await expect(card(page)).toBeVisible();
  await next.press('Escape');
  await expect(card(page)).toHaveCount(0);

  const run = async (command: string) => {
    await page.keyboard.press('Control+k');
    await page.keyboard.type(command);
    await page.keyboard.press('Enter');
  };
  await page.getByRole('tab', { name: 'Plan' }).click();
  await run('Remove the walkthrough');
  const kept = async (count: number) => {
    await page.getByRole('button', { name: 'View', exact: true }).click();
    await expect(page.getByRole('menuitem', { name: 'Command menu' })).toBeVisible();
    await expect(page.getByRole('menuitem', { name: 'Walkthroughs' })).toHaveCount(count);
    await page.keyboard.press('Escape');
    await expect(page.getByRole('menu')).toHaveCount(0);
  };
  await kept(0);
  await page.getByRole('button', { name: 'Undo', exact: true }).click();
  await kept(1);
  await run('Walkthrough: How');
  await expect(card(page)).toContainText('1 of 4');
});

test.describe('on a dashboard', () => {
  test.use({ book: KAYAKS });
  test('tiles light up, and cells behind them', async ({ page, engine }) => {
    await show(page, engine, KAYAKS);
    await page.locator('.sc-dashboard .sd-svg svg').first().waitFor();
    await walk(engine, {
      path: KAYAKS,
      stops: [
        { at: 'tile:dashboard/margin', say: 'The margin is what is left.' },
        { at: 'chart:revenue-by-month', say: 'Summer makes the year.' },
        { at: 'Dashboard!B11', say: 'It is [this cell](Dashboard!B11).' },
        { at: ['tile:dashboard/trips-list'], say: 'Each month is here.' },
      ],
    });
    await expect(card(page).locator('.sc-walk-where')).toHaveText('Margin');
    await expect.poll(() => isClear(page)).toBe(true);
    await press(page, 'Next');
    await expect(card(page).locator('.sc-walk-where')).toHaveText('Revenue by month');
    await expect.poll(() => isClear(page)).toBe(true);
    await press(page, 'Next');
    await expect(page.getByRole('grid', { name: 'Dashboard' })).toBeVisible();
    await expect.poll(() => isClear(page)).toBe(true);
    await press(page, 'Next');
    await expect(page.locator('.sc-dashboard [data-tile="trips-list"]')).toBeInViewport();
    await expect(page.locator('.sc-walk-ring')).toHaveCount(1);
  });
});
