import { expect, test, type Page } from '@playwright/test';
import AxeBuilder from '@axe-core/playwright';

const open = (page: Page, name: string | RegExp) => page.getByRole('link', { name });
const costs = (page: Page) => open(page, /^Unit costs/);
const choose = async (page: Page, item: string) => {
  await costs(page).click({ button: 'right' });
  await page.getByRole('menuitem', { name: item }).click();
};
const clean = async (page: Page) =>
  expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);

for (const theme of ['light', 'dark'] as const)
  test(`where a file is used, and a way to each place, ${theme}`, async ({ page }) => {
    await page.emulateMedia({ colorScheme: theme });
    await page.goto('/home.html?every&links&unread');
    await choose(page, 'Used in…');
    const dialog = page.getByRole('dialog', { name: 'Where “Unit costs” is used' });
    const places = dialog.getByRole('link');
    await expect(places).toHaveCount(3);
    await expect(places.nth(0)).toContainText('Deck, slide 4: shows “Costs by month”');
    await expect(places.nth(2)).toContainText('Document, What it costs: links to it');
    await expect(dialog).toContainText('2 clips could not be looked into');
    await clean(page);
    await page.keyboard.press('Escape');
    await expect(costs(page)).toBeFocused();
    await choose(page, 'Used in…');
    await places.nth(1).click();
    await expect(page).toHaveURL(/open=0&at=s7/);
  });

test('a file that is used nowhere says so, and one that cannot be read why', async ({ page }) => {
  await page.goto('/home.html?every&links');
  await open(page, /^Pricing memo/).click({ button: 'right' });
  await page.getByRole('menuitem', { name: 'Used in…' }).click();
  await expect(page.getByRole('dialog')).toContainText(
    'No other file in this project shows it or links to it.',
  );
  await page.goto('/home.html?every&links&blind');
  await choose(page, 'Used in…');
  await expect(page.getByRole('dialog').getByRole('alert')).toHaveText(
    'Where it is used could not be read.',
  );
});

test('a file that others use is deleted only when the person says so', async ({ page }) => {
  await page.goto('/home.html?every&links');
  await costs(page).focus();
  await page.keyboard.press('Delete');
  const dialog = page.getByRole('dialog', { name: 'Delete “Unit costs”?' });
  await expect(dialog).toContainText('“Unit costs” is used in 2 files.');
  await expect(dialog).toContainText('will be missing until it is put back');
  await clean(page);
  // Enter right after Delete keeps it.
  await page.keyboard.press('Enter');
  await expect(dialog).toHaveCount(0);
  await expect(costs(page)).toBeFocused();
  await page.keyboard.press('Delete');
  await dialog.getByRole('button', { name: 'Delete it' }).click();
  await expect(costs(page)).toHaveCount(0);
  await expect(page.getByText('“Unit costs” was deleted.')).toBeVisible();
  await expect(open(page, /^Pricing memo/)).toBeFocused();
  await page.keyboard.press('Control+z');
  await expect(costs(page)).toBeFocused();
  // What was deleted once goes again without a question.
  await page.keyboard.press('Control+Shift+z');
  await expect(costs(page)).toHaveCount(0);
  await expect(dialog).toHaveCount(0);
});

test('a file that nothing uses goes at once, and what is not known is said', async ({ page }) => {
  await page.goto('/home.html?every&links&unread');
  await open(page, /^Pricing memo/).focus();
  await page.keyboard.press('Delete');
  await expect(
    page.getByText(
      'was deleted. 2 clips could not be looked into, so it is not known whether they use it.',
    ),
  ).toBeVisible();
  await page.goto('/home.html?every&links&blind');
  await costs(page).focus();
  await page.keyboard.press('Delete');
  await expect(page.getByText('Whether other files use it could not be read.')).toBeVisible();
});

test('a second press on Delete while the files are read asks once', async ({ page }) => {
  await page.goto('/home.html?every&links&slow');
  await costs(page).focus();
  await page.keyboard.press('Delete');
  await page.keyboard.press('Delete');
  await expect(page.getByText('Looking for files that use “Unit costs”…')).toBeVisible();
  await expect(page.getByRole('dialog')).toHaveCount(1);
  await page.getByRole('button', { name: 'Keep it' }).click();
  await page.waitForTimeout(1000);
  await expect(page.getByRole('dialog')).toHaveCount(0);
});

test('Undo while the files are read keeps the file', async ({ page }) => {
  await page.goto('/home.html?every&links&slow');
  await costs(page).focus();
  await page.keyboard.press('Delete');
  await expect(page.getByText('Looking for files that use “Unit costs”…')).toBeVisible();
  await page.keyboard.press('Control+z');
  await page.waitForTimeout(2500);
  await expect(page.getByRole('dialog')).toHaveCount(0);
  await expect(costs(page)).toBeVisible();
  await expect(page.getByText('was deleted')).toHaveCount(0);
});

test('two files that others use are asked about one after the other', async ({ page }) => {
  await page.goto('/home.html?every&links&slow&two');
  await costs(page).focus();
  await page.keyboard.press('Delete');
  await open(page, /^Faster claims/).focus();
  await page.keyboard.press('Delete');
  for (const name of ['Unit costs', 'Faster claims']) {
    const dialog = page.getByRole('dialog', { name: new RegExp(`Delete “${name}`) });
    await dialog.getByRole('button', { name: 'Delete it' }).click();
    await expect(open(page, new RegExp(`^${name}`))).toHaveCount(0);
  }
});

test('a part of a file is placed in another, which opens there', async ({ page }) => {
  await page.goto('/home.html?every&links');
  await choose(page, 'Place in another file…');
  const dialog = page.getByRole('dialog', { name: 'Place “Unit costs” in another file' });
  const search = dialog.getByRole('searchbox');
  await expect(search).toBeFocused();
  await expect(dialog.getByRole('img')).toBeVisible();
  const go = dialog.getByRole('button', { name: 'Place and open' });
  await expect(go).toBeDisabled();
  // Only what can hold it is offered.
  await expect(dialog.getByRole('radio', { name: /Launch week/ })).toHaveCount(0);
  await clean(page);
  await dialog.getByLabel('What to show').selectOption('An empty sheet');
  await expect(dialog).toContainText('There is nothing on this sheet to show.');
  await dialog.getByRole('radio', { name: /Faster claims/ }).check({ force: true });
  await expect(go).toBeDisabled();
  await dialog.getByLabel('What to show').selectOption('Costs, the whole sheet');
  await expect(go).toBeEnabled();
  await search.fill('pricing');
  await page.keyboard.press('Enter');
  await expect(dialog.getByRole('alert')).toHaveText('It was not placed: the disk is full.');
  await search.fill('claims');
  await page.keyboard.press('Enter');
  await expect(page).toHaveURL(/placed=faster-claims\.deck&view=Costs!A1:D12/);
});

test('without files that can hold others there is nothing to place in', async ({ page }) => {
  await page.goto('/home.html?few');
  await open(page, /^Faster claims/).click({ button: 'right' });
  await expect(page.getByRole('menuitem', { name: 'Rename' })).toBeVisible();
  await expect(page.getByRole('menuitem', { name: /Place in|Used in/ })).toHaveCount(0);
});

test('both fit a narrow window', async ({ page }) => {
  await page.setViewportSize({ width: 720, height: 500 });
  await page.goto('/home.html?every&links');
  for (const item of ['Used in…', 'Place in another file…']) {
    await choose(page, item);
    const box = (await page.getByRole('dialog').boundingBox())!;
    expect(box.y + box.height).toBeLessThanOrEqual(500);
    expect(box.x + box.width).toBeLessThanOrEqual(720);
    await page.keyboard.press('Escape');
  }
});

test('a press outside a dialog about a file closes it', async ({ page }) => {
  await page.goto('/home.html?every&links&unread');
  const dialog = page.getByRole('dialog').or(page.getByRole('alertdialog'));
  for (const item of ['Used in…', 'Delete', 'Place in another file…']) {
    await choose(page, item);
    await expect(dialog).toBeVisible();
    // It listens for presses from just after it has opened.
    await page.waitForTimeout(50);
    await page.mouse.click(5, 5);
    await expect(dialog).toHaveCount(0);
    await expect(costs(page)).toBeFocused();
  }
});
