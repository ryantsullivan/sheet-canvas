import { readFile } from 'node:fs/promises';
import AxeBuilder from '@axe-core/playwright';
import { expect, test, type Page } from '@playwright/test';
import { THEMES } from './harness';

const item = (page: Page, name: string) =>
  page.getByRole(name === 'Row' ? 'menuitemcheckbox' : 'menuitem', { name, exact: true });
const card = (page: Page) => page.getByRole('region', { name: 'Export' });
const made = (page: Page) => page.evaluate(() => dispatchEvent(new Event('made')));
const button = (page: Page, name: string) => page.getByRole('button', { name, exact: true });

test('the arrow keys go through pictures as they stand, and on to the entries', async ({
  page,
}) => {
  await page.goto('/export.html');
  await button(page, 'Insert').press('Enter');
  await expect(item(page, 'Square')).toBeFocused();
  const go = async (key: string, to: string) => {
    await page.keyboard.press(key);
    await expect(item(page, to)).toBeFocused();
  };
  await go('ArrowRight', 'Circle');
  await expect(page.locator('.dc-menu-pictured')).toContainText('Circle');
  // Star cannot be chosen now.
  await go('ArrowRight', 'Arrow');
  await go('ArrowRight', 'Cloud');
  await go('ArrowUp', 'Square');
  await go('ArrowDown', 'Cloud');
  await go('ArrowDown', 'Row');
  await go('ArrowUp', 'Heart');
  await go('ArrowUp', 'Circle');
  await go('ArrowUp', 'Column');
  await go('ArrowUp', 'Row');
});

test('what a picture adds gets the focus, and keeps it', async ({ page }) => {
  await page.goto('/export.html?named');
  await button(page, 'Insert').press('Enter');
  await expect(item(page, 'Square')).toBeFocused();
  await expect(item(page, 'Square')).toHaveText('Square');
  await page.keyboard.press('Enter');
  await expect(page.getByRole('menu')).toHaveCount(0);
  await expect(page.locator('#content')).toBeFocused();
});

test('an export is downloaded, and its card says what to look at', async ({ page }) => {
  await page.goto('/export.html');
  await button(page, 'Export').press('Enter');
  await expect(card(page)).toHaveAttribute('aria-busy', 'true');
  await expect(card(page)).toContainText('Exporting the PDF.');
  const downloading = page.waitForEvent('download');
  await made(page);
  const file = await downloading;
  expect(file.suggestedFilename()).toBe('plan.pdf');
  expect(await readFile(await file.path(), 'utf8')).toBe('one\ntwo');
  await expect(page.getByRole('status', { name: 'Export' })).toHaveText(
    'The PDF is ready. 2 to look at before you share it.',
  );
  await expect(card(page).locator('code')).toHaveText(['build/plan.pdf', 'Plain']);
  await button(page, 'Go to page 2').click();
  await expect(page.getByText('Ran page 2')).toBeVisible();
  await button(page, 'Fold').click();
  await expect(card(page).getByRole('listitem')).toHaveCount(0);
  await button(page, '2 to look at').click();
  await expect(card(page).getByRole('listitem')).toHaveCount(2);
  await expect(card(page)).toBeFocused();
  const again = page.waitForEvent('download');
  await button(page, 'Download again').click();
  await again;
  await page.keyboard.press('Escape');
  await expect(card(page)).toHaveCount(0);
  await expect(button(page, 'Export')).toBeFocused();
});

test('an export that failed is read out, and the focus goes to the content when its button is gone', async ({
  page,
}) => {
  await page.goto('/export.html');
  await button(page, 'Export badly').press('Enter');
  await made(page);
  await expect(card(page)).toBeFocused();
  await expect(card(page)).toContainText('The web page was not exported.');
  await expect(card(page)).toContainText('The folder build cannot be written to.');
  await page.keyboard.press('Escape');
  await expect(button(page, 'Export badly')).toBeFocused();
  await button(page, 'Export').press('Enter');
  await made(page);
  await button(page, 'Take away').click();
  await button(page, 'Close').press('Enter');
  await expect(page.locator('#content')).toBeFocused();
});

test('an export can be stopped, and another one begun', async ({ page }) => {
  await page.goto('/export.html');
  await button(page, 'Export').press('Enter');
  await button(page, 'Stop the export').click();
  await expect(card(page)).toHaveCount(0);
  await button(page, 'Export badly').click();
  await made(page);
  await expect(card(page)).toContainText('The web page was not exported.');
});

test('the card stands beside an open panel, and Escape closes one after the other', async ({
  page,
}) => {
  await page.goto('/export.html');
  await button(page, 'Export').click();
  // While it is being made, Escape elsewhere does not stop it.
  await page.locator('#content').focus();
  await page.keyboard.press('Escape');
  await made(page);
  await expect(card(page).getByRole('listitem')).toHaveCount(2);
  const panel = page.getByRole('region', { name: 'Details' });
  for (const width of [720, 1024, 1280]) {
    await page.setViewportSize({ width, height: 900 });
    await button(page, 'Details').click();
    await expect(panel).toBeFocused();
    // Once it has come in.
    await expect
      .poll(async () => {
        const [a, b] = [await card(page).boundingBox(), await panel.boundingBox()];
        return a!.x >= 0 && a!.x + a!.width <= b!.x;
      })
      .toBe(true);
    await page.keyboard.press('Escape');
    await expect(panel).toBeHidden();
    await expect(card(page)).toBeVisible();
  }
  // A press on the card is the card's, and leaves the panel. Escape that is held closes one thing.
  await button(page, 'Details').click();
  await button(page, 'Go to page 2').click();
  await expect(page.getByText('Ran page 2')).toBeVisible();
  await expect(panel).toBeVisible();
  await panel.focus();
  await page.keyboard.down('Escape');
  await expect(panel).toBeHidden();
  await page.keyboard.down('Escape');
  await page.keyboard.up('Escape');
  await expect(card(page)).toBeVisible();
  // Too narrow for both, the panel is on top.
  await page.setViewportSize({ width: 400, height: 900 });
  await button(page, 'Details').click();
  await expect(panel).toBeFocused();
  // The browser takes in the new width with its next frame.
  await expect(card(page)).toHaveCSS('z-index', '39');
  const under = await card(page).boundingBox();
  const top = await page.evaluate(
    ([x, y]) => !!document.elementFromPoint(x!, y!)?.closest('.dc-side-panel'),
    [under!.x + under!.width / 2, under!.y + 20],
  );
  expect(top).toBe(true);
  await page.keyboard.press('Escape');
  await page.getByRole('textbox', { name: 'Name' }).press('Escape');
  await expect(card(page)).toBeVisible();
  await page.locator('#content').focus();
  await page.keyboard.press('Escape');
  await expect(card(page)).toHaveCount(0);
  await expect(page.locator('#content')).toBeFocused();
});

for (const theme of THEMES)
  for (const names of ['', '?named'])
    test(`the pictures and the card pass axe in the ${theme} theme${names}`, async ({ page }) => {
      await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
      await page.goto(`/export.html${names}`);
      const check = async () => {
        const { violations } = await new AxeBuilder({ page })
          .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
          .analyze();
        expect(violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target).join()}`)).toEqual(
          [],
        );
      };
      await button(page, 'Export').click();
      await made(page);
      await expect(card(page).getByRole('listitem')).toHaveCount(2);
      await check();
      if (process.env.SHOTS)
        await page.screenshot({ path: `${process.env.SHOTS}/card-${theme}.png` });
      await button(page, 'Insert').press('Enter');
      await expect(item(page, 'Square')).toBeFocused();
      await check();
      if (process.env.SHOTS)
        await page.screenshot({ path: `${process.env.SHOTS}/menu-${theme}-${names.slice(1)}.png` });
    });
