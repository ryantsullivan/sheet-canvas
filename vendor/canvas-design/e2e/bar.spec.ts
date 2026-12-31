import AxeBuilder from '@axe-core/playwright';
import { expect, test, type Page } from '@playwright/test';
import { barProblems } from '../plugin/bar-check.mjs';
import { THEMES } from './harness';

const now = (page: Page, text: RegExp) => expect(page.getByRole('status')).toHaveText(text);
/** The names of the controls that show, from left to right. */
const shown = (page: Page) =>
  page
    .locator('.dc-topbar-actions button')
    .evaluateAll((all) =>
      all.filter((b) => b.checkVisibility()).map((b) => b.getAttribute('aria-label') ?? ''),
    );
const open = async (page: Page, query = '') => {
  await page.goto(`/bar.html${query}`);
  await expect(page.getByRole('button', { name: 'Undo', exact: true })).toBeVisible();
};

test('every control has its place', async ({ page }) => {
  await open(page);
  expect(await shown(page)).toEqual([
    'Insert',
    'Undo',
    'Redo',
    'Storyline',
    'AI',
    'Review 3: 2 suggestions and 1 comment',
    'More for the review',
    'View',
    'Present',
    'More ways to present',
    'Export',
  ]);
  await open(page, '?plain');
  expect(await shown(page)).toEqual([
    'Insert',
    'Undo',
    'Redo',
    'AI',
    'Review',
    'More for the review',
    'View',
    'Export',
  ]);
});

test('the AI menu asks, undoes, sets how changes land and says whether the AI listens', async ({
  page,
}) => {
  await open(page, '?deaf');
  const button = page.getByRole('button', { name: 'AI, not listening' });
  await button.click();
  await expect(page.getByText('The AI is not listening now')).toBeVisible();
  await page.getByRole('menuitemradio', { name: /^Always suggest/ }).click();
  await now(page, /, suggest,/);
  await button.click();
  await page.getByRole('menuitem', { name: /Undo the AI/ }).click();
  await now(page, /claude\.undo$/);
});

test('the AI keeps its color while words are typed', async ({ page }) => {
  await open(page);
  const filterOf = (at: string) =>
    page
      .locator(`.dc-topbar > ${at}`)
      .first()
      .evaluate((el) => getComputedStyle(el).filter);
  // Marks the shell as it is while somebody types.
  await page.locator('.dc-topbar').evaluate((bar) => {
    const shell = bar.closest('.dc-shell') ?? bar.parentElement!;
    shell.classList.add('dc-shell');
    shell.setAttribute('data-typing', '');
  });
  await expect.poll(() => filterOf(':not(:has(.dc-bar-claude))')).toBe('grayscale(1)');
  expect(await filterOf(':has(.dc-bar-claude)')).toBe('none');
});

test('Review opens the panel, and its menu goes through what is open', async ({ page }) => {
  await open(page);
  const review = page.getByRole('button', { name: /^Review/ });
  await review.click();
  await expect(review).toHaveAttribute('aria-expanded', 'true');
  await page.keyboard.press('Control+Alt+r');
  await expect(review).toHaveAttribute('aria-expanded', 'false');
  const more = page.getByRole('button', { name: 'More for the review' });
  await more.click();
  await page.getByRole('menuitem', { name: 'Next suggestion' }).click();
  await now(page, /next$/);
  await more.click();
  await page.getByRole('menuitemradio', { name: 'In review' }).click();
  await now(page, /in-review/);
  await expect(page.locator('.dc-bar-state')).toHaveText('In review');
});

test('the keys for suggestions work', async ({ page }) => {
  await open(page);
  for (const [keys, did] of [
    ['Control+Alt+Period', 'next'],
    ['Control+Alt+Comma', 'previous'],
    ['Control+Alt+Enter', 'accept'],
    ['Control+Alt+Backspace', 'reject'],
  ] as const) {
    await page.keyboard.press(keys);
    await now(page, new RegExp(`${did}$`));
  }
});

test('the theme is one choice for every page of the address, and stays', async ({ page }) => {
  await open(page);
  const root = page.locator('html');
  await page.getByRole('button', { name: 'View', exact: true }).click();
  await page.getByRole('menuitem', { name: 'Theme' }).press('ArrowRight');
  await page.getByRole('menuitemcheckbox', { name: 'Dark' }).press('Enter');
  await expect(root).toHaveAttribute('data-theme', 'dark');
  await page.reload();
  await expect(root).toHaveAttribute('data-theme', 'dark');
  const other = await page.context().newPage();
  await open(other);
  await expect(other.locator('html')).toHaveAttribute('data-theme', 'dark');
  await other.getByRole('button', { name: 'View', exact: true }).click();
  await other.getByRole('menuitem', { name: 'Theme' }).press('ArrowRight');
  await other.getByRole('menuitemcheckbox', { name: 'Light' }).press('Enter');
  await expect(root).toHaveAttribute('data-theme', 'light');
});

test('it folds as the window narrows, and what left is in a menu', async ({ page }) => {
  const long = '?title=A%20long%20title%20that%20says%20what%20the%20whole%20deck%20is%20about';
  await open(page, long);
  for (const width of [1440, 1100, 1000, 900, 800, 720, 480, 360]) {
    await page.setViewportSize({ width, height: 700 });
    await page.waitForTimeout(80);
    const over = await page
      .locator('.dc-topbar')
      .evaluate((bar) => bar.scrollWidth - bar.clientWidth);
    expect(over, `at ${width}`).toBeLessThanOrEqual(0);
    // It has come to rest, and does not go back and forth.
    const fold = () => page.locator('.dc-topbar').getAttribute('data-fold');
    const at = await fold();
    await page.waitForTimeout(80);
    expect(await fold()).toBe(at);
  }
  await page.setViewportSize({ width: 480, height: 700 });
  await expect(page.getByRole('button', { name: 'Undo', exact: true })).toBeVisible();
  await expect(page.getByRole('button', { name: 'Present', exact: true })).toBeVisible();
  await page.getByRole('button', { name: 'More', exact: true }).click();
  await expect(page.getByRole('menuitem', { name: 'Redo' })).toBeVisible();
  await page.getByRole('menuitemcheckbox', { name: 'Storyline' }).click();
  await now(page, /true/);
});

for (const theme of THEMES)
  test(`nothing for axe to say in the ${theme} theme`, async ({ page }) => {
    await page.addInitScript((t) => localStorage.setItem('canvas:theme', t), theme);
    await open(page);
    for (const name of ['AI', 'More for the review', 'View', 'Export']) {
      await page.getByRole('button', { name, exact: true }).click();
      await page.waitForTimeout(250);
      const { violations } = await new AxeBuilder({ page })
        .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
        .analyze();
      expect(violations.map((v) => `${name}: ${v.id} ${v.nodes[0]?.html}`)).toEqual([]);
      await page.keyboard.press('Escape');
    }
  });

test('a menu opened while another one goes away stays open', async ({ page }) => {
  await open(page);
  const claude = page.getByRole('button', { name: /^AI/ });
  await page.getByRole('button', { name: 'More for the review' }).click();
  await expect(page.getByRole('menu')).toBeVisible();
  await page.keyboard.press('Escape');
  await claude.click();
  // The first gives the focus back as it is gone, which is later than this.
  await page.waitForTimeout(400);
  await expect(claude).toHaveAttribute('aria-expanded', 'true');
});

test('the check that each canvas runs finds nothing in the shared bar, and says what is wrong', async ({
  page,
}) => {
  await open(page);
  expect(await barProblems(page, { own: ['Storyline'], presents: true })).toEqual([]);
  // As a canvas without views, this one has a button too many.
  const [found] = await barProblems(page, { presents: true, widths: [] });
  expect(found).toContain('Storyline');
});
