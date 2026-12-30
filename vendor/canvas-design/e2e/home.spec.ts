import { expect, test, type Page } from '@playwright/test';
import AxeBuilder from '@axe-core/playwright';

const open = (page: Page, name: string | RegExp) => page.getByRole('link', { name });
const title = (page: Page) => page.getByRole('textbox', { name: 'Title of a new deck' });
const only = (page: Page, name: string) =>
  page.getByRole('group', { name: 'Kind of file' }).getByRole('button', { name, exact: true });

test('with no files the keys are where a title begins one', async ({ page }) => {
  await page.goto('/home.html?none');
  await expect(title(page)).toBeFocused();
  await page.keyboard.type('Bad');
  await page.keyboard.press('Enter');
  await expect(page.getByRole('alert')).toHaveText('No deck was made: the folder is full.');
  await title(page).fill('The plan');
  await page.keyboard.press('Enter');
  await expect(open(page, /^The plan/)).toBeVisible();
  await expect(page.getByRole('alert')).toHaveCount(0);
});

test('a file is renamed, duplicated and deleted from its menu, and comes back', async ({
  page,
}) => {
  await page.goto('/home.html?few');
  await expect(page.getByRole('searchbox')).toHaveCount(0);
  await open(page, /^Quarterly review/).click({ button: 'right' });
  await page.getByRole('menuitem', { name: 'Rename' }).click();
  const name = page.getByRole('textbox', { name: 'Title of the deck' });
  await expect(name).toBeFocused();
  await page.keyboard.type('Yearly review');
  await page.keyboard.press('Enter');
  await expect(open(page, /^Yearly review/)).toBeFocused();

  await open(page, /^Yearly review/).hover();
  await page.getByRole('button', { name: 'More for Yearly review' }).click();
  await page.getByRole('menuitem', { name: 'Duplicate' }).click();
  await expect(open(page, /^Yearly review copy/)).toBeFocused();

  await page.keyboard.press('Delete');
  await expect(open(page, /^Yearly review copy/)).toHaveCount(0);
  await expect(page.getByText('“Yearly review copy” was deleted.')).toBeVisible();
  // The keys go on to the next file.
  await expect(open(page, /^Faster claims/)).toBeFocused();
  await page.keyboard.press('Control+z');
  await expect(open(page, /^Yearly review copy/)).toBeFocused();
  await expect(page.getByText('was deleted')).toHaveCount(0);

  await page.keyboard.press('Control+d');
  await expect(open(page, /^Yearly review copy 2|^Yearly review copy copy/)).toBeFocused();
});

test('Ctrl D duplicates the file that has the keys, and its menu says so', async ({ page }) => {
  await page.goto('/home.html?few');
  await open(page, /^Faster claims/).focus();
  await page.keyboard.press('ControlOrMeta+d');
  await expect(open(page, /^Faster claims copy/)).toBeVisible();
  await page.getByRole('button', { name: 'More for Quarterly review' }).click();
  await expect(page.getByRole('menuitem', { name: 'Duplicate' })).toContainText('D');
});

test('Escape leaves a title as it was, and F2 asks for another', async ({ page }) => {
  await page.goto('/home.html?few');
  await open(page, /^Faster claims/).focus();
  await page.keyboard.press('F2');
  await page.keyboard.type('Not this');
  await page.keyboard.press('Escape');
  await expect(open(page, /^Faster claims/)).toBeFocused();
});

test('a key held down deletes one file, and in the open menu none', async ({ page }) => {
  await page.goto('/home.html?few');
  const files = page.getByRole('listitem');
  const before = await files.count();
  await page.getByRole('button', { name: 'More for Quarterly review' }).focus();
  await page.keyboard.press('Enter');
  await page.getByRole('menuitem', { name: 'Duplicate' }).press('Delete');
  await page.keyboard.press('Escape');
  await expect(page.getByRole('menu')).toHaveCount(0);
  await expect(files).toHaveCount(before);
  await open(page, /^Quarterly review/).focus();
  await page.keyboard.down('Delete');
  await expect(files).toHaveCount(before - 1);
  await page.keyboard.down('Delete');
  await page.keyboard.down('Delete');
  await page.keyboard.up('Delete');
  await page.waitForTimeout(300);
  await expect(files).toHaveCount(before - 1);
  // Two presses on Undo bring it back once.
  await page.getByRole('button', { name: 'Undo' }).dblclick();
  await expect(files).toHaveCount(before);
  await expect(page.getByRole('alert')).toHaveCount(0);
});

test('every deleted file comes back, the last first', async ({ page }) => {
  await page.goto('/home.html?few');
  const files = page.getByRole('listitem');
  const before = await files.count();
  await open(page, /^Quarterly review/).focus();
  await page.keyboard.press('Delete');
  await expect(files).toHaveCount(before - 1);
  await page.keyboard.press('Delete');
  await expect(files).toHaveCount(before - 2);
  await page.getByRole('button', { name: 'Close' }).click();
  // From the empty field of a new title too.
  await page.getByRole('textbox', { name: 'Title of a new deck' }).click();
  await page.keyboard.press('Control+z');
  await expect(files).toHaveCount(before - 1);
  await page.keyboard.press('Control+z');
  await expect(files).toHaveCount(before);
  await expect(open(page, /^Quarterly review/)).toBeVisible();
});

test('a file that cannot be opened says why, and can only be deleted', async ({ page }) => {
  await page.goto('/home.html?few');
  await page.getByText('This deck cannot be opened.').click({ button: 'right' });
  await expect(page.getByRole('menuitem')).toHaveText([/Copy a message for the AI/, /Delete/]);
  await page.getByRole('menuitem', { name: 'Delete' }).click();
  await expect(page.getByText('This deck cannot be opened.')).toHaveCount(0);
  await expect(open(page, /^Team offsite/)).toBeFocused();
});

test('a press on the words of a card opens the file', async ({ page }) => {
  await page.goto('/home.html?few');
  const words = (await page.getByText('3 slides, changed 2 h ago').boundingBox())!;
  await page.mouse.click(words.x + 5, words.y + 5);
  await expect(page).toHaveURL(/open=1/);
});

test('a search also finds files by what is in them, after those with the words in the title', async ({
  page,
}) => {
  await page.goto('/home.html');
  const files = page.getByRole('listitem').getByRole('link');
  await page.getByRole('searchbox').fill('interviews');
  await expect(files).toHaveText([/^Customer interviews/, /^Hiring plan/]);
  await page.getByRole('searchbox').fill('budget');
  await expect(files).toHaveText([/^Budget/]);
});

test('many files can be searched', async ({ page }) => {
  await page.goto('/home.html');
  const search = page.getByRole('searchbox', { name: 'Search decks' });
  await search.fill('plan');
  await expect(page.getByRole('listitem')).toHaveCount(2);
  await search.fill('zebra');
  await expect(page.getByText('No decks match.')).toBeVisible();
  await search.press('Escape');
  await expect(page.getByRole('listitem')).toHaveCount(10);
});

for (const [files, address] of [
  ['many files', '/home.html'],
  ['no files', '/home.html?none'],
] as const)
  test(`everything fits at 400% zoom, with ${files}`, async ({ page }) => {
    await page.setViewportSize({ width: 360, height: 225 });
    await page.goto(address);
    const make = (await page.getByRole('button', { name: 'New deck' }).boundingBox())!;
    expect(make.x + make.width).toBeLessThanOrEqual(360);
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(
      360,
    );
  });

for (const scheme of ['light', 'dark'] as const)
  test(`axe finds nothing on it, ${scheme}`, async ({ page }) => {
    await page.emulateMedia({ colorScheme: scheme });
    for (const which of ['?none', '?few', '']) {
      await page.goto(`/home.html${which}`);
      await expect(title(page)).toBeVisible();
      const { violations } = await new AxeBuilder({ page }).analyze();
      expect(violations.map((v) => `${v.id}: ${v.nodes[0]?.html}`)).toEqual([]);
    }
  });

test.describe('with every kind', () => {
  test('a kind is shown by itself, is in the address, and Back works', async ({ page }) => {
    await page.goto('/home.html?every');
    const files = page.getByRole('main').locator('.dc-home-files > li');
    await expect(files).toHaveCount(6);
    await expect(only(page, 'All')).toHaveAttribute('aria-pressed', 'true');
    await only(page, 'Workbooks').click();
    await expect(files).toHaveCount(1);
    await expect(page).toHaveURL(/kind=sheet/);
    await only(page, 'Decks').click();
    await expect(open(page, /^Faster claims, Deck, 2 slides/)).toBeVisible();
    await page.goBack();
    await expect(open(page, /^Unit costs, Workbook/)).toBeVisible();
    await page.goBack();
    await expect(files).toHaveCount(6);
    // A link leads to one kind.
    await page.goto('/home.html?every&kind=board');
    await expect(only(page, 'Boards')).toHaveAttribute('aria-pressed', 'true');
    await expect(files).toHaveCount(1);
    // One that is not here shows everything.
    await page.goto('/home.html?every&kind=zebra');
    await expect(files).toHaveCount(6);
  });

  test('a new file is of any kind that can be made', async ({ page }) => {
    await page.goto('/home.html?every');
    await page.getByRole('button', { name: 'New file' }).click();
    await expect(page.getByRole('radio')).toHaveCount(5);
    await expect(page.getByRole('textbox', { name: 'Title of the new file' })).toBeFocused();
    await page.keyboard.type('Bad');
    await page.getByText('Workbook', { exact: true }).click();
    await page.getByRole('button', { name: 'Start the workbook' }).click();
    await expect(page.getByRole('dialog').getByRole('alert')).toHaveText(
      'No deck was made: the folder is full.',
    );
    await page.getByRole('textbox', { name: 'Title of the new file' }).fill('Costs');
    await page.keyboard.press('Enter');
    await expect(open(page, /^Costs, Workbook/)).toBeVisible();
  });

  test('the kind that is shown is the one to begin with, and the page menu names each', async ({
    page,
  }) => {
    await page.goto('/home.html?every&kind=design');
    await page.getByRole('button', { name: 'New file' }).click();
    await expect(page.getByRole('radio', { name: 'Design' })).toBeChecked();
    await page.keyboard.press('Escape');
    await expect(page.getByRole('button', { name: 'New file' })).toBeFocused();
    await page.getByRole('heading', { name: 'All files' }).click({ button: 'right' });
    await expect(page.getByRole('menuitem', { name: /^New/ })).toHaveCount(5);
    await page.getByRole('menuitem', { name: 'New board' }).click();
    await expect(page.getByRole('radio', { name: 'Board' })).toBeChecked();
    await expect(page.getByRole('textbox', { name: 'Title of the new file' })).toBeFocused();
  });

  test('with nothing yet, the form is on the page', async ({ page }) => {
    await page.goto('/home.html?nothing');
    await expect(page.getByText('There are no files in this project yet.')).toBeVisible();
    await expect(page.getByRole('textbox', { name: 'Title of the new file' })).toBeFocused();
    await page.keyboard.type('First');
    await page.getByRole('radio', { name: 'Document' }).press('ArrowRight');
    await page.keyboard.press('Enter');
    await expect(open(page, /^First, Deck/)).toBeVisible();
  });

  test('a design and a board in one folder are two files', async ({ page }) => {
    await page.goto('/home.html?every');
    await open(page, /^Launch week, Board/).focus();
    await page.keyboard.press('F2');
    await page.keyboard.type('Week one');
    await page.keyboard.press('Enter');
    await expect(open(page, /^Week one, Board/)).toBeFocused();
    await expect(open(page, /^Sign-up screens, Design/)).toBeVisible();
    await page.keyboard.press('Delete');
    await expect(open(page, /^Week one/)).toHaveCount(0);
    await expect(open(page, /^Sign-up screens, Design/)).toBeVisible();
    await page.keyboard.press('Control+z');
    await expect(open(page, /^Week one, Board/)).toBeFocused();
  });

  test('a file whose canvas is elsewhere has its name and a message for the AI', async ({
    page,
    context,
  }) => {
    await context.grantPermissions(['clipboard-read', 'clipboard-write']);
    await page.goto('/home.html?every');
    const clip = page.getByRole('listitem').filter({ hasText: 'how-it-works' });
    await expect(clip.getByRole('link')).toHaveCount(0);
    await clip.getByRole('button', { name: 'Ask AI to open' }).click();
    await expect(clip.getByRole('status')).toHaveText('Copied. Paste it in Claude Code.');
    expect(await page.evaluate(() => navigator.clipboard.readText())).toContain('clips/how-it');
  });

  test('what is out of the way is behind a line, and search finds it', async ({ page }) => {
    await page.goto('/home.html?every');
    await expect(page.getByText('About this project')).toHaveCount(0);
    const line = page.getByRole('button', { name: 'Other Markdown files (2)' });
    await line.click();
    await expect(open(page, /^About this project/)).toBeVisible();
    await line.click();
    await expect(open(page, /^About this project/)).toHaveCount(0);
    await page.getByRole('searchbox').fill('about');
    await expect(open(page, /^About this project, Document/)).toBeVisible();
    await page.getByRole('searchbox').fill('');
    await only(page, 'Decks').click();
    await expect(line).toHaveCount(0);
  });

  test('a deleted file is put back from the list', async ({ page }) => {
    await page.goto('/home.html?every&kind=board');
    await expect(page.getByRole('button', { name: /^Deleted/ })).toHaveCount(0);
    await open(page, /^Launch week/).focus();
    await page.keyboard.press('Delete');
    await page.getByRole('button', { name: 'Deleted (1)' }).click();
    await only(page, 'All').click();
    await expect(page.getByText('It was never committed')).toHaveCount(1);
    await page.getByRole('button', { name: 'Put back Launch week' }).click();
    await expect(open(page, /^Launch week, Board/)).toBeFocused();
    // Undo has nothing more to bring back.
    await expect(page.getByRole('button', { name: 'Undo' })).toHaveCount(0);
    await page.keyboard.press('Control+z');
    await expect(page.getByRole('alert')).toHaveCount(0);
    await page.getByRole('button', { name: 'Put back Spring plan' }).click();
    await expect(page.getByRole('button', { name: /^Deleted/ })).toHaveCount(0);
  });

  test('a file that comes back to another place says so', async ({ page }) => {
    await page.goto('/home.html?every&taken');
    await open(page, /^Launch week/).focus();
    await page.keyboard.press('Delete');
    await page.keyboard.press('Control+z');
    await expect(
      page.getByText('“Launch week” is now launch-2, since its place was taken.'),
    ).toBeVisible();
    await expect(open(page, /^Launch week/)).toBeFocused();
  });

  test('5,000 files are quick, and coming back finds the page as it was', async ({ page }) => {
    await page.goto('/home.html?many');
    const files = page.locator('.dc-home-files > li');
    await expect(files.first()).toBeVisible();
    expect(await files.count()).toBeLessThan(200);
    await page.getByRole('searchbox').fill('budget');
    await expect(files.first()).toContainText('Budget');
    await page.getByRole('button', { name: 'Decks', exact: true }).click();
    for (let i = 0; i < 4; i++) {
      await page.mouse.wheel(0, 9000);
      await page.waitForTimeout(100);
    }
    const seen = files.nth(70).getByRole('link');
    await seen.scrollIntoViewIfNeeded();
    const y = await page.evaluate(() => scrollY);
    const name = (await seen.getAttribute('aria-label'))!;
    await seen.click();
    await expect(page).toHaveURL(/open=/);
    await page.goBack();
    await expect(page.getByRole('searchbox')).toHaveValue('budget');
    await expect(page.getByRole('link', { name })).toBeInViewport();
    expect(Math.abs((await page.evaluate(() => scrollY)) - y)).toBeLessThan(50);
  });
});

test('a picture that does not come is asked for again', async ({ page }) => {
  await page.clock.install();
  let asked = 0;
  await page.route('**/cover.svg', (route) =>
    ++asked === 1
      ? route.fulfill({ status: 503 })
      : route.fulfill({
          contentType: 'image/svg+xml',
          body: '<svg xmlns="http://www.w3.org/2000/svg" width="16" height="9"/>',
        }),
  );
  await page.goto('/home.html?cover');
  await expect.poll(() => asked).toBe(1);
  await page.clock.runFor(16_000);
  await expect(page.locator('.dc-file-picture > img[src="cover.svg"]')).toBeVisible();
});

for (const scheme of ['light', 'dark'] as const)
  test(`axe finds nothing on every kind, ${scheme}`, async ({ page }) => {
    await page.emulateMedia({ colorScheme: scheme });
    const check = async () => {
      const { violations } = await new AxeBuilder({ page }).analyze();
      expect(violations.map((v) => `${v.id}: ${v.nodes[0]?.html}`)).toEqual([]);
    };
    await page.goto('/home.html?nothing');
    await expect(page.getByRole('radio').first()).toBeVisible();
    await check();
    await page.goto('/home.html?every');
    await page.getByRole('button', { name: 'Deleted (1)' }).click();
    await check();
    await page.getByRole('button', { name: 'New file' }).click();
    await check();
  });

test('the way to all files is where the engine says, or the canvas’s own list', async ({
  page,
}) => {
  let home: string | null = 'http://127.0.0.1:9/k/home/?key=made-up';
  let stopped = false;
  await page.route('**/api/home/where', (route) =>
    stopped
      ? route.abort()
      : home === null
        ? route.fulfill({ status: 404, body: 'Not here.' })
        : route.fulfill({ json: { href: home } }),
  );
  await page.goto('/home.html?bar');
  const link = page.getByRole('link', { name: 'All files' });
  await expect(link).toHaveAttribute('href', home);
  // An engine that has stopped for now says nothing, and changes nothing.
  stopped = true;
  const asked = page.waitForEvent('requestfailed');
  await page.evaluate(() => window.dispatchEvent(new Event('focus')));
  await asked;
  await expect(link).toHaveAttribute('href', home);
  stopped = false;
  // The engine that had the home page is gone when the person comes back.
  home = null;
  await page.evaluate(() => window.dispatchEvent(new Event('focus')));
  await expect(link).toHaveAttribute('href', './');
});

test.describe('where things meet', () => {
  const field = (page: Page) => page.getByRole('textbox', { name: 'Title of the new file' });
  const undo = (page: Page) => page.keyboard.press('Control+z');

  test('files behind a line are files too: they are searched, and nothing says there are none', async ({
    page,
  }) => {
    await page.goto('/home.html?aside');
    // With nothing else to see the line is open, and can be closed.
    const line = page.getByRole('button', { name: 'Other Markdown files (2)' });
    await expect(open(page, /^About this project/)).toBeVisible();
    await expect(
      page.getByText(/^There are no .* or .* in this project yet\. Press New file/),
    ).toBeVisible();
    // The page stays still behind the panel for a new file.
    const at = (await line.boundingBox())!.y;
    await page.getByRole('button', { name: 'New file' }).click();
    await expect(field(page)).toBeVisible();
    expect((await line.boundingBox())!.y).toBe(at);
    await page.keyboard.press('Escape');
    await expect(field(page)).toHaveCount(0);
    await line.click();
    await expect(
      page.getByText('The files of this project are under “Other Markdown files”.'),
    ).toBeVisible();
    await only(page, 'Documents').click();
    await expect(open(page, /^About this project/)).toBeVisible();
    await line.click();
    await expect(page.getByRole('button', { name: 'New file' })).toBeVisible();
    await page.getByRole('searchbox').fill('setting');
    await expect(open(page, /^Setting it up/)).toBeVisible();
    // Deleted from a search, it comes back into it.
    await open(page, /^Setting it up/).focus();
    await page.keyboard.press('Delete');
    await expect(open(page, /^Setting it up/)).toHaveCount(0);
    await undo(page);
    await expect(open(page, /^Setting it up/)).toBeFocused();
    // With the last deleted one back there is only its line again, which opens.
    await page.keyboard.press('Delete');
    await page.getByRole('searchbox').fill('');
    await page.getByRole('button', { name: 'Deleted (1)' }).click();
    await page.getByRole('button', { name: 'Put back Setting it up' }).click();
    await expect(open(page, /^Setting it up/)).toBeFocused();
    // Beside other files it goes behind its line, which is said.
    await page.goto('/home.html?every');
    await page.getByRole('button', { name: 'Other Markdown files (2)' }).click();
    await open(page, /^Setting it up/).focus();
    await page.keyboard.press('Delete');
    await page.getByRole('button', { name: 'Deleted (2)' }).click();
    await page.getByRole('button', { name: 'Put back Setting it up' }).click();
    await expect(page.getByText('“Setting it up” is under “Other Markdown files”.')).toBeVisible();
  });

  test('a project with nothing but Markdown that cannot be opened here begins as an empty one', async ({
    page,
  }) => {
    await page.goto('/home.html?nothing&readme');
    await expect(page.getByText(/^There are no .+ or .+ in this project yet\./)).toBeVisible();
    await expect(field(page)).toBeFocused();
    await expect(page.getByRole('button', { name: 'New file' })).toHaveCount(0);
    const line = page.getByRole('button', { name: /^Other Markdown files, which need/ });
    await expect(line).toHaveAttribute('aria-expanded', 'false');
    await line.click();
    await expect(page.getByText('About this project')).toBeVisible();
    await expect(page.getByRole('button', { name: /^Ask AI to open/ }).first()).toBeVisible();
    // With one kind chosen the way back to all of them is there, and many files can be searched.
    await page.goto('/home.html?nothing&readme&kind=deck');
    await only(page, 'All').click();
    await expect(line).toBeVisible();
    await page.goto('/home.html?nothing&readme&many');
    const search = page.getByRole('searchbox');
    // A title that was begun waits, and does not take the keys from the search.
    await field(page).fill('My first');
    await search.fill('setting');
    await expect(page.getByText('Setting it up')).toBeVisible();
    await expect(search).toBeFocused();
    await search.fill('');
    await expect(field(page)).toHaveValue('My first');
    await expect(search).toBeFocused();
  });

  test('a title goes on under the button when the first file comes meanwhile', async ({ page }) => {
    await page.goto('/home.html?nothing');
    await expect(field(page)).toBeFocused();
    await page.keyboard.type('My fir');
    await page.evaluate(() => window.dispatchEvent(new Event('made')));
    await expect(open(page, /^Faster claims/)).toBeAttached();
    await expect(field(page)).toBeFocused();
    await page.keyboard.type('st');
    await expect(field(page)).toHaveValue('My first');
  });

  test('a refusal is said also when the form was closed before it came', async ({ page }) => {
    await page.goto('/home.html?every');
    await page.getByRole('button', { name: 'New file' }).click();
    await page.keyboard.type('Slow');
    await page.keyboard.press('Enter');
    await page.keyboard.press('Escape');
    await expect(page.getByRole('alert')).toContainText('the folder is full');
    // What was typed is still there to try again.
    await page.getByRole('button', { name: 'New file' }).click();
    await expect(field(page)).toHaveValue('Slow');
  });

  test('each deletion of one path is undone by itself', async ({ page }) => {
    await page.goto('/home.html?every');
    const board = open(page, /^Launch week, Board/);
    const second = async () => {
      await board.focus();
      await page.keyboard.press('Delete');
      await expect(board).toHaveCount(0);
    };
    await second();
    // Another one takes its place, and is deleted too.
    await page.evaluate(() => window.dispatchEvent(new Event('again')));
    await second();
    await page.getByRole('button', { name: 'Deleted (3)' }).click();
    await page.getByRole('button', { name: 'Put back Launch week' }).nth(1).dblclick({ delay: 5 });
    await expect(board).toHaveCount(1);
    await expect(page.getByRole('button', { name: 'Deleted (2)' })).toBeVisible();
    await second();
    await undo(page);
    await expect(board).toHaveCount(1);
    await expect(page.getByRole('alert')).toHaveCount(0);
  });

  test('with its kind’s last file gone, the keys are on the page still', async ({ page }) => {
    await page.goto('/home.html?every&kind=deck');
    await open(page, /^Faster claims/).focus();
    await page.keyboard.press('Delete');
    await expect(page.getByRole('button', { name: 'New file' })).toBeFocused();
  });

  test('a file that opened in another tab leaves this page as it is', async ({ page }) => {
    await page.goto('/home.html');
    await page.getByRole('searchbox').fill('plan');
    await open(page, /^Hiring plan/).click({ modifiers: ['ControlOrMeta'] });
    await page.getByRole('searchbox').fill('');
    await page.reload();
    await expect(page.getByRole('listitem')).toHaveCount(10);
    await expect(page.getByRole('searchbox')).toHaveValue('');
  });

  test('a picture that hangs does not hold up the others', async ({ page }) => {
    await page.clock.install();
    const asked: string[] = [];
    await page.route('**/hangs-*.svg', (route) => void asked.push(route.request().url()));
    await page.goto('/home.html?hangs');
    await expect.poll(() => asked.length).toBe(3);
    // Those that hang are given up, first three and then the other three.
    await page.clock.runFor(11_000);
    await expect.poll(() => asked.length).toBe(6);
    await page.clock.runFor(11_000);
    await expect(page.locator('.dc-file-picture > img')).toHaveCount(3);
  });

  test('a file behind a line has the menu and the keys of a card', async ({ page }) => {
    await page.goto('/home.html?every');
    await page.getByRole('button', { name: 'Other Markdown files (2)' }).click();
    await open(page, /^Setting it up/).focus();
    await page.keyboard.press('F2');
    await page.keyboard.type('Set up');
    await page.keyboard.press('Enter');
    await expect(open(page, /^Set up/)).toBeFocused();
    await open(page, /^Set up/).click({ button: 'right' });
    await expect(page.getByRole('menuitem', { name: 'Duplicate' })).toBeVisible();
    await page.keyboard.press('Escape');
    await page.getByRole('button', { name: 'More for Set up' }).click();
    await page.getByRole('menuitem', { name: 'Delete' }).click();
    await expect(open(page, /^Set up/)).toHaveCount(0);
    await expect(open(page, /^About this project/)).toBeFocused();
    await undo(page);
    await expect(open(page, /^Set up/)).toBeFocused();
    // It had only its name on disk before, which is no title to give it.
    await undo(page);
    await expect(
      page.getByText('“Set up” had no title that this page knew of before'),
    ).toBeVisible();
    await expect(open(page, /^Set up/)).toBeVisible();
  });

  test('a title is undone too, also on a file that came back to another place', async ({
    page,
  }) => {
    await page.goto('/home.html?every&taken');
    await open(page, /^Launch week/).focus();
    await page.keyboard.press('F2');
    await page.keyboard.type('Go');
    await page.keyboard.press('Enter');
    await expect(open(page, /^Go, Board/)).toBeFocused();
    await page.keyboard.press('Delete');
    await expect(open(page, /^Go, Board/)).toHaveCount(0);
    await undo(page);
    await expect(open(page, /^Go, Board/)).toBeFocused();
    await page.locator('h1').click({ button: 'right' });
    await page.getByRole('menuitem', { name: 'Undo rename' }).click();
    await expect(open(page, /^Launch week, Board/)).toBeVisible();
    await expect(page.getByRole('alert')).toHaveCount(0);
  });

  test('a new file with no title says what is missing', async ({ page }) => {
    await page.goto('/home.html?every');
    await page.getByRole('button', { name: 'New file' }).click();
    await page.getByRole('button', { name: 'Start the document' }).click();
    await expect(page.getByRole('alert')).toHaveText('Type a title first.');
    await expect(field(page)).toBeFocused();
    await page.keyboard.type('A');
    await expect(page.getByRole('alert')).toHaveCount(0);
    await page.goto('/home.html?few');
    await page.getByRole('button', { name: 'New deck' }).click();
    await expect(page.getByRole('alert')).toHaveText('Type a title first.');
    await expect(title(page)).toBeFocused();
    // Once the person goes on elsewhere, it is over.
    await page.keyboard.press('Shift+Tab');
    await expect(title(page)).not.toBeFocused();
    await expect(page.getByRole('alert')).toHaveCount(0);
  });

  test('a deletion that takes long is said, and Undo is whole beside a long title', async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1024, height: 700 });
    await page.goto('/home.html?every&long&slow');
    await open(page, /^A title that goes on/).focus();
    await page.keyboard.press('Delete');
    await expect(page.locator('.dc-file[aria-busy]')).toHaveCount(1);
    const said = page.locator('.dc-home-notes');
    await expect(said).toContainText('Deleting “A title that goes on');
    await expect(said).toContainText('…” was deleted.');
    await expect(page.getByText('Deleting')).toHaveCount(0);
    const button = (await page.getByRole('button', { name: 'Undo' }).boundingBox())!;
    expect(button.width).toBeGreaterThan(button.height);
    const note = (await page.locator('.dc-home-notes p').boundingBox())!;
    expect(note.height).toBeLessThan(60);
    expect(note.width).toBeLessThan(600);
  });

  test('the page is whole when narrow, and its margins have its menu when wide', async ({
    page,
  }) => {
    await page.setViewportSize({ width: 360, height: 700 });
    await page.goto('/home.html?every');
    await expect(open(page, /^Launch week/)).toBeVisible();
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(360);
    await page.setViewportSize({ width: 1600, height: 800 });
    await page.mouse.click(20, 400, { button: 'right' });
    await expect(page.getByRole('menuitem', { name: 'New document' })).toBeVisible();
  });

  test('undoing a title keeps one that was given since, and is for its own file', async ({
    page,
  }) => {
    await page.goto('/home.html?every&taken');
    const board = page.locator('[data-file="board:launch"] .dc-file-open');
    const rename = async (title: string) => {
      await board.focus();
      await page.keyboard.press('F2');
      await page.keyboard.type(title);
      await page.keyboard.press('Enter');
      await expect(open(page, new RegExp(`^${title}, Board`))).toBeFocused();
    };
    await rename('Mine');
    await page.evaluate(() => window.dispatchEvent(new Event('renamed')));
    await expect(open(page, /^By AI, Board/)).toBeVisible();
    await undo(page);
    await expect(page.getByText('“By AI” got that title after you renamed it')).toBeVisible();
    await expect(open(page, /^By AI, Board/)).toBeVisible();
    // One is deleted, and another at its path is renamed.
    await rename('First');
    await page.keyboard.press('Delete');
    await expect(board).toHaveCount(0);
    await page.evaluate(() => window.dispatchEvent(new Event('again')));
    await rename('Second');
    await page.getByRole('button', { name: 'Undo' }).click();
    await expect(open(page, /^First, Board/)).toBeVisible();
    await page.locator('h1').click();
    await undo(page);
    await expect(open(page, /^Launch week, Board/)).toBeVisible();
    await expect(open(page, /^First, Board/)).toBeVisible();
    await undo(page);
    await expect(open(page, /^By AI, Board/)).toBeVisible();
  });

  test('coming back finds a long list behind a line as it was', async ({ page }) => {
    await page.goto('/home.html?aside&many');
    const row = page.locator('.dc-file-row');
    await expect(row.first()).toBeVisible();
    expect(await row.count()).toBeLessThan(200);
    for (let i = 0; i < 4; i++) {
      await page.locator('.dc-home-lines ul').evaluate((ul) => ul.scrollTo(0, 1e6));
      await page.waitForTimeout(100);
    }
    const seen = row.nth(150).getByRole('link');
    await seen.scrollIntoViewIfNeeded();
    await page.waitForTimeout(100);
    const was = (await row.nth(150).boundingBox())!.y;
    await seen.click();
    await expect(page).toHaveURL(/open=/);
    await page.goBack();
    await expect(row.nth(150).getByRole('link')).toContainText('Hiring plan 148');
    await expect(row.nth(150)).toBeInViewport();
    expect(Math.abs((await row.nth(150).boundingBox())!.y - was)).toBeLessThan(3);
  });

  test('the title of a card has its own undo, also when it was emptied', async ({ page }) => {
    await page.goto('/home.html?every');
    const card = page.locator('[data-file="board:launch"]');
    await card.locator('.dc-file-open').focus();
    await page.keyboard.press('F2');
    await page.keyboard.type('One');
    await page.keyboard.press('Enter');
    await expect(open(page, /^One, Board/)).toBeFocused();
    await page.keyboard.press('F2');
    const title = card.getByRole('textbox');
    await expect(title).toHaveValue('One');
    await page.keyboard.press('Backspace');
    await expect(title).toHaveValue('');
    await undo(page);
    await expect(title).toHaveValue('One');
    await page.keyboard.press('Escape');
    await expect(open(page, /^One, Board/)).toBeVisible();
  });

  test('two titles are undone by two quick presses', async ({ page }) => {
    await page.goto('/home.html?every');
    for (const title of ['One', 'Two']) {
      await page.locator('[data-file="board:launch"] .dc-file-open').focus();
      await page.keyboard.press('F2');
      await page.keyboard.type(title);
      await page.keyboard.press('Enter');
      await expect(open(page, new RegExp(`^${title}, Board`))).toBeFocused();
    }
    await undo(page);
    await undo(page);
    await expect(open(page, /^Launch week, Board/)).toBeVisible();
    await expect(page.getByText('got that title')).toHaveCount(0);
  });

  test('Undo takes a copy back, and Redo brings it again', async ({ page }) => {
    await page.goto('/home.html?every');
    await open(page, /^Launch week/).click({ button: 'right' });
    await page.getByRole('menuitem', { name: 'Duplicate' }).click();
    await expect(open(page, /^Launch week copy/)).toBeFocused();
    await undo(page);
    await expect(open(page, /^Launch week copy/)).toHaveCount(0);
    await expect(page.getByText('The copy “Launch week copy” was taken back.')).toBeVisible();
    await page.keyboard.press('Control+Shift+z');
    await expect(open(page, /^Launch week copy/)).toBeFocused();
  });

  test('the command menu has every action, and the sheet its keys', async ({ page }) => {
    await page.goto('/home.html?every');
    await open(page, /^Launch week/).focus();
    await page.keyboard.press('Control+k');
    await page.keyboard.type('rename');
    await page.keyboard.press('Enter');
    await expect(page.getByRole('textbox', { name: 'Title of the board' })).toBeFocused();
    await page.keyboard.type('Go');
    await page.keyboard.press('Enter');
    await expect(open(page, /^Go, Board/)).toBeFocused();
    await page.keyboard.press('Control+k');
    await page.keyboard.type('show dec');
    await page.keyboard.press('Enter');
    await expect(only(page, 'Decks')).toHaveAttribute('aria-pressed', 'true');
    await page.keyboard.press('Control+/');
    const sheet = page.getByRole('dialog', { name: 'Keyboard shortcuts' });
    await expect(sheet.getByText('Redo')).toBeVisible();
    await expect(sheet.getByText('Rename', { exact: true })).toBeVisible();
  });

  test('a file is found by the name of its kind', async ({ page }) => {
    await page.goto('/home.html?every');
    await page.getByRole('searchbox').fill('workbook');
    await expect(open(page, /^Unit costs/)).toBeVisible();
    await expect(page.locator('.dc-home-files > li')).toHaveCount(1);
  });

  test('forced colours show what is chosen, and where a menu ends', async ({ page }) => {
    await page.emulateMedia({ forcedColors: 'active' });
    await page.goto('/home.html?every');
    const back = (name: string) =>
      only(page, name).evaluate((b) => getComputedStyle(b).backgroundColor);
    const chosen = await page.evaluate(() => {
      const one = document.createElement('i');
      one.style.cssText = 'forced-color-adjust: none; background: Highlight';
      document.body.append(one);
      return getComputedStyle(one).backgroundColor;
    });
    expect(await back('All')).toBe(chosen);
    expect(await back('Decks')).not.toBe(chosen);
    await open(page, /^Launch week/).click({ button: 'right' });
    await expect(page.getByRole('menu')).toHaveCSS('border-top-style', 'solid');
    await page.keyboard.press('ArrowDown');
    await expect(page.locator('[role="menuitem"][data-highlighted]')).toHaveCSS(
      'outline-style',
      'solid',
    );
  });

  test('a damaged file behind a line can be read on a narrow page', async ({ page }) => {
    await page.setViewportSize({ width: 360, height: 700 });
    await page.goto('/home.html?aside&damaged');
    const words = page.getByText('This document cannot be opened.');
    expect((await words.boundingBox())!.width).toBeGreaterThan(160);
  });

  test('a title is asked for from the command menu, also where its file is not shown', async ({
    page,
  }) => {
    await page.goto('/home.html?every');
    await open(page, /^Launch week/).focus();
    await page.getByRole('searchbox').fill('costs');
    await expect(open(page, /^Launch week/)).toHaveCount(0);
    await page.keyboard.press('Control+k');
    await page.keyboard.type('rename');
    await page.keyboard.press('Enter');
    await expect(page.getByRole('textbox', { name: 'Title of the board' })).toBeFocused();
  });

  test('holding the keys for Undo takes one thing back', async ({ page }) => {
    await page.goto('/home.html?every');
    for (const name of [/^Launch week/, /^Unit costs/]) {
      await open(page, name).focus();
      await page.keyboard.press('Delete');
      await expect(open(page, name)).toHaveCount(0);
    }
    await page.keyboard.down('Control');
    for (let i = 0; i < 4; i++) await page.keyboard.down('z');
    await page.keyboard.up('z');
    await page.keyboard.up('Control');
    await expect(open(page, /^Unit costs/)).toBeFocused();
    await page.waitForTimeout(300);
    await expect(open(page, /^Launch week/)).toHaveCount(0);
  });
});

test('the command menu of a canvas finds the files of the project', async ({ page }) => {
  const file = { kind: 'deck', changed: 1, href: '/home.html?bar&file=1', can: [] };
  const files = [
    { ...file, path: 'chart.deck', title: 'Charts we use', opened: 5 },
    // The page that the menu is on.
    { ...file, path: 'here.deck', title: 'Here', opened: 9, href: '/home.html?menu=1' },
    { kind: 'sheet', path: 'charts.sheet', title: 'Charts by month', changed: 1 },
  ];
  const kind = { canvas: 'x', state: 'here' };
  const kinds = [
    { ...kind, kind: 'deck', one: 'deck', many: 'decks' },
    { ...kind, kind: 'sheet', one: 'workbook', many: 'workbooks', state: 'stopped' },
  ];
  let there = true;
  await page.route('/api/home/files', (route) =>
    there
      ? route.fulfill({ json: { kinds, files, deleted: [] } })
      : route.fulfill({ body: '<p>A canvas</p>', contentType: 'text/html' }),
  );
  await page.route('/api/home/find?*', (route) =>
    route.fulfill({ json: { files: [], more: 0, unfinished: false, leftOut: 0, without: [] } }),
  );
  await page.goto('/home.html?menu=1');
  const options = page.getByRole('option');
  await expect(options).toHaveText([/^Charts we use/, /^Insert a chart/, /^Insert text/]);
  await expect(options.first()).toHaveAttribute('data-selected', 'true');
  await page.keyboard.type('chart');
  await expect(options).toHaveText([
    /^Insert a chart/,
    /^Charts we use/,
    /^Charts by month.*not open here/,
  ]);
  await expect(options.last()).toHaveAttribute('aria-disabled', 'true');
  await expect(options.first()).toHaveAttribute('data-selected', 'true');
  await page.keyboard.press('ArrowDown');
  await page.keyboard.press('Enter');
  await expect(page).toHaveURL(/bar&file=1/);

  // Without an answer it has its commands, and does not say that there is no such file.
  there = false;
  await page.goto('/home.html?menu=1');
  await expect(page.getByRole('combobox')).toBeFocused();
  await page.keyboard.type('zebra');
  const away = page.getByText('Files cannot be searched while the canvas does not answer.');
  await expect(page.getByText('No commands match.')).toBeVisible();
  await expect(away).toBeVisible();
  await expect(page.getByText('Nothing matches.')).toHaveCount(0);
  await page.keyboard.press('Control+a');
  await page.keyboard.type('chart');
  await expect(options).toHaveText([/^Insert a chart/]);
  await expect(away).toBeVisible();
  // It finds them again by itself.
  there = true;
  await expect(options).toHaveCount(3, { timeout: 8000 });
  await expect(away).toHaveCount(0);
});

test('the command menu offers something else only once no file is called that', async ({
  page,
}) => {
  let answer = () => {};
  const held = new Promise<void>((done) => (answer = done));
  const file = { kind: 'deck', path: 'costs.deck', title: 'Costs', changed: 1, can: [] };
  await page.route('/api/home/files', async (route) => {
    await held;
    const kinds = [{ canvas: 'x', state: 'here', kind: 'deck', one: 'deck', many: 'decks' }];
    await route.fulfill({
      json: { kinds, files: [{ ...file, href: '/home.html?bar&file=1' }], deleted: [] },
    });
  });
  await page.route('/api/home/find?*', (route) =>
    route.fulfill({ json: { files: [], more: 0, unfinished: false, leftOut: 0, without: [] } }),
  );
  await page.goto('/home.html?menu=1&ask');
  const options = page.getByRole('option');
  await expect(page.getByRole('combobox')).toBeFocused();
  await page.keyboard.type('costs');
  await expect(page.getByText('Searching…')).toBeVisible();
  await page.waitForTimeout(500);
  await expect(options).toHaveCount(0);
  answer();
  await expect(options).toHaveText([/^Costs/]);
  await page.keyboard.press('Control+a');
  await page.keyboard.type('zebra');
  await expect(options).toHaveText(['Ask AI: zebra']);
  // Enter that comes before it is known waits for the answer.
  await page.keyboard.type('s');
  await page.keyboard.press('Enter');
  await expect(page).toHaveTitle('Ask AI: zebras');
});

test.describe('a file of another program', () => {
  /** Holds files over the page, or lets them go there. */
  const drag = (page: Page, what: string, ...names: string[]) =>
    page.evaluate(
      ([what, names]) => {
        const dataTransfer = new DataTransfer();
        for (const name of names) dataTransfer.items.add(new File(['x'], name));
        document.body.dispatchEvent(
          new DragEvent(what, { dataTransfer, bubbles: true, cancelable: true }),
        );
      },
      [what, names] as const,
    );

  test('is dropped anywhere on the page, and opened', async ({ page }) => {
    await page.goto('/home.html?every&brings');
    await drag(page, 'dragenter', 'Costs.xlsx');
    await expect(page.getByText('Drop an Excel file to open it as a workbook')).toBeVisible();
    await drag(page, 'dragleave');
    await expect(page.getByText('Drop an Excel file')).toHaveCount(0);
    await drag(page, 'drop', 'Notes.pdf');
    await expect(page.getByRole('alert')).toHaveText(
      '“Notes.pdf” was not opened. This page opens an Excel file (.xlsx, .xlsm).',
    );
    await drag(page, 'drop', 'Bad.xlsx');
    await expect(page.getByText('Opening “Bad.xlsx”…')).toBeVisible();
    await expect(page.getByRole('alert')).toHaveText('“Bad.xlsx” is not an Excel file.');
    await drag(page, 'drop', 'A.xlsx', 'B.xlsx');
    await expect(page.getByRole('alert')).toHaveText(
      'Nothing was opened. Drop one file at a time.',
    );
    await drag(page, 'drop', 'Costs.XLSX');
    await expect(page).toHaveURL(/#brought=Costs\.XLSX$/);
  });

  test('is chosen from the form for a new one and from the command menu', async ({ page }) => {
    await page.goto('/home.html?every&brings');
    const costs = { name: 'Costs.xlsx', mimeType: '', buffer: Buffer.from('x') };
    await page.getByRole('button', { name: 'New file' }).click();
    let asks = page.waitForEvent('filechooser');
    await page.getByRole('button', { name: 'Open an Excel file' }).click();
    await (await asks).setFiles({ ...costs, name: 'Bad.xlsx' });
    await expect(page.getByRole('alert')).toHaveText('“Bad.xlsx” is not an Excel file.');
    await page.keyboard.press('Escape');
    // The keys go back to the button a moment later.
    await expect(page.getByRole('button', { name: 'New file' })).toBeFocused();
    await page.keyboard.press('Control+k');
    await expect(page.getByRole('combobox')).toBeFocused();
    await page.keyboard.type('import');
    await expect(page.getByRole('option', { name: 'Open an Excel file' })).toBeVisible();
    asks = page.waitForEvent('filechooser');
    await page.keyboard.press('Enter');
    await (await asks).setFiles(costs);
    await expect(page).toHaveURL(/#brought=Costs\.xlsx$/);
  });

  test('is left to the browser where no kind takes one', async ({ page }) => {
    await page.goto('/home.html?every');
    await page.getByRole('button', { name: 'New file' }).click();
    await expect(page.getByRole('button', { name: /^Start the/ })).toBeVisible();
    await expect(page.getByRole('button', { name: /^Open an/ })).toHaveCount(0);
  });
});
