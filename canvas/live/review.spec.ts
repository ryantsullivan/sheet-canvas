import { AxeBuilder } from '@axe-core/playwright';
import { expect, test as base, type Page } from '@playwright/test';
import { Engine } from './engine';
import { claudeMenu } from './menus';

const BOOK = 'bike-share.sheet';

const test = base.extend<{ engine: Engine }>({
  // eslint-disable-next-line no-empty-pattern
  engine: async ({}, run) => {
    const engine = await Engine.start(`examples/${BOOK}`);
    await run(engine);
    await engine.stop();
  },
});

interface Opened {
  canvas: string;
  version: string;
}

const show = async (page: Page, engine: Engine) => {
  const book = await engine.tool<Opened>('open_workbook', { path: BOOK });
  await page.goto(book.canvas);
  await page.getByRole('grid').waitFor();
  return book;
};
const goTo = async (page: Page, where: string) => {
  const box = page.getByRole('textbox', { name: 'Go to a cell, range or name' });
  await box.fill(where);
  await box.press('Enter');
  await expect(page.locator('.sc-sheet :focus')).toHaveCount(1);
};
const cell = (page: Page, name: string) => page.locator(`.sc-sheet [data-cell="${name}"]`);
const panel = (page: Page) => page.getByRole('complementary', { name: 'Suggestions and comments' });
/** What Claude reads in a cell of the inputs, without the open suggestions. */
const value = async (engine: Engine, at: string) =>
  (await engine.tool<{ cells: string[] }>('read_range', { path: BOOK, range: `Inputs!${at}` })).cells.join(); // prettier-ignore
const suggest = (engine: Engine, version: string, at: string, values: unknown, reason: string) =>
  engine.tool<{ suggestion: string; version: string }>('write_range', {
    path: BOOK,
    version,
    blocks: [{ at, values }],
    reason,
  });
const axe = async (page: Page) =>
  expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);

test('a suggestion shows what it does to the watched outputs, and is taken or left', async ({
  page,
  engine,
}) => {
  const { version } = await show(page, engine);
  const first = await suggest(engine, version, 'Inputs!B2', 2000, 'More stations');
  await suggest(engine, first.version, 'Inputs!B4', 9, 'A higher price');

  // It opens by itself, and nothing has changed yet.
  const more = panel(page).getByRole('article', { name: /More stations/ });
  await expect(more).toBeVisible();
  await expect(cell(page, 'B2')).toHaveText('400, input, the AI suggests a change here');
  expect(await value(engine, 'B2')).toContain('400');
  await expect(more.locator('del')).toHaveCount(1);
  await expect(more.locator('ins')).toContainText(/2,?000/);
  const outputs = more.getByRole('table', { name: 'What it does to the outputs' });
  await expect(outputs.getByRole('row')).not.toHaveCount(1);
  await axe(page);

  // The cell says so too, to a pointer and to a screen reader.
  await goTo(page, 'B2');
  await expect(page.locator('.sc-hover')).toContainText('The AI suggests for B2');
  await expect(more).toHaveAttribute('data-active', '');

  await more.getByRole('button', { name: /^Accept: / }).click();
  await expect.poll(() => value(engine, 'B2')).toContain('2000');
  await expect(panel(page).getByRole('article', { name: /^Suggestion/ })).toHaveCount(1);
  await page.keyboard.press('Control+Alt+Backspace');
  await expect(panel(page).getByRole('article', { name: /^Suggestion/ })).toHaveCount(0);
  const open = () => engine.tool<{ suggestions: unknown[] }>('list_suggestions', { path: BOOK });
  await expect.poll(async () => (await open()).suggestions.length).toBe(0);

  // Each was one step.
  await page.getByRole('button', { name: 'Undo' }).click();
  await expect(panel(page).getByRole('article', { name: /A higher price/ })).toBeVisible();
  await page.getByRole('button', { name: 'Undo' }).click();
  await expect.poll(() => value(engine, 'B2')).toContain('400');
  await expect(panel(page).getByRole('article', { name: /^Suggestion/ })).toHaveCount(2);
  await panel(page).getByRole('button', { name: 'Accept all' }).click();
  await expect.poll(() => value(engine, 'B2')).toContain('2000');
});

test('rows that AI would delete stay until the person accepts', async ({ page, engine }) => {
  const { version } = await show(page, engine);
  await engine.tool('edit_rows', {
    path: BOOK,
    version,
    sheet: 'Stations',
    action: 'delete',
    rows: 3,
    reason: 'Mill Lane closed',
  });
  const card = panel(page).getByRole('article', { name: /Mill Lane closed/ });
  await expect(card).toContainText('Deleting row 3 of Stations');
  await expect(card).toContainText('4 cells with content');
  await card.click();
  await expect(page.getByRole('grid', { name: 'Stations' })).toBeVisible();
  await expect(cell(page, 'A3')).toHaveText(/^Mill Lane.*the AI suggests a change here/);
  await axe(page);
  await card.getByRole('button', { name: 'Accept: Deleting row 3 of Stations' }).click();
  await expect(cell(page, 'A3')).not.toHaveText(/Mill Lane/);
  await expect(card).toHaveCount(0);
  await page.getByRole('button', { name: 'Undo', exact: true }).click();
  await expect(cell(page, 'A3')).toHaveText(/Mill Lane/);
  await expect(card).toBeVisible();
});

test('a suggestion that stops the calculation leaves the workbook as it was', async ({
  page,
  engine,
}) => {
  await page.addInitScript(() => {
    const make = WebAssembly.instantiate as (
      module: WebAssembly.Module,
      imports: WebAssembly.Imports,
    ) => Promise<WebAssembly.Instance>;
    WebAssembly.instantiate = (async (module: WebAssembly.Module, imports: WebAssembly.Imports) => {
      const real = (await make(module, imports)).exports as unknown as {
        memory: WebAssembly.Memory;
        call: (ptr: number, len: number) => bigint;
      };
      const call = (ptr: number, len: number) => {
        const asked = new TextDecoder().decode(new Uint8Array(real.memory.buffer, ptr, len));
        if (asked.includes('"impact"')) {
          const tried = window as unknown as { tried?: number };
          tried.tried = (tried.tried ?? 0) + 1;
          throw new Error('stopped');
        }
        return real.call(ptr, len);
      };
      return { exports: { ...real, call } };
    }) as unknown as typeof WebAssembly.instantiate;
  });
  const { version } = await show(page, engine);
  await goTo(page, 'E1');
  await page.keyboard.type('Mine');
  await page.keyboard.press('Enter');
  const one = panel(page).getByRole('article', { name: /Three rides a day/ });
  await expect(one).toContainText('The calculation stops with this suggestion.');
  await suggest(engine, version, 'Inputs!B2', 2000, 'More stations');
  await expect(panel(page).getByText('The calculation stops with this suggestion.')).toHaveCount(3);
  await expect(one.getByRole('button', { name: /^Accept: / })).toHaveAttribute('aria-disabled', 'true'); // prettier-ignore
  // They are not tried again at each change.
  const tried = () => page.evaluate(() => (window as unknown as { tried: number }).tried);
  const times = await tried();
  await goTo(page, 'E2');
  await page.keyboard.type('Also mine');
  await page.keyboard.press('Enter');
  await expect.poll(() => value(engine, 'E2')).toContain('Also mine');
  await page.waitForTimeout(1500);
  expect(await tried()).toBe(times);
  await page.getByRole('button', { name: 'Undo' }).click();
  // The workbook itself still calculates.
  await page.getByRole('tab', { name: 'Plan' }).click();
  await expect(page.getByText('cannot be calculated')).toHaveCount(0);
  await expect(cell(page, 'B8')).toHaveText(/\d/);
  await page.getByRole('tab', { name: 'Inputs' }).click();
  await one.getByRole('button', { name: /^Reject: / }).click();
  await expect(one).toHaveCount(0);
  // Nor is what the person did forgotten.
  await page.getByRole('button', { name: 'Undo' }).click();
  await page.getByRole('button', { name: 'Undo' }).click();
  await expect(cell(page, 'E1')).not.toContainText('Mine');
});

test('some cells of a suggestion are taken without the others', async ({ page, engine }) => {
  const { version } = await show(page, engine);
  await suggest(engine, version, 'Inputs!B2:B4', [[1500], [0.5], [9]], 'New assumptions');
  await panel(page)
    .getByRole('article', { name: /New assumptions/ })
    .waitFor();
  await goTo(page, 'B2:B3');
  await panel(page).getByRole('button', { name: 'Accept selected' }).click();
  await expect.poll(() => value(engine, 'B2')).toContain('1500');
  expect(await value(engine, 'B4')).toContain('3.5');
  await expect(panel(page).getByRole('article', { name: /New assumptions/ })).toContainText('Inputs!B4'); // prettier-ignore
});

test('a person asks about cells, AI answers, and the thread is resolved', async ({
  page,
  engine,
}) => {
  await show(page, engine);
  await goTo(page, 'B4');
  await page.keyboard.press('Control+Alt+k');
  await page.keyboard.type('Why ');
  // Other cells for the same words.
  await goTo(page, 'B2:B3');
  await page.keyboard.press('Control+Alt+k');
  const field = panel(page).getByRole('textbox', { name: 'Ask AI about Inputs!B2:B3' });
  await expect(field).toBeFocused();
  await axe(page);
  await page.keyboard.type('these numbers?');
  await page.keyboard.press('Control+Enter');
  const thread = panel(page).getByRole('article', { name: 'Comment on Inputs!B2:B3' });
  await expect(thread).toContainText(/The AI is not listening now|Waiting for the AI/);
  await expect(thread).toContainText('Why these numbers?');
  await expect(thread).toContainText('You');

  interface Feedback {
    requests: { thread: string }[];
  }
  const asked = await engine.tool<Feedback>('await_requests', { path: BOOK, timeout_sec: 20 });
  const id = asked.requests.at(-1)!.thread;
  await engine.tool('reply', { path: BOOK, thread: id, body: 'They feed Plan!D2, not B4.' });
  await expect(thread).toContainText('They feed Plan!D2, not B4.');
  await expect(thread.getByRole('button', { name: 'B4', exact: true })).toBeVisible();
  await expect(thread).not.toContainText(/The AI is not listening now|Waiting for the AI/);
  await thread.getByRole('button', { name: 'Plan!D2' }).click();
  await expect(page.getByRole('tab', { name: 'Plan' })).toHaveAttribute('aria-selected', 'true');

  await thread.getByRole('button', { name: 'Resolve' }).click();
  await expect(thread).toHaveCount(0);
  await panel(page).getByRole('button', { name: 'Show 1 resolved' }).click();
  // The row says which cell it was about, and how it began.
  await expect(panel(page).locator('.sc-resolved')).toHaveText('Inputs!B2:B3 Why these numbers?');
  await panel(page).getByRole('button', { name: 'Reopen' }).click();
  await expect(thread).toBeVisible();

  // The same with a right click, and with the keyboard on the cells.
  await thread.getByText('They feed').click({ button: 'right' });
  await page.waitForTimeout(300);
  // A menu lies beside the landmarks of the page.
  const beside = new AxeBuilder({ page }).disableRules('region');
  expect((await beside.analyze()).violations).toEqual([]);
  await page.getByRole('menuitem', { name: 'Resolve' }).click();
  await expect(thread.getByRole('button', { name: 'Reopen' })).toBeVisible();
  await goTo(page, 'B2');
  await page.keyboard.press('Shift+F10');
  await page.getByRole('menuitem', { name: /^Ask AI about this/ }).click();
  await expect(panel(page).getByRole('textbox', { name: /^Ask AI about Plan!B2/ })).toBeFocused();
});

test('a value that is being typed counts before a suggestion is accepted', async ({
  page,
  engine,
}) => {
  const { version } = await show(page, engine);
  await suggest(engine, version, 'Inputs!B2', 2000, 'More stations');
  const more = panel(page).getByRole('article', { name: /More stations/ });
  await expect(more.getByRole('button', { name: /^Accept: / })).not.toHaveAttribute('aria-disabled', 'true'); // prettier-ignore
  await goTo(page, 'B2');
  await page.keyboard.type('500');
  await more.getByRole('button', { name: /^Accept: / }).click();
  await expect.poll(() => value(engine, 'B2')).toContain('500');
  await expect(more).toBeVisible();

  // Also when the suggestion could still be taken: its numbers were those from before.
  const { version: later } = await engine.tool<Opened>('open_workbook', { path: BOOK });
  await suggest(engine, later, 'Inputs!B3', 80, 'Fewer new bikes');
  const fewer = panel(page).getByRole('article', { name: /Fewer new bikes/ });
  const accept = fewer.getByRole('button', { name: /^Accept: / });
  await expect(accept).not.toHaveAttribute('aria-disabled', 'true');
  await goTo(page, 'B5');
  await page.keyboard.type('5');
  await accept.click();
  await expect(page.getByText('What you typed counts now.')).toBeVisible();
  expect(await value(engine, 'B3')).toContain('150');
  await expect(accept).not.toHaveAttribute('aria-disabled', 'true');
  await accept.click();
  await expect.poll(() => value(engine, 'B3')).toContain('80');
});

test('the person chooses how AI’s changes arrive', async ({ page, engine }) => {
  await show(page, engine);
  // The workbook comes with a suggestion, which opened the panel.
  await claudeMenu(page).click();
  await page.getByRole('menuitemradio', { name: /^Always suggest/ }).click();
  const mode = async () =>
    (await engine.tool<{ mode: string }>('list_suggestions', { path: BOOK })).mode;
  await expect.poll(mode).toBe('suggest');
  // Escape in the panel goes back to the sheet.
  await panel(page).focus();
  await page.keyboard.press('Escape');
  await expect(panel(page)).toHaveCount(0);
  await expect(page.locator('.sc-sheet :focus')).toHaveCount(1);
});

test('an empty comment that was left does not come back over what is typed', async ({
  page,
  engine,
}) => {
  const { version } = await show(page, engine);
  await goTo(page, 'B2');
  await page.keyboard.press('Control+Alt+k');
  await page.getByRole('button', { name: 'What if' }).click();
  await page.getByRole('button', { name: 'What if', exact: true }).click();
  await goTo(page, 'E1');
  await page.keyboard.type('Half');
  await suggest(engine, version, 'Inputs!B4', 9, 'A higher price');
  // It counts at the button, and nothing opens over someone who types.
  await expect(page.getByRole('button', { name: /^Review 2\b/ })).toBeVisible();
  await expect(panel(page)).toBeHidden();
  await page.keyboard.type(' a word');
  await page.keyboard.press('Enter');
  await expect.poll(() => value(engine, 'E1')).toContain('Half a word');
});

test('a comment that is being written outlasts another panel', async ({ page, engine }) => {
  const { version } = await show(page, engine);
  await goTo(page, 'B2');
  await page.keyboard.press('Control+Alt+m');
  await page.keyboard.type('Half a thought');
  await page.getByRole('button', { name: 'What if' }).click();
  await expect(panel(page)).toBeHidden();
  // A new suggestion does not take the place of what the person has open.
  await suggest(engine, version, 'Inputs!B4', 9, 'A higher price');
  await expect(page.getByRole('button', { name: /^Review 2\b/ })).toBeVisible();
  await expect(panel(page)).toBeHidden();
  await page.getByRole('button', { name: /^Review/ }).click();
  await expect(panel(page).getByRole('textbox', { name: 'Comment on Inputs!B2' })).toHaveValue('Half a thought'); // prettier-ignore
  await expect(page.getByRole('complementary', { name: 'What if' })).toHaveCount(0);
  // Nor is it lost when the panel is closed. It can be posted while the engine is away.
  await page.getByRole('button', { name: /^Review/ }).click();
  await expect(panel(page)).toBeHidden();
  await page.getByRole('button', { name: /^Review/ }).click();
  await engine.stop();
  await expect(page.getByText('Offline')).toBeVisible();
  const field = panel(page).getByRole('textbox', { name: 'Comment on Inputs!B2' });
  await field.press('Control+Enter');
  const thread = panel(page).getByRole('article', { name: 'Comment on Inputs!B2' });
  await expect(thread).toContainText('Half a thought');
});

test('on a Mac, Option and a letter key can start a word in a cell', async ({ page, engine }) => {
  await page.addInitScript(() =>
    Object.defineProperty(navigator, 'platform', { get: () => 'MacIntel' }),
  );
  await show(page, engine);
  await goTo(page, 'B2');
  const press = (key: string) =>
    page.evaluate(
      (key) =>
        document.activeElement!.dispatchEvent(
          new KeyboardEvent('keydown', {
            key,
            code: 'KeyA',
            altKey: true,
            bubbles: true,
            cancelable: true,
          }),
        ),
      key,
    );
  const question = panel(page).getByRole('textbox', { name: 'Ask AI about Inputs!B2' });
  await press('ą');
  await page.waitForTimeout(100);
  await expect(question).toHaveCount(0);
  await press('å');
  await expect(question).toHaveCount(1);
});

test('a workbook gets its new title while a cell holds what it cannot take', async ({
  page,
  engine,
}) => {
  await show(page, engine);
  await goTo(page, 'B2');
  await page.keyboard.type('=SUM(');
  const title = page.getByRole('textbox', { name: 'Workbook title' });
  await title.fill('Bikes for everyone');
  await title.press('Enter');
  await expect(page.getByRole('heading', { level: 1 })).toHaveText('Bikes for everyone');
  await expect(title).toHaveValue('Bikes for everyone');
  await expect(page.locator('.sc-sheet :focus')).toHaveValue('=SUM(');
  await page.keyboard.press('Escape');

  // The formula bar has the keyboard again when it was typed there.
  const bar = page.getByRole('group', { name: 'Formula bar' }).getByRole('textbox').last();
  await bar.fill('=SUM(');
  await title.fill('Bikes for all');
  await title.press('Enter');
  await expect(page.getByRole('heading', { level: 1 })).toHaveText('Bikes for all');
  await expect(bar).toBeFocused();
  await page.keyboard.type('1');
  await expect(bar).toHaveValue('=SUM(1');
});

test('the mark of a comment leads to it', async ({ page, engine }) => {
  await show(page, engine);
  await goTo(page, 'B2');
  await page.keyboard.press('Alt+m');
  await page.keyboard.type('Is this still right?');
  await page.keyboard.press('Control+Enter');
  await expect(panel(page).getByText('Is this still right?')).toBeVisible();
  await panel(page).getByRole('button', { name: 'Close suggestions and comments' }).click();
  await goTo(page, 'B4');
  await goTo(page, 'B2');
  await expect(page.locator('.sc-hover')).toContainText('Is this still right?');
  await page.getByRole('button', { name: 'Open the comment' }).click();
  const thread = panel(page).getByRole('article').filter({ hasText: 'Is this still right?' });
  await expect(thread).toBeFocused();
  await expect(thread).toHaveAttribute('data-active');
  await expect(page.locator('.sc-hover')).toHaveCount(0);
});
