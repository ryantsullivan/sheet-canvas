import { statSync } from 'node:fs';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';
import { AxeBuilder } from '@axe-core/playwright';
import { expect, test as base, type Page } from '@playwright/test';
import { Engine } from './engine';

const BOOK = 'harbour-kayaks.sheet';

const NAME = 'Kayak trips 2026 - Harbour Kayaks: the 2026 season';

interface Exported {
  file: string;
  cells: string;
  sheets: string[];
  notes: string[];
}

/** A dashboard that the export tool saved, and whose engine is gone. */
const test = base.extend<object, { saved: { url: string; made: Exported; size: number } }>({
  saved: [
    // Playwright wants the braces, even around nothing.
    // eslint-disable-next-line no-empty-pattern
    async ({}, run) => {
      const engine = await Engine.start(`examples/${BOOK}`);
      const made = await engine.tool<Exported>('export', { path: BOOK, dashboard: 'Dashboard' });
      const file = join(engine.root, made.file);
      await run({ url: pathToFileURL(file).href, made, size: statSync(file).size });
      await engine.stop();
    },
    { scope: 'worker' },
  ],
});

const tile = (page: Page, name: string) => page.getByRole('region', { name, exact: true });
const value = (page: Page, name: string) => tile(page, name).locator('.sd-value');

/** Opens the file from the disk and collects what goes wrong or asks for something else. */
async function open(page: Page, url: string) {
  const wrong: string[] = [];
  page.on('request', (request) => {
    if (request.url() !== url && !/^(data|blob):/.test(request.url())) wrong.push(request.url());
  });
  page.on('console', (said) => {
    if (said.type() === 'error') wrong.push(said.text());
  });
  page.on('pageerror', (error) => wrong.push(error.message));
  await page.context().setOffline(true);
  await page.goto(url);
  await page.locator('.sd-svg svg').first().waitFor();
  return wrong;
}

test('a saved dashboard opens without a network, and its filters work', async ({ page, saved }) => {
  expect(saved.made.file).toBe('build/harbour-kayaks.dashboard.html');
  expect(saved.made.cells).toContain('Only what the dashboard needs');
  expect(saved.made.notes).toEqual([]);
  // Small enough to send in a message.
  expect(saved.size).toBeLessThan(6_000_000);
  const wrong = await open(page, saved.url);
  await expect(page).toHaveTitle(NAME);
  await expect(value(page, 'Revenue')).toHaveText('$317,815');
  await page.getByRole('button', { name: 'Region All' }).click();
  await page.getByRole('menuitemradio', { name: 'Islands' }).click();
  await expect(value(page, 'Revenue')).toHaveText('$136,610');
  await expect(page.locator('.sd-takeaway')).toContainText('$136,610');
  await page.getByRole('button', { name: 'Clear filter' }).click();
  await expect(value(page, 'Revenue')).toHaveText('$317,815');

  await page.getByRole('button', { name: 'Period' }).click();
  await page.getByLabel('From').fill('2026-07-01');
  await page.getByLabel('To', { exact: true }).fill('2026-07-31');
  await page.getByRole('button', { name: 'Apply' }).click();
  await expect(tile(page, 'Every region, month by month').locator('tbody tr')).toHaveCount(3);
  await expect(page.getByText('the numbers do not follow the workbook')).toBeVisible();
  expect(wrong).toEqual([]);
});

test('the values of a tile can be saved from the file', async ({ page, saved }) => {
  await open(page, saved.url);
  await tile(page, 'Revenue').hover();
  await page.getByRole('button', { name: 'Options for Revenue', exact: true }).click();
  // Nothing in a file leads to cells or explains them.
  await expect(page.getByRole('menuitem')).toHaveCount(1);
  const saving = page.waitForEvent('download');
  await page.getByRole('menuitem').click();
  expect((await saving).suggestedFilename()).toBe('Revenue.csv');
});

for (const colorScheme of ['light', 'dark'] as const) {
  test(`a saved dashboard has no accessibility problems, in ${colorScheme}`, async ({
    page,
    saved,
  }) => {
    await page.emulateMedia({ colorScheme });
    await open(page, saved.url);
    const { violations } = await new AxeBuilder({ page }).analyze();
    expect(violations).toEqual([]);
  });
}

test('a phone shows it without scrolling sideways', async ({ page, saved }) => {
  await page.setViewportSize({ width: 390, height: 800 });
  await open(page, saved.url);
  const wide = await page.evaluate(() => document.documentElement.scrollWidth);
  expect(wide).toBeLessThanOrEqual(390);
});

test('a picture stands in where no scripts run, or no calculation', async ({ browser, saved }) => {
  const context = await browser.newContext({ javaScriptEnabled: false });
  const still = await context.newPage();
  await still.goto(saved.url);
  await expect(still.getByRole('img', { name: NAME })).toBeVisible();
  await expect(still.getByText('Opening the dashboard')).toBeHidden();
  await context.close();

  const page = await browser.newPage();
  await page.addInitScript(() => Reflect.deleteProperty(window, 'DecompressionStream'));
  await page.goto(saved.url);
  await expect(page.getByText('This browser cannot run the dashboard')).toBeVisible();
  await expect(page.getByRole('img', { name: NAME })).toBeVisible();
  await page.close();
});

test('a calculation that stops starts again, and in the end leaves the picture', async ({
  page,
  saved,
}) => {
  // Stands in for a module that runs into its limits.
  await page.addInitScript(() => {
    const make = WebAssembly.instantiate;
    const state = { left: 0, stops: false };
    Object.assign(window, { state });
    WebAssembly.instantiate = (async (...given: Parameters<typeof make>) => {
      const made = (await make(...given)) as unknown as WebAssembly.Instance;
      const { call, ...rest } = made.exports as Record<string, (...given: unknown[]) => unknown>;
      const stopping = (...given: unknown[]) => {
        if (state.stops) {
          state.stops = state.left-- > 0;
          throw new Error('unreachable');
        }
        return call!(...given);
      };
      return { exports: { ...rest, call: stopping } };
    }) as unknown as typeof make;
  });
  const stop = (times: number) =>
    page.evaluate((left) => {
      Object.assign((window as unknown as { state: object }).state, { left, stops: true });
    }, times - 1);
  await page.goto(saved.url);
  await expect(value(page, 'Revenue')).toHaveText('$317,815');
  await stop(1);
  await page.getByRole('button', { name: 'Clear filter' }).click();
  await expect(value(page, 'Revenue')).toHaveText('$317,815');
  await stop(100);
  await page.getByRole('button', { name: 'Clear filter' }).click();
  await expect(page.getByText('This browser cannot run the dashboard')).toBeVisible();
  await expect(page.getByRole('img', { name: NAME })).toBeVisible();
});

test('controls work in a saved dashboard, and nothing there says that it is saved', async ({
  page,
}) => {
  const path = 'lake-hire.sheet';
  const engine = await Engine.start(`examples/${path}`);
  try {
    const made = await engine.tool<Exported>('export', { path, dashboard: 'Plan' });
    expect(made.notes).toEqual([]);
    const wrong = await open(page, pathToFileURL(join(engine.root, made.file)).href);
    const side = page.getByRole('complementary', { name: 'Assumptions' });
    const price = side.getByRole('slider', { name: 'Price for a day' });
    await price.focus();
    await page.keyboard.press('ArrowRight');
    await page.keyboard.press('ArrowRight');
    await expect(value(page, 'Profit')).toHaveText('$11,827');
    await side.getByRole('button', { name: 'Rainy summer' }).click();
    await expect(price).toHaveAttribute('aria-valuetext', '$45');
    await expect(value(page, 'Profit')).not.toHaveText('$9,190');
    await side.getByRole('button', { name: 'Reset' }).click();
    await expect(value(page, 'Profit')).toHaveText('$9,190');
    await expect(side.getByRole('button', { name: 'Save as start' })).toHaveCount(0);
    const { violations } = await new AxeBuilder({ page }).analyze();
    expect(violations).toEqual([]);
    expect(wrong).toEqual([]);
  } finally {
    await engine.stop();
  }
});
