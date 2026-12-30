import { expect, test, type Page } from '@playwright/test';

test.describe('with motion', () => {
  // Without it a menu is there and gone at once.
  test.use({ contextOptions: { reducedMotion: 'no-preference' } });

  /** Choose from the menu `soon` ms after it opens, then press the `next` button, for many `soon`. */
  const quickly = (page: Page, next: string) =>
    page.evaluate(async (next) => {
      const wait = (ms: number) => new Promise((done) => setTimeout(done, ms));
      const press = (on: Element) => {
        const how = { bubbles: true, cancelable: true, button: 0 };
        on.dispatchEvent(new PointerEvent('pointerdown', how));
        on.dispatchEvent(new PointerEvent('pointerup', how));
        on.dispatchEvent(new MouseEvent('click', how));
      };
      const button = (name: string) =>
        [...document.querySelectorAll('button')].find((b) => b.textContent!.startsWith(name))!;
      const file = button('File');
      const seen = [];
      // How soon the choice must come for the menu to stay a while depends on the frame it falls in.
      for (const soon of [0, 1, 2, 4, 8, 12, 16, 16]) {
        press(file);
        await wait(soon);
        press(document.querySelector('[role="menuitem"]')!);
        await wait(30);
        press(button(next));
        await wait(60);
        const menu = document.querySelector('[role="menu"]');
        seen.push(`${file.dataset.state}, ${!!menu?.contains(document.activeElement)}`);
        if (file.dataset.state === 'open') press(file);
        await wait(600);
      }
      return seen;
    }, next);

  test('a menu opens again right after a quick choice, with the focus in it', async ({ page }) => {
    await page.goto('/menu.html');
    await expect(page.getByRole('button', { name: 'File' })).toBeVisible();
    expect(await quickly(page, 'File')).toEqual(Array(8).fill('open, true'));
    await expect(page.getByRole('status')).toHaveText('Chosen 8');
  });

  test('a click right after a quick choice is not lost', async ({ page }) => {
    await page.goto('/menu.html');
    await expect(page.getByRole('button', { name: 'File' })).toBeVisible();
    await quickly(page, 'Pressed');
    await expect(page.getByRole('button', { name: 'Pressed 8' })).toBeVisible();
  });
});

test('a click outside an open menu only closes it', async ({ page }) => {
  await page.goto('/menu.html');
  await page.getByRole('button', { name: 'File' }).click();
  await page.getByRole('button', { name: 'Pressed' }).click();
  await expect(page.getByRole('menu')).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Pressed 0' })).toBeVisible();
});

test('the button of an open menu closes it', async ({ page }) => {
  await page.goto('/menu.html');
  const button = page.getByRole('button', { name: 'File' });
  await button.click();
  await expect(page.getByRole('menu')).toBeVisible();
  await button.click();
  await expect(page.getByRole('menu')).toHaveCount(0);
  await expect(button).toBeFocused();
});

test('a menu that is closed without a choice gives the keys back to the words', async ({
  page,
}) => {
  await page.goto('/export.html');
  await page.evaluate(() => document.querySelector('h1')!.setAttribute('contenteditable', 'true'));
  const words = page.locator('h1');
  const insert = page.getByRole('button', { name: 'Insert', exact: true });
  await words.click();
  await page.keyboard.press('End');
  await insert.click();
  await expect(page.getByRole('menu')).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(words).toBeFocused();
  await page.keyboard.type(' now');
  await expect(words).toHaveText('Insert and export now');
  // Reached with the keys, it is the button that they go back to.
  await insert.focus();
  await page.keyboard.press('Enter');
  await page.keyboard.press('Escape');
  await expect(insert).toBeFocused();
});
