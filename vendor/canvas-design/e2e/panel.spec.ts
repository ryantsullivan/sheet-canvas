import { expect, test, type Page } from '@playwright/test';

const now = (page: Page, text: string) => expect(page.getByRole('status')).toHaveText(text);
const panel = (page: Page, name: string) => page.getByRole('region', { name });
const show = (page: Page, name: string) =>
  page.getByRole('button', { name: `Show ${name}` }).click();

test.beforeEach(async ({ page }) => {
  await page.goto('/controls.html?panels');
  await show(page, 'Details');
  await expect(panel(page, 'Details')).toBeFocused();
});

test('it takes the focus and gives it back', async ({ page }) => {
  const button = page.getByRole('button', { name: 'Show Details' });
  await page.keyboard.press('Escape');
  await expect(panel(page, 'Details')).toBeHidden();
  await expect(button).toBeFocused();
  await page.keyboard.press('Enter');
  await page.getByRole('button', { name: 'Close details' }).click();
  await expect(button).toBeFocused();
});

test('a key for an input method, or for something in the panel, is not for the panel', async ({
  page,
}) => {
  const field = page.getByRole('textbox', { name: 'Alt' });
  await field.focus();
  await field.dispatchEvent('keydown', { key: 'Escape', bubbles: true, isComposing: true });
  await expect(field).toBeFocused();
  const edit = page.getByRole('button', { name: 'Uses Escape' });
  await edit.focus();
  await page.keyboard.press('Escape');
  await expect(panel(page, 'Details')).toBeVisible();
});

test('Escape leaves a field, then closes the panel, whatever tooltip is open', async ({ page }) => {
  await page.getByRole('textbox', { name: 'Alt' }).fill('A chart');
  await page.keyboard.press('Escape');
  await now(page, 'A chart, 0');
  await expect(panel(page, 'Details')).toBeFocused();
  await page.keyboard.press('Tab');
  await expect(page.getByRole('tooltip')).toBeVisible();
  await page.locator('.dc-tooltip').click();
  await expect(panel(page, 'Details')).toBeVisible();
  // A tooltip only comes with the focus while the keyboard is in use.
  await page.keyboard.press('Shift');
  await page.getByRole('button', { name: 'Close details' }).focus();
  await expect(page.getByRole('tooltip')).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(panel(page, 'Details')).toBeHidden();
});

test('a panel that stands beside the content stays at a press there, and leaves the focus', async ({
  page,
}) => {
  await page.addStyleTag({ content: '#Details { position: relative !important; top: 0; }' });
  await page.getByRole('button', { name: 'Beside' }).click();
  await now(page, 'none, 1');
  await expect(panel(page, 'Details')).toBeVisible();
  // Opening it leaves the keyboard with the person.
  const show = page.getByRole('button', { name: 'Show Details' });
  await show.click();
  await expect(panel(page, 'Details')).toBeHidden();
  await show.click();
  await expect(panel(page, 'Details')).toBeVisible();
  await expect(show).toBeFocused();
  // Escape there is not for the panel.
  await page.keyboard.press('Escape');
  await expect(panel(page, 'Details')).toBeVisible();
  // The keyboard goes back to where the person was last.
  await page.getByRole('button', { name: 'Beside' }).focus();
  await panel(page, 'Details').focus();
  await page.keyboard.press('Escape');
  await expect(panel(page, 'Details')).toBeHidden();
  await expect(page.getByRole('button', { name: 'Beside' })).toBeFocused();
});

test('a press beside it closes it, keeps what was typed and does what it is for', async ({
  page,
}) => {
  await page.getByRole('textbox', { name: 'Alt' }).fill('A chart');
  await page.getByRole('button', { name: 'Beside' }).click();
  await expect(panel(page, 'Details')).toBeHidden();
  await now(page, 'A chart, 1');
});

test('a menu of the panel closes before the panel does', async ({ page }) => {
  const more = page.getByRole('button', { name: 'More' });
  for (const leave of [
    () => page.keyboard.press('Escape'),
    () => page.getByRole('button', { name: 'Beside' }).click(),
  ]) {
    await more.click();
    await expect(page.getByRole('menu')).toBeVisible();
    await leave();
    await expect(page.getByRole('menu')).toHaveCount(0);
    await expect(panel(page, 'Details')).toBeVisible();
  }
  await now(page, 'none, 0');
});

test('one panel is open at a time, and its button closes it', async ({ page }) => {
  await show(page, 'Slides');
  await expect(panel(page, 'Slides')).toBeVisible();
  await expect(panel(page, 'Details')).toBeHidden();
  await show(page, 'Slides');
  await expect(panel(page, 'Slides')).toBeHidden();
});

test('the focus stays where the canvas put it as the panel closed', async ({ page }) => {
  await page.evaluate(() =>
    addEventListener('click', () => document.querySelectorAll('button')[2]?.focus(), true),
  );
  await page.getByRole('button', { name: 'Close details' }).click();
  await expect(panel(page, 'Details')).toBeHidden();
  await expect(page.getByRole('button', { name: 'Beside' })).toBeFocused();
});

test('Escape on the content closes it and leaves the keys there', async ({ page }) => {
  const content = page.getByRole('application', { name: 'Content' });
  await content.focus();
  await expect(panel(page, 'Details')).toBeVisible();
  // The content's own Escape goes first.
  await content.evaluate((c) =>
    c.addEventListener('keydown', (e) => e.preventDefault(), { once: true }),
  );
  await page.keyboard.press('Escape');
  await expect(panel(page, 'Details')).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(panel(page, 'Details')).toBeHidden();
  await expect(content).toBeFocused();
});

test('the review bar stands in the middle of the room that a panel leaves', async ({ page }) => {
  const bar = page.getByRole('toolbar', { name: 'Review suggestions' });
  const middle = async () => {
    const box = (await bar.boundingBox())!;
    return Math.round(box.x + box.width / 2);
  };
  await page.setViewportSize({ width: 1100, height: 700 });
  await expect.poll(middle).toBe((1100 - 360) / 2);
  // As narrow as a window has to work, all of the bar is still clear of it.
  await page.setViewportSize({ width: 720, height: 700 });
  const edge = (await panel(page, 'Details').boundingBox())!.x;
  await expect
    .poll(async () => {
      const box = (await bar.boundingBox())!;
      return box.x >= 0 && box.x + box.width <= edge;
    })
    .toBe(true);
  // With no room beside it the panel comes first, and the bar is under it.
  await page.setViewportSize({ width: 600, height: 700 });
  await expect.poll(middle).toBe(300);
  await page.setViewportSize({ width: 1100, height: 700 });
  await page.getByRole('button', { name: 'Close details' }).click();
  await expect.poll(middle).toBe(550);
  // A canvas says how wide what stands beside its content is.
  await page.addStyleTag({ content: 'body { --dc-beside-left: 200px; --dc-beside-right: 300px }' });
  await expect.poll(middle).toBe(500);
});
