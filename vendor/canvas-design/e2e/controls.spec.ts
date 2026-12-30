import { expect, test, type Page } from '@playwright/test';

const now = (page: Page, text: string) => expect(page.getByRole('status')).toHaveText(text);

test.beforeEach(async ({ page }) => {
  await page.goto('/controls.html');
  await now(page, 'Faster claims, mixed, blue, false, false, nothing');
});

test('a title is retyped where it stands', async ({ page }) => {
  const title = page.getByRole('textbox', { name: 'Deck title' });
  await title.fill('Not this');
  await title.press('Escape');
  await expect(title).toHaveValue('Faster claims');
  await title.fill('  ');
  await title.press('Enter');
  await expect(title).toHaveValue('Faster claims');
  await title.fill('Shorter waits');
  await title.press('Enter');
  await now(page, 'Shorter waits, mixed, blue, false, false, nothing');
});

test('a list says when values differ, and takes a new one', async ({ page }) => {
  const size = page.getByRole('combobox', { name: 'Size' });
  await expect(size.locator('option:checked')).toHaveText('Mixed');
  await size.selectOption('large');
  await now(page, 'Faster claims, large, blue, false, false, nothing');
});

test('a colour is chosen by name with the keys, and Escape goes back to its field', async ({
  page,
}) => {
  const field = page.getByRole('button', { name: 'Color: Blue' });
  await field.press('Enter');
  await expect(page.getByRole('radio', { name: 'Blue' })).toBeFocused();
  await page.keyboard.press('ArrowRight');
  await now(page, 'Faster claims, mixed, green, false, false, nothing');
  await page.keyboard.press('Escape');
  await expect(page.getByRole('radio')).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Color: Green' })).toBeFocused();
});

test('a tick and a switch change at once', async ({ page }) => {
  await page.getByText('Legend').click();
  await page.getByRole('switch', { name: 'Shadow' }).press('Space');
  await now(page, 'Faster claims, mixed, blue, true, true, nothing');
});

test('a split button does its first thing, and has the others beside it', async ({ page }) => {
  await page.getByRole('button', { name: 'Present', exact: true }).click();
  await now(page, 'Faster claims, mixed, blue, false, false, present');
  await page.getByRole('button', { name: 'More ways to present' }).click();
  await page.getByRole('menuitem', { name: 'From the start' }).click();
  await now(page, 'Faster claims, mixed, blue, false, false, start');
});

test('the name shown for a title goes away once it is retyped', async ({ page }) => {
  const title = page.getByRole('textbox', { name: 'Deck title' });
  await page.getByRole('link', { name: 'Decks' }).focus();
  await page.keyboard.press('Tab');
  await expect(page.getByRole('tooltip')).toHaveCount(1);
  await title.fill('Shorter waits');
  await title.press('Enter');
  await now(page, 'Shorter waits, mixed, blue, false, false, nothing');
  await expect(page.getByRole('tooltip')).toHaveCount(0);
});

test('a press outside only closes the colors', async ({ page }) => {
  await page.getByRole('button', { name: 'Color: Blue' }).click();
  await expect(page.getByRole('radio', { name: 'Blue' })).toBeVisible();
  await page.getByRole('link', { name: 'Decks' }).click();
  await expect(page.getByRole('radio')).toHaveCount(0);
  await now(page, 'Faster claims, mixed, blue, false, false, nothing');
});

test('a color that is pressed is a finished choice, and the keys go back', async ({ page }) => {
  const title = page.getByRole('textbox', { name: 'Deck title' });
  await title.focus();
  await page.getByRole('button', { name: 'Color: Blue' }).click();
  await page.getByRole('radio', { name: 'Green' }).click();
  await now(page, 'Faster claims, mixed, green, false, false, nothing');
  await expect(page.getByRole('radio')).toHaveCount(0);
  await expect(title).toBeFocused();
  // The next press is not taken by the list.
  await page.getByRole('button', { name: 'Present', exact: true }).click();
  await now(page, 'Faster claims, mixed, green, false, false, present');

  // The one that is chosen already closes it too. Opened with the keys, they go back to the field.
  const field = page.getByRole('button', { name: 'Color: Green' });
  await field.press('Enter');
  await page.getByRole('radio', { name: 'Green' }).click();
  await expect(page.getByRole('radio')).toHaveCount(0);
  await expect(field).toBeFocused();
});

test('what is off opens nothing', async ({ page }) => {
  await page.goto('/controls.html?off');
  await page.getByRole('button', { name: 'More ways to present' }).click({ force: true });
  await page.getByRole('button', { name: 'Color: Blue' }).click({ force: true });
  await expect(page.locator('.dc-menu')).toHaveCount(0);
});

test('a switch for things that differ is neither on nor off', async ({ page }) => {
  const differs = page.getByRole('switch', { name: 'Differs' });
  expect(await differs.evaluate((el: HTMLInputElement) => [el.checked, el.indeterminate])).toEqual([
    false,
    true,
  ]);
});

test('a color left to the layout shows what it comes to', async ({ page }) => {
  await page.getByRole('button', { name: 'Color: Blue' }).click();
  const choice = page.getByRole('radio', { name: 'Set by the layout' });
  // In the list it is told apart from a color that happens to be the same.
  await expect(choice.locator('+ .dc-swatch')).toHaveAttribute('data-none');
  await expect(page.getByRole('radio', { name: 'Blue' })).toBeFocused();
  await page.keyboard.press('ArrowLeft');
  await expect(choice).toBeChecked();
  await page.keyboard.press('Escape');
  await expect(
    page.getByRole('button', { name: 'Color: Set by the layout' }).locator('.dc-swatch'),
  ).toHaveCSS('background-color', 'rgb(138, 90, 43)');
});

test('a color that has no hex value leaves the field for one empty', async ({ page }) => {
  await page.getByRole('button', { name: 'Color: Blue' }).click();
  await page.getByRole('radio', { name: 'Set by the layout' }).click();
  await page.getByRole('button', { name: 'Color: Set by the layout' }).click();
  await expect(page.getByRole('textbox', { name: 'Color: another color' })).toHaveValue('');
});

test('another color is made by hand, by the pointer and by the keys', async ({ page }) => {
  await page.getByRole('button', { name: 'Color: Blue' }).click();
  await page.getByRole('button', { name: 'Color: another color, by hand' }).click();
  const area = page.getByRole('slider', { name: /how strong/ });
  const box = (await area.boundingBox())!;
  await page.mouse.move(box.x + 10, box.y + 10);
  await page.mouse.down();
  await page.mouse.move(box.x + box.width + 30, box.y - 20, { steps: 4 });
  await page.mouse.up();
  const hex = page.getByRole('textbox', { name: 'Color: another color' });
  await expect(hex).toHaveValue(/^#00[\da-f]{2}ff$/);
  await page.getByRole('slider', { name: /hue/ }).fill('0');
  await page.getByRole('slider', { name: /hue/ }).blur();
  await expect(hex).toHaveValue('#ff0000');
  // Only passing by chooses nothing, and neither does a press that began elsewhere.
  await area.focus();
  await page.keyboard.press('Tab');
  await area.click({ button: 'right', position: { x: 5, y: 90 } });
  await expect(hex).toHaveValue('#ff0000');
  await area.press('Shift+ArrowDown');
  await expect(hex).toHaveValue('#e60000');
  await page.keyboard.press('Escape');
  await expect(page.getByRole('button', { name: 'Color: #e60000' })).toBeFocused();
});

test('a button that its own press switches off keeps the keyboard until it is left', async ({
  page,
}) => {
  const undo = page.getByRole('button', { name: 'Undo' });
  const redo = page.getByRole('button', { name: 'Redo' });
  await undo.focus();
  await page.keyboard.press('Enter');
  await expect(undo).toBeDisabled();
  await expect(undo).toBeFocused();
  // It is off, though: another press does nothing.
  await page.keyboard.press('Enter');
  await page.keyboard.press('Tab');
  await expect(redo).toBeFocused();
  await expect(undo).toHaveAttribute('disabled', '');
  await page.keyboard.press('Enter');
  await expect(undo).toBeEnabled();
  await expect(redo).toBeDisabled();
  await expect(redo).toBeFocused();

  // After a press of the mouse the keys are the content's.
  await undo.click();
  await expect(undo).toHaveAttribute('disabled', '');
  await expect(undo).not.toBeFocused();
});
