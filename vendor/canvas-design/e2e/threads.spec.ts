import { expect, test } from '@playwright/test';

test('the keys follow a thread that is resolved or reopened', async ({ page }) => {
  await page.goto('/controls.html?threads');
  const one = page.getByRole('article', { name: 'one' });
  await one.getByRole('button', { name: 'Resolve' }).press('Enter');
  await expect(page.getByRole('list', { name: 'Resolved' }).getByRole('article')).toHaveCount(2);
  await expect(one).toBeFocused();
  await page.keyboard.press('Tab');
  await expect(one.getByRole('button', { name: 'Reopen' })).toBeFocused();
  await expect(one).not.toHaveAttribute('tabindex');
  await one.getByRole('button', { name: 'Reopen' }).click();
  await expect(one).toBeFocused();
});

test('a choice in the composer comes before its buttons, and Mod-Enter posts from it', async ({
  page,
}) => {
  await page.goto('/controls.html?threads');
  const field = page.getByRole('textbox', { name: 'Reply to two' });
  await field.fill('Shorter, please');
  // With Alt it is the key that accepts a suggestion, and the words are not sent.
  await page.keyboard.press('ControlOrMeta+Alt+Enter');
  await expect(field).toHaveValue(/^Shorter, please/);
  await page.keyboard.press('Tab');
  await expect(page.getByRole('checkbox', { name: 'Send to the AI' })).toBeFocused();
  await page.keyboard.press('Space');
  await page.keyboard.press('ControlOrMeta+Enter');
  await expect(field).toHaveValue('');
  await field.fill('And calmer');
  await page.keyboard.press('Tab');
  await page.keyboard.press('Tab');
  await expect(page.getByRole('button', { name: 'Cancel' })).toBeFocused();
  // With the keys on a button, Mod-Enter posts too, and does not press it as well.
  await page.keyboard.press('ControlOrMeta+Enter');
  await expect(field).toHaveValue('');
});

test('without the thread the keys go to the next one', async ({ page }) => {
  await page.goto('/controls.html?threads-hide');
  await page
    .getByRole('article', { name: 'one' })
    .getByRole('button', { name: 'Resolve' })
    .press('Enter');
  await expect(page.getByRole('article', { name: 'one' })).toHaveCount(0);
  await expect(page.getByRole('article', { name: 'two' })).toBeFocused();
});

test('Tab goes from an empty answer to its buttons and on', async ({ page }) => {
  await page.goto('/controls.html?answer');
  const field = page.getByRole('textbox', { name: 'Answer' });
  await field.focus();
  await page.keyboard.press('Tab');
  await expect(page.getByRole('button', { name: 'Cancel' })).toBeFocused();
  await page.keyboard.press('Tab');
  await expect(page.getByRole('button', { name: 'After' })).toBeFocused();
  await expect(page.getByRole('button', { name: 'Cancel' })).toHaveCount(0);
});

test('Enter and Escape in the title give the keys back', async ({ page }) => {
  await page.goto('/controls.html?threads');
  const title = page.getByRole('textbox', { name: 'Deck title' });
  await page.getByRole('link', { name: 'Decks' }).focus();
  await page.keyboard.press('Tab');
  await title.fill('Shorter waits');
  await page.keyboard.press('Enter');
  await expect(page.getByRole('link', { name: 'Decks' })).toBeFocused();
  await expect(title).toHaveValue('Shorter waits');
  // With nothing to give them back to, the content has them.
  await page.evaluate(() => (document.activeElement as HTMLElement).blur());
  await title.click();
  await page.keyboard.press('Escape');
  await expect(page.locator('#dc-page')).toBeFocused();
});

test('nothing moves as the file is saved', async ({ page }) => {
  await page.goto('/controls.html?threads');
  const save = page.getByRole('button', { name: 'Save' });
  const before = await save.boundingBox();
  await save.click();
  await expect(page.getByText('Saving')).toBeVisible();
  expect(await save.boundingBox()).toEqual(before);
});

test('Escape leaves a reply and gives the keys back', async ({ page }) => {
  await page.goto('/controls.html?threads');
  const reply = page.getByRole('textbox', { name: 'Reply to one' });
  await page.getByRole('button', { name: 'Save' }).focus();
  await reply.click();
  await page.keyboard.type('Half a reply');
  await page.keyboard.press('Escape');
  await expect(page.getByRole('button', { name: 'Save' })).toBeFocused();
  // The words wait there. Only Cancel throws them away.
  await expect(reply).toHaveValue('Half a reply');
  await page.getByRole('button', { name: 'Cancel' }).click();
  await expect(reply).toHaveValue('');
  // With nothing to give them back to, the content has them.
  await page.evaluate(() => (document.activeElement as HTMLElement).blur());
  await reply.click();
  await page.keyboard.press('Escape');
  await expect(page.locator('#dc-page')).toBeFocused();
});

test('Escape in a reply finds a way back that is still there', async ({ page }) => {
  await page.goto('/controls.html?threads');
  const reply = page.getByRole('textbox', { name: 'Reply to one' });
  const save = page.getByRole('button', { name: 'Save' });
  // Not to its own Cancel, which goes with it.
  await save.focus();
  await reply.click();
  await page.keyboard.press('Tab');
  await expect(page.getByRole('button', { name: 'Cancel' })).toBeFocused();
  await page.keyboard.press('Shift+Tab');
  await expect(reply).toBeFocused();
  await page.keyboard.press('Escape');
  await expect(save).toBeFocused();
  await reply.click();
  await page.getByRole('button', { name: 'Cancel' }).click();
  await expect(save).toBeFocused();
  // Not to words that wait in another reply.
  await reply.click();
  await page.keyboard.type('Half a reply');
  await page.getByRole('textbox', { name: 'Reply to two' }).click();
  await page.keyboard.press('Escape');
  await expect(page.locator('#dc-page')).toBeFocused();
  await expect(reply).toHaveValue('Half a reply');
  // The canvas can say where the person goes on.
  const two = page.getByRole('textbox', { name: 'Reply to two' });
  await two.click();
  await page.keyboard.type('And this');
  await page.keyboard.press('Escape');
  await expect(save).toBeFocused();
  await expect(two).toHaveValue('And this');
  // Not to a button that was turned off.
  await save.focus();
  await reply.click();
  await save.evaluate((b: HTMLButtonElement) => (b.disabled = true));
  await page.keyboard.press('Escape');
  await expect(page.locator('#dc-page')).toBeFocused();
});

test('what is pressed as a reply is left stays under the pointer', async ({ page }) => {
  await page.goto('/controls.html?threads');
  await page.setViewportSize({ width: 720, height: 260 });
  const two = page.getByRole('article', { name: 'two' });
  const reply = page.getByRole('textbox', { name: 'Reply to two' });
  await reply.click();
  await expect(two.getByRole('button', { name: 'Cancel' })).toBeVisible();
  // At the end of the list, where it moves down as something in it gets smaller.
  await page.getByText('The AI is not').last().scrollIntoViewIfNeeded();
  const at = await two.getByRole('button', { name: 'Resolve' }).boundingBox();
  await page.mouse.move(at!.x + at!.width / 2, at!.y + at!.height / 2);
  await page.mouse.down();
  await expect(reply).not.toBeFocused();
  await page.waitForTimeout(100);
  expect(await two.getByRole('button', { name: 'Resolve' }).boundingBox()).toEqual(at);
  await page.mouse.up();
  await expect(page.getByRole('list', { name: 'Resolved' }).getByRole('article')).toHaveCount(2);

  // Elsewhere it closes once the press is over.
  const one = page.getByRole('article', { name: 'one' });
  await page.getByRole('textbox', { name: 'Reply to one' }).click();
  await expect(one.getByRole('button', { name: 'Cancel' })).toBeVisible();
  await page.getByText('The AI is not').last().click();
  await expect(one.getByRole('button', { name: 'Cancel' })).toHaveCount(0);
});

for (const width of [160, 180, 210, 240, 300]) {
  test(`the cards keep what they hold in a rail ${width} px wide`, async ({ page }) => {
    await page.setViewportSize({ width, height: 900 });
    await page.goto('/controls.html?rail');
    await expect(page.getByRole('textbox', { name: 'Comment' })).toBeVisible();
    // What a card holds ends before its edge, unless something in between cuts it off.
    const past = await page.evaluate(() =>
      [...document.querySelectorAll('.dc-thread, .dc-suggestion-card')].flatMap((card) => {
        const edge = card.getBoundingClientRect();
        // An icon button may stand 4 px into it, so that its picture is level with the words.
        const { paddingLeft, paddingRight } = getComputedStyle(card);
        const left = edge.left + parseFloat(paddingLeft) - 4;
        const right = edge.right - parseFloat(paddingRight) + 4;
        return [...card.querySelectorAll('*')]
          .filter((el) => {
            for (let up = el.parentElement!; up !== card; up = up.parentElement!)
              if (getComputedStyle(up).overflowX !== 'visible') return false;
            const box = el.getBoundingClientRect();
            return box.width > 1 && (box.right > right + 1 || box.left < left);
          })
          .map((el) => `${card.getAttribute('aria-label')}: ${el.className || el.tagName}`);
      }),
    );
    expect(past).toEqual([]);
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(width);
  });
}
