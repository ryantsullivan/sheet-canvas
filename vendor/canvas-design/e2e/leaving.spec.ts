import { expect, test } from '@playwright/test';

test.beforeEach(async ({ page }) => {
  await page.goto('/controls.html?leaving');
});

test('words that are being typed when the page closes are kept', async ({ page }) => {
  await page.getByRole('textbox', { name: 'Title' }).click();
  await page.keyboard.type('Faster claims');
  await page.reload();
  await expect(page.getByRole('status')).toHaveText('Faster claims');
});

test('the browser asks before it closes the page on a comment that was not sent', async ({
  page,
}) => {
  const asked: string[] = [];
  page.on('dialog', (dialog) => {
    asked.push(dialog.type());
    void dialog.accept();
  });
  const comment = page.getByRole('textbox', { name: 'Comment' });
  await comment.click();
  await page.keyboard.type('Is it nine days?');
  await page.reload();
  expect(asked).toEqual(['beforeunload']);
  // Nothing typed, or taken back: no question.
  await comment.click();
  await page.keyboard.type('Is');
  await page.getByRole('button', { name: 'Cancel' }).click();
  await page.reload();
  expect(asked).toHaveLength(1);
});

test('it does not ask where the page keeps the comment', async ({ page }) => {
  await page.goto('/controls.html?stored');
  const asked: string[] = [];
  page.on('dialog', (dialog) => {
    asked.push(dialog.type());
    void dialog.accept();
  });
  await page.getByRole('textbox', { name: 'Stored' }).click();
  await page.keyboard.type('Is it nine days?');
  await page.reload();
  expect(asked).toEqual([]);
});

test('while nothing can be saved, the browser asks before it closes the page on what was typed', async ({
  page,
}) => {
  const asked: string[] = [];
  page.on('dialog', (dialog) => {
    asked.push(dialog.type());
    void dialog.accept();
  });
  const stop = page.getByRole('button', { name: 'Stop the engine' });
  await stop.click();
  await page.reload();
  expect(asked).toHaveLength(0);
  await stop.click();
  await page.getByRole('textbox', { name: 'Title' }).click();
  await page.keyboard.type('Faster');
  await stop.focus();
  await page.reload();
  expect(asked).toEqual(['beforeunload']);
});

test('the bar for suggestions keeps its words on one line in a narrow window', async ({ page }) => {
  // 320 pixels is 200% zoom of the narrowest window, where the bar takes two rows.
  for (const width of [560, 320]) {
    await page.setViewportSize({ width, height: 500 });
    // The bar takes its second row a moment after the page has its new width.
    await expect(async () => {
      for (const button of await page.getByRole('button', { name: /all$|^Compare$/ }).all()) {
        const box = (await button.boundingBox())!;
        expect(box.height).toBeLessThan(40);
        expect(box.x).toBeGreaterThanOrEqual(0);
        expect(box.x + box.width).toBeLessThanOrEqual(width);
        expect(await button.evaluate((b) => b.scrollHeight - b.clientHeight)).toBeLessThanOrEqual(
          0,
        );
      }
    }).toPass({ timeout: 5000 });
  }
});
