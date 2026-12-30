// What closes gives the keys back a moment later. Someone who has gone on to another field by then keeps
// them there, or what they type next lands where they were before.
import { expect, test, type Page } from '@playwright/test';

/** Closes what is open, and goes to `to` once it has left the page, before it gives the keys back. */
async function closeAndGoOn(page: Page, open: string, to: string, press?: string) {
  await expect(page.locator(open)).toBeVisible();
  await page.evaluate(
    ([open, to, press]) =>
      new Promise<void>((done) => {
        new MutationObserver((_, seen) => {
          if (document.querySelector(open!)) return;
          seen.disconnect();
          document.querySelector<HTMLElement>(to!)!.focus();
          done();
        }).observe(document.body, { childList: true, subtree: true });
        if (press) return document.querySelector<HTMLElement>(press)!.click();
        const escape = { key: 'Escape', bubbles: true, cancelable: true };
        document.activeElement!.dispatchEvent(new KeyboardEvent('keydown', escape));
      }),
    [open, to, press],
  );
  await page.waitForTimeout(100);
  await expect(page.locator(to)).toBeFocused();
}

const WAYS: [string, string, (page: Page) => Promise<void>][] = [
  ['a menu', '[role="menu"]', (page) => page.getByRole('button', { name: 'Help' }).click()],
  [
    'a menu of commands',
    '[role="menu"]',
    (page) => page.getByRole('button', { name: 'View' }).click(),
  ],
  [
    'a right-click menu',
    '[role="menu"]',
    (page) => page.getByRole('button', { name: 'An item' }).click({ button: 'right' }),
  ],
  [
    'the command menu',
    '[role="dialog"]',
    (page) => page.getByRole('button', { name: 'An item' }).press('Control+k'),
  ],
  [
    'the shortcuts',
    '[role="dialog"]',
    (page) => page.getByRole('button', { name: 'An item' }).press('Control+/'),
  ],
];

for (const [what, open, show] of WAYS)
  test(`${what} leaves the keys in a field that was gone to as it closed`, async ({ page }) => {
    await page.goto('/commands.html');
    // To a field, and to what takes the keys of a canvas.
    for (const to of ['[aria-label="A field"]', '[data-testid="catches"]']) {
      await page.getByRole('textbox', { name: 'Name of the item' }).click();
      await show(page);
      await closeAndGoOn(page, open, to);
    }
  });

test('a pressed color leaves the keys in a field that was gone to', async ({ page }) => {
  await page.goto('/controls.html');
  await page.getByRole('button', { name: 'Color: Blue' }).click();
  const to = '[aria-label="Deck title"]';
  await closeAndGoOn(page, '.dc-swatch-menu', to, '.dc-swatch-menu input:checked');
  await page.getByRole('button', { name: /^Color: / }).click();
  await closeAndGoOn(page, '.dc-swatch-menu', to);
});

test('the question and the new file leave the keys in a field that was gone to', async ({
  page,
}) => {
  await page.goto('/home.html?every&claude');
  await page.locator('header').getByRole('button', { name: 'Ask AI' }).click();
  await closeAndGoOn(page, '.dc-ask-menu', '[type="search"]');
  await page.locator('header').getByRole('button', { name: /^New/ }).click();
  await closeAndGoOn(page, '.dc-new-file-menu', '[type="search"]');
});

test('a dialog about a file leaves the keys in a field that was gone to', async ({ page }) => {
  await page.goto('/home.html?every&links&unread');
  await page.getByRole('link', { name: /^Unit costs/ }).click({ button: 'right' });
  await page.getByRole('menuitem', { name: 'Used in…' }).click();
  await closeAndGoOn(page, '[role="dialog"]', '[type="search"]');
});

test('words typed while a menu goes land in the field that was clicked', async ({ page }) => {
  await page.emulateMedia({ reducedMotion: 'no-preference' });
  await page.goto('/commands.html?slow');
  const before = page.getByRole('textbox', { name: 'Name of the item' });
  const field = page.getByRole('textbox', { name: 'A field' });
  await before.click();
  await page.getByRole('button', { name: 'Help' }).click();
  // Closed while it still comes in, a menu stays until that ends.
  await page.keyboard.press('Escape');
  await field.click();
  await page.keyboard.type('one');
  await page.waitForTimeout(600);
  await page.keyboard.type(' two');
  await expect(field).toHaveValue('one two');
  await expect(before).toHaveValue('');
});

test('a dialog closed by a press outside gives the keys back', async ({ page }) => {
  await page.goto('/commands.html');
  const item = page.getByRole('button', { name: 'An item' });
  const dialog = page.getByRole('dialog');
  for (const keys of ['Control+k', 'Control+/']) {
    await item.press(keys);
    await expect(dialog).toBeVisible();
    // It listens for presses from just after it has opened.
    await page.waitForTimeout(50);
    await page.mouse.click(5, 5);
    await expect(dialog).toHaveCount(0);
    await expect(item).toBeFocused();
  }
});
