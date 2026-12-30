import { AxeBuilder } from '@axe-core/playwright';
import { expect, test as base, type Page } from '@playwright/test';
import { Engine } from './engine';
import { openCheck } from './menus';

const BOOK = 'harbour-kayaks.sheet';

const test = base.extend<{ engine: Engine }>({
  // Playwright wants the braces, even around nothing.
  // eslint-disable-next-line no-empty-pattern
  engine: async ({}, run) => {
    const engine = await Engine.start(`examples/${BOOK}`);
    await run(engine);
    await engine.stop();
  },
});

const panel = (page: Page) => page.getByRole('region', { name: 'Check' });
const write = async (engine: Engine, at: string, values: unknown[][], more = {}) => {
  const { version } = await engine.tool<{ version: string }>('read_workbook', { path: BOOK });
  await engine.tool('write_range', { path: BOOK, version, blocks: [{ at, values }], ...more });
};

test('a check lists what is wrong, marks it and leads to its cells', async ({ page, engine }) => {
  const { canvas } = await engine.tool<{ canvas: string }>('open_workbook', { path: BOOK });
  await write(engine, "'Next year''s plan'!A1", [['Rides', 5], ['Per boat', '=B1/0']], { new_sheets: ["Next year's plan"] }); // prettier-ignore
  await page.goto(canvas);
  await openCheck(page);
  const side = panel(page);
  await expect(side).toBeFocused();
  await expect(side.getByRole('heading', { name: /^Errors/ })).toBeVisible();

  // Its cells are on another sheet than the open one.
  await side.getByRole('button', { name: "'Next year''s plan'!B2" }).first().click();
  const grid = page.getByRole('grid', { name: "Next year's plan" });
  await grid.waitFor();
  const active = grid.locator('[aria-label*="B2"]').first();
  await expect(active).toHaveAttribute('aria-label', /#DIV\/0!.*divi/i);
  const { violations } = await new AxeBuilder({ page }).include('.sc-check').analyze();
  expect(violations).toEqual([]);

  // It keeps up with the workbook.
  await write(engine, "'Next year''s plan'!B2", [['=B1/5']]);
  await expect(side.getByRole('heading', { name: /^Errors/ })).toHaveCount(0);
  await expect(side.getByRole('heading', { name: /^Warnings/ })).toBeVisible();

  await side.focus();
  await page.keyboard.press('Escape');
  await expect(side).toHaveCount(0);
});

test('typed numbers that formulas read become inputs from the check', async ({ page, engine }) => {
  const { canvas } = await engine.tool<{ canvas: string }>('open_workbook', { path: BOOK });
  await write(engine, 'Budget!A1', [['Rent'], ['Food'], ['Total', '=B1+B2']], { new_sheets: ['Budget'] }); // prettier-ignore
  await page.goto(canvas);
  await page.getByRole('tab', { name: 'Budget' }).click();
  const at = page.getByRole('textbox', { name: 'Go to a cell, range or name' });
  await at.fill('B1');
  await at.press('Enter');
  for (const typed of ['900', 'Enter', '400', 'Enter'])
    await (typed === 'Enter' ? page.keyboard.press(typed) : page.keyboard.type(typed));
  await openCheck(page);
  const found = panel(page).getByRole('listitem').filter({ hasText: 'Budget!B1:B2' });
  await expect(found).toContainText('Mark them as inputs');
  await found.getByRole('button', { name: /^Mark as/ }).click();
  await expect(found.getByText('Mark them as inputs')).toHaveCount(0);
  await expect(panel(page)).toBeFocused();
  const read = () =>
    engine.tool<{ cells: string[] }>('read_range', { path: BOOK, range: 'Budget!B2' });
  await expect.poll(async () => (await read()).cells.join()).toContain('@input');
  await page.keyboard.press('Control+z');
  await expect(found.getByText('Mark them as inputs')).toBeVisible();
});

test('the cells in a formula that is explained are links', async ({ page, engine }) => {
  const { canvas } = await engine.tool<{ canvas: string }>('open_workbook', { path: BOOK });
  await page.goto(canvas);
  await page.getByRole('region', { name: 'Margin', exact: true }).hover();
  await page.getByRole('button', { name: 'Options for Margin', exact: true }).click();
  await page.getByRole('menuitem', { name: 'Explain this' }).click();
  const side = page.getByRole('region', { name: 'Explanation' });
  await side.locator('code').first().getByRole('button', { name: 'B10' }).click();
  await expect(page.getByRole('grid', { name: 'Dashboard' })).toBeVisible();
  await expect(page.getByRole('textbox', { name: /^B10/ }).first()).toBeFocused();
});

test('one panel stands beside the sheet at a time, and gives its place back', async ({
  page,
  engine,
}) => {
  const { canvas } = await engine.tool<{ canvas: string }>('open_workbook', { path: BOOK });
  await page.goto(canvas);
  await page.getByRole('tab', { name: 'Trips' }).click();
  const check = panel(page);
  const rules = page.getByRole('region', { name: 'Conditional formats' });
  const button = (name: string | RegExp) => page.getByRole('button', { name });
  await openCheck(page);
  await expect(check).toBeVisible();
  const { width } = (await check.boundingBox())!;
  await button(/^Conditional formats/)
    .first()
    .click();
  await expect(rules).toBeVisible();
  await expect(check).toHaveCount(0);
  expect((await rules.boundingBox())!.width).toBeCloseTo(width, 1);
  await page.keyboard.press('Escape');
  await expect(rules).toHaveCount(0);
  await expect(check).toBeVisible();
  await expect(page.locator('.sc-sheet :focus')).toHaveCount(1);

  // What was half filled in is there again.
  await button(/^Conditional formats/)
    .first()
    .click();
  const where = rules.getByRole('textbox', { name: 'Cells' });
  await where.fill('C2:C9');
  await button('What if').click();
  const whatIf = page.getByRole('complementary', { name: 'What if' });
  await expect(whatIf).toBeVisible();
  await expect(rules).toHaveCount(0);
  await page.keyboard.press('Escape');
  await expect(whatIf).toHaveCount(0);
  await expect(where).toHaveValue('C2:C9');

  // In a narrow window a panel lies over the sheet, and the next one would cover it again.
  await page.setViewportSize({ width: 780, height: 800 });
  await page.getByRole('button', { name: 'More', exact: true }).click();
  await page.getByRole('menuitemcheckbox', { name: 'What if' }).click();
  await expect(whatIf).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(whatIf).toHaveCount(0);
  await expect(rules).toHaveCount(0);
});
