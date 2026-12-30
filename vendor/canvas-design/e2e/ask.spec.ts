// Asking the AI on the page of all files, and what waits there for the person.
import { expect, test, type Page } from '@playwright/test';
import AxeBuilder from '@axe-core/playwright';

const header = (page: Page) => page.locator('header').getByRole('button', { name: 'Ask AI' });
const field = (page: Page) => page.getByRole('textbox', { name: 'Question for the AI' });
const asked = (page: Page) => page.getByRole('list', { name: 'Asked the AI' });
const heard = (page: Page, how: object) =>
  page.evaluate((detail) => dispatchEvent(new CustomEvent('heard', { detail })), how);

test('a request is sent, seen and answered in one place', async ({ page }) => {
  await page.goto('/home.html?every&claude');
  await header(page).click();
  await expect(field(page)).toBeFocused();
  await page.keyboard.type('Make a plan');
  await page.keyboard.press('Enter');
  await page.keyboard.type('for spring');
  await page.keyboard.press('Control+Alt+Enter');
  await expect(field(page)).toHaveValue('Make a plan\nfor spring');
  await page.keyboard.press('Control+Enter');
  await expect(field(page)).toHaveCount(0);
  await expect(header(page)).toBeFocused();
  await expect(asked(page)).toContainText('Make a plan\nfor spring');
  await expect(asked(page)).toContainText('Waiting for the AI.');
  await heard(page, { state: 'seen' });
  await expect(asked(page)).toContainText('The AI has seen this.');
  await heard(page, { state: 'answered', answer: 'It is made.' });
  await expect(asked(page)).toContainText('AI It is made.');
  await asked(page).getByRole('button', { name: 'Close' }).click();
  await expect(asked(page)).toHaveCount(0);
  await header(page).click();
  await expect(field(page)).toHaveValue('');
});

test('Alt A asks the AI from the empty title of a new file, and not from its words', async ({
  page,
}) => {
  await page.goto('/home.html?few&claude');
  const title = page.getByRole('textbox', { name: 'Title of a new deck' });
  await title.fill('Fair');
  await page.keyboard.press('Alt+a');
  await expect(title).toBeFocused();
  await title.fill('');
  await page.keyboard.press('Alt+a');
  await expect(field(page)).toBeFocused();
});

test('the words stay when they were not sent, and when nobody listens', async ({ page }) => {
  await page.goto('/home.html?every&claude');
  await expect(header(page)).toBeVisible();
  await page.keyboard.press('Alt+a');
  await field(page).fill('Bad');
  await page.keyboard.press('Control+Enter');
  await expect(page.getByRole('alert')).toHaveText('It was not sent: the canvas has stopped.');
  await expect(field(page)).toHaveValue('Bad');
  await field(page).fill('A budget');
  await page.keyboard.press('Escape');
  // They are there when the person comes back from a file, so opening one asks nothing. Closing the tab does.
  const asks: string[] = [];
  page.on('dialog', (dialog) => {
    asks.push(dialog.type());
    void dialog.dismiss();
  });
  await page.getByRole('link', { name: /^Unit costs/ }).click();
  await expect(page).toHaveURL(/open=/);
  await page.goBack();
  expect(asks).toEqual([]);
  await header(page).click();
  await expect(field(page)).toHaveValue('A budget');
  await page.close({ runBeforeUnload: true });
  await expect.poll(() => asks).toEqual(['beforeunload']);
  await page.keyboard.press('Control+Enter');
  await heard(page, { state: 'away' });
  await expect(asked(page)).toContainText('Your question is kept until it is.');
  // Taken back, the words can be changed.
  await asked(page).getByRole('button', { name: 'Take back' }).click();
  await expect(field(page)).toHaveValue('A budget');
  await expect(asked(page)).toHaveCount(0);
});

test('what is taken back never replaces what is being typed', async ({ page, context }) => {
  await context.grantPermissions(['clipboard-read', 'clipboard-write']);
  await page.goto('/home.html?every&claude');
  await page.getByRole('link', { name: /^Unit costs/ }).click({ button: 'right' });
  // As in every menu, it comes just before what deletes the file.
  const all = await page.getByRole('menuitem').allTextContents();
  expect(all.slice(-2).join()).toMatch(/^Ask AI.*,Delete/);
  await page.getByRole('menuitem', { name: 'Ask AI' }).click();
  await field(page).fill('Add a total');
  await page.keyboard.press('Control+Enter');
  await heard(page, { state: 'away' });
  await asked(page).getByRole('button', { name: 'Copy' }).click();
  const both = /^Add a total\n\nThat is about the workbook `.+`\.$/;
  await expect.poll(() => page.evaluate(() => navigator.clipboard.readText())).toMatch(both);
  await header(page).click();
  await field(page).fill('A plan');
  await page.keyboard.press('Escape');
  await asked(page).getByRole('button', { name: 'Take back' }).click();
  await expect(field(page)).toHaveValue(
    /^A plan\n\nAdd a total\n\nThat is about the workbook `.+`\.$/,
  );
});

test('what is taken back while another request goes out is not lost with it', async ({ page }) => {
  await page.goto('/home.html?every&claude');
  await header(page).click();
  await field(page).fill('A plan');
  await page.keyboard.press('Control+Enter');
  await expect(asked(page)).toContainText('A plan');
  await page.getByRole('link', { name: /^Unit costs/ }).click({ button: 'right' });
  await page.getByRole('menuitem', { name: 'Ask AI' }).click();
  await field(page).fill('Slow');
  await page.keyboard.press('Control+Enter');
  await page.keyboard.press('Escape');
  await asked(page).getByRole('button', { name: 'Take back' }).click();
  await expect(asked(page)).toContainText('Slow');
  await expect(field(page)).toHaveValue('A plan');
  await expect(page.getByRole('dialog', { name: 'Ask AI' })).not.toContainText('About');
});

test('where the browser keeps nothing, it asks before the words are lost', async ({ page }) => {
  await page.addInitScript(() => {
    Storage.prototype.setItem = () => {
      throw new Error('Blocked');
    };
  });
  await page.goto('/home.html?every&claude');
  await header(page).click();
  await field(page).fill('A plan');
  await page.keyboard.press('Escape');
  const asks: string[] = [];
  page.on('dialog', (dialog) => {
    asks.push(dialog.type());
    void dialog.dismiss();
  });
  await page.getByRole('link', { name: /^Unit costs/ }).click({ noWaitAfter: true });
  await expect.poll(() => asks).toEqual(['beforeunload']);
});

test('what the AI has by now is not taken back', async ({ page }) => {
  await page.goto('/home.html?every&claude&given');
  await header(page).click();
  await field(page).fill('A plan');
  await page.keyboard.press('Control+Enter');
  await asked(page).getByRole('button', { name: 'Take back' }).click();
  await expect(page.getByText('The AI has that already, so it was not taken back.')).toBeAttached();
  await expect(asked(page)).toContainText('A plan');
  await expect(field(page)).toHaveCount(0);
});

test('the words come back with the file they are about', async ({ page }) => {
  await page.goto('/home.html?every&claude');
  await page.getByRole('link', { name: /^Unit costs/ }).click({ button: 'right' });
  await page.getByRole('menuitem', { name: 'Ask AI' }).click();
  await field(page).fill('Add a total');
  page.on('dialog', (dialog) => void dialog.accept());
  await page.reload();
  await header(page).click();
  await expect(page.getByRole('dialog', { name: 'Ask AI' })).toContainText('About “Unit costs”');
  await expect(field(page)).toHaveValue('Add a total');
});

test('a request takes along the file it was asked from', async ({ page }) => {
  await page.goto('/home.html?every&claude');
  await page.getByRole('link', { name: /^Unit costs/ }).click({ button: 'right' });
  await page.getByRole('menuitem', { name: 'Ask AI' }).click();
  await expect(page.getByRole('dialog', { name: 'Ask AI' })).toContainText('About “Unit costs”');
  await expect(field(page)).toBeFocused();
  await field(page).fill('Add a total');
  await page.keyboard.press('Control+Enter');
  await expect(asked(page)).toContainText('About “Unit costs”');
  // The key works in the search too, where the letter is no word to look for.
  await page.getByRole('searchbox', { name: 'Search files' }).click();
  await page.keyboard.press('Alt+a');
  await expect(field(page)).toBeFocused();
  await page.keyboard.press('Escape');
  // One that cannot be opened from here is asked for with one press.
  await page.getByRole('button', { name: 'Ask AI to open' }).click();
  await expect(asked(page)).toContainText('Please open the clip');
});

test('a request that the AI did not finish is asked again', async ({ page }) => {
  await page.goto('/home.html?every&asked');
  const one = asked(page).getByRole('listitem').filter({ hasText: 'Translate the memo.' });
  await expect(one).toContainText('The AI stopped before it was done.');
  await one.getByRole('button', { name: 'Ask again' }).click();
  await expect(one).toContainText('Waiting for the AI.');
});

test('what waits for the person is in one line, with its files behind it', async ({ page }) => {
  await page.goto('/home.html?every&claude');
  const line = page.getByRole('button', { name: 'Waiting for you: 3 suggestions and 1 answer' });
  await line.click();
  const list = page.getByRole('list', { name: 'Waiting for you' });
  await expect(list.getByRole('listitem')).toHaveCount(2);
  await expect(list.getByRole('link', { name: /Pricing memo/ })).toContainText(
    '2 suggestions from the AI',
  );
  await page.getByRole('button', { name: 'Designs' }).click();
  await expect(
    page.getByRole('button', { name: 'Waiting for you: 1 suggestion and 1 answer' }),
  ).toBeVisible();
  await page.getByRole('button', { name: 'Decks' }).click();
  await expect(page.getByRole('button', { name: /^Waiting for you/ })).toHaveCount(0);
  await page.goto('/home.html?every');
  await expect(page.getByRole('button', { name: /^Waiting for you/ })).toHaveCount(0);
});

for (const theme of ['light', 'dark'] as const)
  test(`asking has no accessibility faults, ${theme}`, async ({ page }) => {
    await page.emulateMedia({ colorScheme: theme });
    await page.goto('/home.html?every&asked');
    await page.getByRole('button', { name: /^Waiting for you/ }).click();
    expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
    await header(page).click();
    await field(page).fill('A plan');
    expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
  });

test('undo takes back a run of typing, and not one letter', async ({ page }) => {
  await page.goto('/home.html?every&claude');
  await header(page).click();
  await expect(field(page)).toBeFocused();
  await page.keyboard.type('Make a chart of the costs');
  await page.keyboard.press('Control+z');
  await expect(field(page)).toHaveValue('');
  await page.keyboard.press('Control+Shift+z');
  await expect(field(page)).toHaveValue('Make a chart of the costs');
});

test('the key asks about the file that has the focus', async ({ page }) => {
  await page.goto('/home.html?every&claude');
  const form = page.locator('form').filter({ has: field(page) });
  await page.getByRole('link', { name: /^Unit costs/ }).focus();
  await page.keyboard.press('Alt+a');
  await expect(form).toContainText('About “Unit costs”');
  await page.keyboard.press('Escape');
  await page.getByRole('button', { name: /^Waiting for you/ }).click();
  await page.getByRole('link', { name: /^Pricing memo.* from the AI/ }).focus();
  await page.keyboard.press('Alt+a');
  await expect(form).toContainText('About “Pricing memo”');
});
