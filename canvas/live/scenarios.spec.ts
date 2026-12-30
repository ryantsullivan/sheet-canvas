import { AxeBuilder } from '@axe-core/playwright';
import { expect, test as base, type Page } from '@playwright/test';
import { readFileSync, readdirSync } from 'node:fs';
import { join } from 'node:path';
import { Engine } from './engine';

const BOOK = 'bike-share.sheet';

const test = base.extend<{ engine: Engine }>({
  // Playwright wants the braces, even around nothing.
  // eslint-disable-next-line no-empty-pattern
  engine: async ({}, run) => {
    const engine = await Engine.start(`examples/${BOOK}`);
    await run(engine);
    await engine.stop();
  },
});

const open = async (page: Page, engine: Engine) => {
  const { canvas } = await engine.tool<{ canvas: string }>('open_workbook', { path: BOOK });
  await page.goto(canvas);
  await page.getByRole('grid').waitFor();
  await page.getByRole('button', { name: 'What if', exact: true }).click();
  await expect(panel(page)).toBeFocused();
};
const panel = (page: Page) => page.getByRole('complementary', { name: 'What if' });
const field = (page: Page, name: string) => panel(page).getByRole('textbox', { name, exact: true });
const row = (page: Page, name: RegExp) => panel(page).getByRole('row', { name });
const goTo = async (page: Page, where: string) => {
  const box = page.getByRole('textbox', { name: 'Go to a cell, range or name' });
  await box.fill(where);
  await box.press('Enter');
};
interface Compared {
  columns: string[];
  outputs: { cell: string; values: string[] }[];
}
const compared = (engine: Engine) => engine.tool<Compared>('compare_scenarios', { path: BOOK });
const files = (engine: Engine) =>
  readdirSync(join(engine.root, BOOK, 'scenarios')).map((name) =>
    readFileSync(join(engine.root, BOOK, 'scenarios', name), 'utf8'),
  );

test('scenarios stand beside the base, with the numbers AI has', async ({ page, engine }) => {
  await open(page, engine);
  await expect(field(page, 'Rides per bike per day in Wet summer')).toHaveValue('2.9');
  const { outputs } = await compared(engine);
  const profit = outputs.find((output) => output.cell === 'TotalProfit')!;
  const line = row(page, /^Operating profit, all three years/).first();
  await expect(line.getByRole('cell').nth(0)).toHaveText(profit.values[0]!);
  await expect(line.getByRole('cell').nth(1)).toContainText(profit.values[1]!);
  await expect(panel(page)).toContainText('Fewer rides, and the first new bikes arrive late.');
  expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);

  // Another value for the scenario moves its column alone, as the tools see it too.
  const before = await line.getByRole('cell').nth(1).innerText();
  await field(page, 'Rides per bike per day in Wet summer').fill('3.1');
  await page.keyboard.press('Enter');
  await expect(line.getByRole('cell').nth(1)).not.toHaveText(before);
  await expect(line.getByRole('cell').nth(0)).toHaveText(profit.values[0]!);
  await expect
    .poll(async () => {
      const { outputs } = await compared(engine);
      return outputs.find((output) => output.cell === 'TotalProfit')!.values[1];
    })
    .not.toBe(profit.values[1]);
  const now = (await compared(engine)).outputs.find((output) => output.cell === 'TotalProfit')!;
  await expect(line.getByRole('cell').nth(1)).toContainText(now.values[1]!);

  // Something that is no number is refused, and stays to be put right.
  const rides = field(page, 'Rides per bike per day in Wet summer');
  await rides.fill('many');
  await page.keyboard.press('Enter');
  await expect(rides).toHaveAttribute('aria-invalid', 'true');
  await expect(page.getByRole('alert')).toContainText('has to be a number');
  await page.keyboard.press('Escape');
  await expect(rides).toHaveValue('3.1');
  await expect(panel(page)).toBeVisible();
});

test('a scenario is made from the selected cell, named, copied and deleted', async ({
  page,
  engine,
}) => {
  await open(page, engine);
  await page.getByRole('tab', { name: 'Inputs' }).click();
  await goTo(page, 'FixedCost');
  await panel(page).getByRole('button', { name: 'New scenario' }).click();
  await expect(field(page, 'Name of the new scenario')).toBeFocused();
  await page.keyboard.type('Dear rent');
  await page.keyboard.press('Enter');
  const cost = panel(page).getByRole('textbox', { name: /in Dear rent$/ });
  await expect(cost).toHaveCount(3);
  expect(files(engine)).toHaveLength(1);
  await cost.last().fill('600000');
  await page.keyboard.press('Enter');
  // The person stays in the field, whose column is that of the scenario now.
  await expect(cost.last()).toBeFocused();
  await expect(panel(page).getByRole('columnheader', { name: 'Dear rent' })).toBeVisible();
  await expect.poll(async () => (await compared(engine)).columns).toContain('Dear rent');
  await expect.poll(() => files(engine).join('')).toContain('"value": 600000');

  const options = async (name: string, item: string) => {
    await panel(page)
      .getByRole('button', { name: `Options for ${name}` })
      .click();
    const menu = page.getByRole('menu', { name: `Options for ${name}` });
    await menu.getByRole('menuitem', { name: item }).click();
    await expect(menu).toHaveCount(0);
  };
  await options('Dear rent', 'Duplicate');
  await field(page, 'Name of Dear rent copy').fill('Dearer rent');
  await page.keyboard.press('Enter');
  await options('Dearer rent', 'Add a note');
  await expect(field(page, 'Note on Dearer rent')).toBeFocused();
  await page.keyboard.type('The lease ends.');
  // This key accepts a suggestion, and leaves the note open.
  await page.keyboard.press('Control+Alt+Enter');
  await expect(page.getByRole('button', { name: 'Save the note' })).toBeVisible();
  await page.keyboard.press('Control+Enter');
  await expect(panel(page)).toContainText('The lease ends.');
  // The panel stays as wide as it was until the person wants more room.
  const wide = async () => Math.round((await panel(page).boundingBox())!.width);
  expect(await wide()).toBe(340);
  await panel(page).getByRole('button', { name: 'Wider panel' }).click();
  expect(await wide()).toBeGreaterThan(400);
  await options('Dear rent', 'Delete');
  await expect(panel(page).getByRole('columnheader')).toHaveText(['Base', '', '']);
  await page.keyboard.press('Control+z');
  await expect(panel(page).getByRole('columnheader', { name: 'Dear rent' })).toBeVisible();

  await page.keyboard.press('Escape');
  await expect(panel(page)).toHaveCount(0);
});

test('scenarios follow what others change', async ({ page, engine }) => {
  await open(page, engine);
  await expect(field(page, 'Rides per bike per day in Wet summer')).toHaveValue('2.9');
  const { version } = await engine.tool<{ version: string }>('read_range', {
    path: BOOK,
    range: 'Inputs!B4',
  });
  await engine.tool('set_scenario', {
    path: BOOK,
    version,
    name: 'Dry summer',
    inputs: [{ cell: 'RidesPerBikeDay', value: 4 }],
  });
  await expect(field(page, 'Rides per bike per day in Dry summer')).toHaveValue('4.0');
  // Emptied, an input has the workbook's own value again.
  await field(page, 'Rides per bike per day in Wet summer').fill('');
  await page.keyboard.press('Enter');
  await expect(field(page, 'Rides per bike per day in Wet summer')).toHaveValue('');
  // Its name takes the person to the cell.
  await row(page, /Rides per bike per day/)
    .getByRole('button')
    .first()
    .click();
  await expect(page.getByRole('grid', { name: 'Inputs' })).toBeVisible();
  await expect(page.getByRole('textbox', { name: 'Go to a cell, range or name' })).toHaveValue(
    /B4|RidesPerBikeDay/,
  );
});

test('what is typed while the engine is gone counts at once', async ({ page, engine }) => {
  await open(page, engine);
  const rides = field(page, 'Rides per bike per day in Wet summer');
  await rides.fill('3.3');
  engine.crash();
  await expect(page.getByText('The canvas has stopped.').first()).toBeVisible();
  await page.keyboard.press('Enter');
  await expect(rides).toHaveValue('3.3');
  await expect(rides).not.toHaveAttribute('aria-invalid', 'true');
  await expect(page.getByRole('alert')).toHaveCount(0);
});

test('leaving a new scenario does what the person means', async ({ page, engine }) => {
  await open(page, engine);
  const add = async () => {
    await panel(page).getByRole('button', { name: 'New scenario' }).click();
    const rides = field(page, 'Rides per bike per day in New scenario');
    await rides.fill('4');
    return rides;
  };
  await add();
  await panel(page).getByRole('button', { name: 'Cancel the new scenario' }).click();
  await expect(panel(page)).toBeFocused();
  await expect(panel(page).getByRole('columnheader')).toHaveCount(2);
  expect((await compared(engine)).columns).toEqual(['Base', 'Wet summer']);

  await panel(page).getByRole('button', { name: 'New scenario' }).click();
  // Asked for again with only a heading selected, it is the same one, and the focus goes there at once.
  await goTo(page, 'A1');
  await panel(page).getByRole('button', { name: 'New scenario', exact: true }).click();
  await expect(field(page, 'Name of the new scenario')).toBeFocused();
  await field(page, 'Name of the new scenario').fill('Never');
  await panel(page).getByRole('button', { name: 'Cancel the new scenario' }).click();
  await expect(panel(page).getByRole('columnheader')).toHaveCount(2);

  // On to the next input, which is the scenario's own by then.
  await panel(page).getByRole('button', { name: 'New scenario' }).click();
  await field(page, 'Name of the new scenario').fill('Two values');
  await page.keyboard.press('Enter');
  await field(page, 'Bikes added each year in Two values').fill('200');
  await field(page, 'Rides per bike per day in Two values').click();
  await expect(field(page, 'Bikes added each year in Two values')).toHaveValue('200');
  await expect(field(page, 'Rides per bike per day in Two values')).toBeFocused();
  await page.keyboard.type('5');
  await page.keyboard.press('Enter');
  await expect.poll(() => files(engine).join('')).toContain('"value": 5');

  // A click in the sheet adds it, and the person stays in the sheet.
  const rides = await add();
  const { x, y } = (await page.locator('.sc-sheet').boundingBox())!;
  await page.mouse.click(x + 300, y + 300);
  await expect.poll(async () => (await compared(engine)).columns).toContain('New scenario');
  await expect(rides).toHaveValue('4.0');
  await expect(rides).not.toBeFocused();
  expect(await page.evaluate(() => !!document.activeElement?.closest('.sc-sheet'))).toBe(true);
});

test('scenarios and an explanation take turns beside the sheet', async ({ page, engine }) => {
  await open(page, engine);
  const explanation = page.getByRole('region', { name: 'Explanation' });
  await goTo(page, 'B8');
  await page.keyboard.press('Shift+F10');
  await page.getByRole('menuitem', { name: 'Explain B8' }).click();
  await expect(explanation).toBeVisible();
  await expect(panel(page)).toHaveCount(0);

  await page.getByRole('button', { name: 'What if', exact: true }).click();
  await expect(panel(page)).toBeFocused();
  await expect(explanation).toHaveCount(0);
});

test('what is typed at once in a field takes the place of what is there', async ({
  page,
  engine,
}) => {
  await open(page, engine);
  // A page that is slow to draw.
  await page.evaluate(() => {
    const draw = window.requestAnimationFrame.bind(window);
    window.requestAnimationFrame = (then) => window.setTimeout(() => draw(then), 100);
  });
  await panel(page).getByRole('button', { name: 'New scenario' }).click();
  const name = field(page, 'Name of the new scenario');
  await expect(name).toBeFocused();
  await page.keyboard.type('Dear rent', { delay: 20 });
  await expect(name).toHaveValue('Dear rent');
});

const goals = async (page: Page) => {
  await panel(page).getByRole('tab', { name: 'Goals and drivers' }).click();
  await expect(driver(page, /^Revenue per ride/)).toBeVisible();
};
const driver = (page: Page, name: RegExp) => panel(page).getByRole('row', { name });
interface Ranking {
  drivers: { label: string; less: { output: string }; more: { output: string } }[];
}

test('the inputs behind a result are ranked as AI ranks them', async ({ page, engine }) => {
  await open(page, engine);
  await goals(page);
  const same = async (by: number) => {
    const { drivers } = await engine.tool<Ranking>('sensitivity', {
      path: BOOK,
      outputs: ['TotalProfit'],
      drivers: { by },
    });
    const rows = panel(page)
      .getByRole('row')
      .filter({ has: page.getByRole('rowheader') });
    await expect(rows).toHaveCount(drivers.length);
    for (const [n, { label, less, more }] of drivers.entries()) {
      await expect(rows.nth(n).getByRole('rowheader')).toContainText(label);
      await expect(rows.nth(n).getByRole('cell').nth(0)).toContainText(less.output);
      await expect(rows.nth(n).getByRole('cell').nth(1)).toContainText(more.output);
    }
  };
  await same(0.1);
  expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
  await panel(page).getByLabel('With each input changed by').selectOption({ label: '20%' });
  await expect(panel(page).getByRole('columnheader', { name: '20% less' })).toBeVisible();
  await same(0.2);

  // It follows the sheet, and any calculated number can be looked at.
  await page.getByRole('tab', { name: 'Plan' }).click();
  await goTo(page, 'B4');
  await panel(page).getByRole('button', { name: 'Use B4' }).click();
  await expect(panel(page).getByLabel('Result')).toContainText('Plan!B4');
  await expect(driver(page, /^Fixed cost/)).toHaveCount(0);
  const rides = driver(page, /^Revenue per ride/)
    .getByRole('cell')
    .nth(0);
  const before = await rides.innerText();
  await page.getByRole('tab', { name: 'Inputs' }).click();
  await goTo(page, 'RevenuePerRide');
  await page.keyboard.type('3');
  await page.keyboard.press('Enter');
  await expect(rides).not.toHaveText(before);
  await goTo(page, 'A2');
  await panel(page).getByRole('button', { name: 'Use A2' }).click();
  await expect(page.getByRole('alert')).toContainText('A result is a number');
});

test('what is typed in one view is still there after a look at the other', async ({
  page,
  engine,
}) => {
  await open(page, engine);
  await panel(page).getByRole('button', { name: 'New scenario' }).click();
  await field(page, 'Name of the new scenario').fill('Dear rent');
  await goals(page);
  await panel(page).getByLabel('It should be').fill('$0');
  await panel(page).getByRole('tab', { name: 'Scenarios' }).click();
  await expect(field(page, 'Name of the new scenario')).toHaveValue('Dear rent');
  await goals(page);
  await expect(panel(page).getByLabel('It should be')).toHaveValue('$0');
});

test('a goal is reached, and kept as a scenario', async ({ page, engine }) => {
  await open(page, engine);
  await goals(page);
  const goal = panel(page).getByLabel('It should be');
  await goal.fill('$500,000');
  await panel(page)
    .getByLabel('By changing')
    .selectOption({ label: 'Revenue per ride (Inputs!B5)' });
  await panel(page).getByRole('button', { name: 'Find' }).click();
  const { answer } = await engine.tool<{ answer: { value: number; shows: string } }>('goal_seek', {
    path: BOOK,
    output: 'TotalProfit',
    target: 500000,
    input: 'RevenuePerRide',
  });
  await expect(panel(page)).toContainText(
    `is $500,000 when Revenue per ride is ${answer.shows} (${answer.value} in full) instead of $2.40.`,
  );
  expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);

  // An answer for a workbook that has changed says so, and is not kept.
  const keep = panel(page).getByRole('button', { name: 'Keep as a scenario' });
  await expect(keep).toBeVisible();
  await page.getByRole('tab', { name: 'Inputs' }).click();
  await goTo(page, 'FixedCost');
  await page.keyboard.type('400000');
  await page.keyboard.press('Enter');
  await expect(panel(page)).toContainText('Something changed since');
  await expect(keep).toHaveCount(0);
  await goal.press('Enter');
  await keep.click();
  await expect(panel(page).getByRole('columnheader', { name: /^Operating profit/ })).toBeVisible();
  const profit = async () =>
    (await compared(engine)).outputs.find((o) => o.cell === 'TotalProfit')!.values;
  await expect.poll(profit).toContain('$500,000');

  await goals(page);
  await goal.fill('a lot');
  await goal.press('Enter');
  await expect(panel(page)).toContainText('A goal is a number');
});
