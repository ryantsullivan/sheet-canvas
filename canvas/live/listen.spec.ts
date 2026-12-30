// The hook that wakes Claude, run as Claude Code runs it, beside a real engine and page.
import { readdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { expect, test as base, type Page } from '@playwright/test';
import { Engine, hook } from './engine';

const BOOK = 'bike-share.sheet';

const test = base.extend<{ engine: Engine }>({
  // eslint-disable-next-line no-empty-pattern
  engine: async ({}, run) => {
    const engine = await Engine.start(`examples/${BOOK}`);
    await run(engine);
    await engine.stop();
  },
});

const listen = (engine: Engine) => hook(engine, 'listen');

const ask = async (page: Page, text: string) => {
  const box = page.getByRole('textbox', { name: 'Go to a cell, range or name' });
  await box.fill('B2');
  await box.press('Enter');
  await expect(page.locator('.sc-sheet :focus')).toHaveCount(1);
  await page.keyboard.press('Control+Alt+k');
  await page.getByRole('textbox', { name: /^Ask AI about/ }).fill(text);
  await page.keyboard.press('Control+Enter');
};

test('a question on the page wakes AI once, and one from a pull does not', async ({
  page,
  engine,
}) => {
  const { canvas } = await engine.tool<{ canvas: string }>('open_workbook', { path: BOOK });
  // It waits for as long as the engine runs, whether or not a page is open.
  const first = listen(engine);
  await page.waitForTimeout(3000);
  await page.goto(canvas);
  await page.getByRole('grid').waitFor();
  await ask(page, 'Why this many stations?');
  const woken = await first;
  expect(woken.code).toBe(2);
  expect(woken.text).toMatch(
    /a request for you in the canvas: thread `[^`]+` of `bike-share.sheet`/,
  );
  expect(woken.text).not.toContain('stations');

  // The same question does not wake Claude again.
  const second = listen(engine);
  let over = false;
  void second.then(() => (over = true));
  await page.waitForTimeout(2000);
  expect(over).toBe(false);

  // One that arrives with a file, as from a pull, may be anyone's words.
  const comments = join(engine.root, BOOK, 'comments');
  const read = (name: string) => readFileSync(join(comments, name), 'utf8');
  const saved = () => readdirSync(comments).find((name) => read(name).includes('Why this many'));
  await expect.poll(saved).toBeTruthy();
  const pulled = read(saved()!).replace('Why this many', 'Who picked these');
  writeFileSync(join(comments, 't-pulled.json'), pulled);
  await expect(page.getByText('Who picked these stations?')).toBeVisible();
  await page.waitForTimeout(2500);
  expect(over).toBe(false);

  // Another one from the page does.
  await ask(page, 'And these?');
  expect((await second).code).toBe(2);
  interface Feedback {
    requests: { askedHere?: boolean; readBefore?: boolean }[];
  }
  const { requests } = await engine.tool<Feedback>('get_feedback', { path: BOOK });
  const here = JSON.stringify(requests.filter((request) => request.askedHere));
  expect(here).toContain('And these?');
  expect(JSON.stringify(requests)).toContain('Who picked these');
  expect(here).not.toContain('Who picked these');
  // What Claude was given earlier says so, since the person may have stopped it.
  expect(requests.some((request) => request.readBefore)).toBe(false);
  const again = await engine.tool<Feedback>('get_feedback', { path: BOOK });
  expect(again.requests.every((request) => request.readBefore)).toBe(true);
  // So the next prompt tells only of those that this page did not ask.
  await page.waitForTimeout(1500);
  const told = (await hook(engine, 'prompt-submit')).text;
  const others = requests.filter((request) => !request.askedHere).length;
  expect(told).toMatch(new RegExp(`"${others} requests? from the canvas wait`));
});

test('a question says whether AI listens, and when it was read', async ({ page, engine }) => {
  const { canvas } = await engine.tool<{ canvas: string }>('open_workbook', { path: BOOK });
  await page.goto(canvas);
  await page.getByRole('grid').waitFor();
  await ask(page, 'Is anyone there?');
  const thread = page.getByRole('article', { name: 'Comment on Inputs!B2' });
  await expect(thread).toContainText('The AI is not listening now. Your question is kept until it');
  const woken = listen(engine);
  expect((await woken).code).toBe(2);
  await engine.tool('get_feedback', { path: BOOK });
  await expect(thread).toContainText('The AI has seen this.');
  // One that waits for a question says so before there is one.
  void listen(engine);
  await page.waitForTimeout(3000);
  await ask(page, 'And now?');
  await expect(
    page.getByRole('article', { name: 'Comment on Inputs!B2' }).filter({ hasText: 'And now?' }),
  ).toContainText('Waiting for the AI.');
});
