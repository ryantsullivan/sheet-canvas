// The built home page, as the engine serves it: its own files, its content security policy and the
// engine's answers, made up here.
import { readFileSync } from 'node:fs';
import { expect, test, type Page, type Route } from '@playwright/test';
import AxeBuilder from '@axe-core/playwright';
import type { Ask } from '../src/patterns/AskClaude';
import type { Found } from '../src/patterns/finder';
import type { ListedFile, ListedKind, Listing } from '../src/patterns/listed';

const HERE = 'http://hub.example';
const built = (name: string) =>
  readFileSync(new URL(`../engine/crates/canvas-engine/home/${name}`, import.meta.url));
const CSP = readFileSync(
  new URL('../engine/crates/canvas-engine/src/http.rs', import.meta.url),
  'utf8',
).match(/pub const CSP: &str = "([^"]+)"/)![1]!;
const MIME: Record<string, string> = {
  html: 'text/html',
  js: 'text/javascript',
  css: 'text/css',
  svg: 'image/svg+xml',
  woff2: 'font/woff2',
};
const HOUR = 3_600_000;

const KINDS: ListedKind[] = [
  ['deck', 'deck', 'decks', 'deck-canvas'],
  ['sheet', 'workbook', 'workbooks', 'sheet-canvas'],
].map(([kind, one, many, canvas]) => ({
  kind: kind!,
  one: one!,
  many: many!,
  canvas: canvas!,
  state: 'here',
  canBegin: true,
}));
const file = (kind: string, path: string, title: string): ListedFile => ({
  kind,
  path,
  title,
  size: '3 parts',
  changed: Date.now() - HOUR,
  href: `/k/${kind}/?open=${path}`,
  can: ['rename', 'copy', 'delete'],
});

const NOTHING: Found = { files: [], more: 0, unfinished: false, leftOut: 0, without: [] };
const COSTS: Found = {
  ...NOTHING,
  files: [
    {
      kind: 'deck',
      path: 'plan.deck',
      title: 'The plan',
      more: 4,
      places: [
        {
          words: 'slide 4',
          parts: ['What each ', 'claim', ' costs us'],
          href: '/k/deck/?a=1&at=s4',
        },
        { words: '', parts: ['', 'Claims', ' first'], href: '/k/deck/?a=1' },
      ],
    },
  ],
};

async function expectAccessible(page: Page) {
  const { violations } = await new AxeBuilder({ page }).analyze();
  expect(violations.map((v) => `${v.id}: ${v.nodes[0]?.html}`)).toEqual([]);
}

/** An engine that answers for the page. */
async function engine(page: Page, listing: Partial<Listing> = {}) {
  const now: Listing = {
    kinds: KINDS,
    files: [file('deck', 'plan.deck', 'The plan'), file('sheet', 'costs.sheet', 'Unit costs')],
    deleted: [],
    ...listing,
  };
  const it = {
    now,
    stopped: false,
    asked: [] as string[],
    unchanged: 0,
    refuses: '',
    /** The file that there is no room for. */
    full: '',
    /** The copy that is gone by the time the AI is asked. */
    gone: '',
    wrong: [''],
    sought: [] as string[],
    found: NOTHING as Found | null,
  };
  it.wrong = [];
  page.on('console', (m) => m.type() === 'error' && it.wrong.push(m.text()));
  page.on('pageerror', (e) => it.wrong.push(e.message));
  const gone = new Map<string, ListedFile>();
  const answer = (route: Route) => {
    const url = new URL(route.request().url());
    if (it.stopped) return route.abort('connectionrefused');
    if (url.pathname.startsWith('/k/home/')) {
      const name = url.pathname.slice('/k/home/'.length) || 'index.html';
      const contentType = MIME[name.split('.').at(-1)!]!;
      const headers = { 'content-security-policy': CSP };
      return route.fulfill({ body: built(name), contentType, headers });
    }
    if (url.pathname === '/api/home/find') {
      it.sought.push(url.search);
      return it.found ? route.fulfill({ json: it.found }) : route.fulfill({ status: 500 });
    }
    if (url.pathname === '/api/home/files') {
      const body = JSON.stringify(now);
      const etag = `"${Buffer.from(body).toString('base64').length}-${body.length}-${it.asked.length}"`;
      if (route.request().headers()['if-none-match'] === etag) {
        it.unchanged++;
        return route.fulfill({ status: 304 });
      }
      return route.fulfill({ body, contentType: 'application/json', headers: { etag } });
    }
    if (route.request().method() !== 'POST')
      return route.fulfill({ body: 'A canvas', contentType: 'text/html' });
    if (url.pathname === '/api/home/context') {
      it.asked.push(`${url.pathname}${url.search}`);
      const name = url.searchParams.get('name')!;
      if (it.full === name)
        return route.fulfill({
          status: 409,
          body: `“${name}” was not stored: the disk is full.`,
          contentType: 'text/plain',
        });
      const folder = '.canvas-engine/context/new';
      return route.fulfill({ json: { path: `${folder}/${name}`, folder } });
    }
    const body = route.request().postDataJSON() as Record<string, string>;
    it.asked.push(`${url.pathname} ${JSON.stringify(body)}`);
    if (it.refuses)
      return route.fulfill({ status: 409, body: it.refuses, contentType: 'text/plain' });
    const [, , kind, , act] = url.pathname.split('/');
    const at = now.files.findIndex((f) => f.kind === kind && f.path === body.path);
    let json: object = {};
    if (url.pathname === '/api/home/restore') {
      const back = gone.get(body.id!)!;
      now.files.unshift(back);
      json = { kind: back.kind, path: back.path };
    } else if (act === 'bring') {
      const notes = ['Two pictures did not come along.'];
      json = { path: 'costs.sheet', href: `/k/${kind}/?open=costs`, notes };
    } else if (act === 'begin') json = { path: 'new', href: `/k/${kind}/?open=new` };
    else if (act === 'rename') now.files[at]!.title = body.title!;
    else if (act === 'copy') {
      const copy = { ...now.files[at]!, path: `2-${body.path}`, title: 'A copy' };
      now.files.unshift(copy);
      json = { path: copy.path };
    } else if (act === 'delete') {
      gone.set('gone-1', now.files.splice(at, 1)[0]!);
      json = { id: 'gone-1' };
    } else if (url.pathname === '/api/home/ask') {
      if (it.gone)
        return route.fulfill({
          status: 410,
          json: {
            why: `It was not sent: “${it.gone}” is not there any more.`,
            gone: [`.canvas-engine/context/new/${it.gone}`],
          },
        });
      now.asks = [{ ...(route.request().postDataJSON() as Ask), id: 'a-1', state: 'waiting' }];
      json = { id: 'a-1' };
    } else if (url.pathname === '/api/home/ask/drop') {
      json = { given: now.asks?.pop()?.state !== 'waiting' };
    }
    return route.fulfill({ json });
  };
  await page.route(`${HERE}/**`, answer);
  await page.goto(`${HERE}/k/home/`);
  return it;
}
const open = (page: Page, name: RegExp) => page.getByRole('link', { name });

test('it lists every kind, and does what is asked in the canvas of each', async ({ page }) => {
  const it = await engine(page);
  await expect(open(page, /^The plan, Deck, 3 parts, changed 1 h ago/)).toBeVisible();
  await expect(open(page, /^Unit costs, Workbook/)).toHaveAttribute(
    'href',
    '/k/sheet/?open=costs.sheet',
  );
  await open(page, /^Unit costs/).focus();
  await page.keyboard.press('F2');
  await page.keyboard.type('Costs');
  await page.keyboard.press('Enter');
  await expect(open(page, /^Costs, Workbook/)).toBeFocused();
  await open(page, /^Costs/).click({ button: 'right' });
  await page.getByRole('menuitem', { name: 'Duplicate' }).click();
  await expect(open(page, /^A copy, Workbook/)).toBeFocused();
  await page.keyboard.press('Delete');
  await expect(open(page, /^A copy/)).toHaveCount(0);
  await page.keyboard.press('Control+z');
  await expect(open(page, /^A copy/)).toBeFocused();
  expect(it.asked).toEqual([
    '/api/sheet/home/rename {"path":"costs.sheet","title":"Costs"}',
    '/api/sheet/home/copy {"path":"costs.sheet"}',
    '/api/sheet/home/delete {"path":"2-costs.sheet"}',
    '/api/home/restore {"id":"gone-1"}',
  ]);
  await page.getByRole('button', { name: 'New file' }).click();
  await page.keyboard.type('Budget');
  await page.getByText('Workbook', { exact: true }).click();
  await page.keyboard.press('Enter');
  await expect(page).toHaveURL(`${HERE}/k/sheet/?open=new`);
  expect(it.asked.at(-1)).toBe('/api/sheet/home/begin {"title":"Budget"}');
  // The page of the new file is told that it is new.
  expect(await page.evaluate(() => sessionStorage.getItem('dc-just-made'))).toBe('sheet:new');
  // Nothing it loads or draws goes against the policy.
  expect(it.wrong).toEqual([]);
});

test('an Excel file is sent to its canvas, whose page gets what did not come along', async ({
  page,
}) => {
  const brings = { one: 'an Excel file', endings: ['.xlsx'] };
  const it = await engine(page, { kinds: [KINDS[0]!, { ...KINDS[1]!, brings }] });
  await page.getByRole('button', { name: 'New file' }).click();
  const asks = page.waitForEvent('filechooser');
  await page.getByRole('button', { name: 'Open an Excel file' }).click();
  await (await asks).setFiles({ name: 'Q3 & Q4.xlsx', mimeType: '', buffer: Buffer.from('{}') });
  await expect(page).toHaveURL(`${HERE}/k/sheet/?open=costs`);
  expect(it.asked).toEqual(['/api/sheet/home/bring {}']);
  const kept = await page.evaluate(() => sessionStorage.getItem('dc-brought:sheet:costs.sheet'));
  expect(kept).toBe('["Two pictures did not come along."]');
  expect(it.wrong).toEqual([]);
});

test('a file starts from what the AI is given, and goes on after a failure halfway', async ({
  page,
}) => {
  const it = await engine(page);
  await page.getByRole('button', { name: 'New file' }).click();
  await page.keyboard.type('Budget');
  const give = (name: string) => ({ name, mimeType: '', buffer: Buffer.from('words') });
  await page
    .locator('.dc-give input')
    .first()
    .setInputFiles([give('a.txt'), give('b.txt')]);
  it.full = 'b.txt';
  await page.getByRole('button', { name: 'Start the deck and ask the AI' }).click();
  await expect(page.getByRole('alert')).toHaveText(
    '“Budget” was made, but the AI was not asked. “b.txt” was not stored: the disk is full. Try again to go on with the same deck.',
  );
  await expect(page.getByRole('button', { name: 'Open the deck without the AI' })).toBeVisible();
  it.full = '';
  await page.getByRole('button', { name: 'Start the deck and ask the AI' }).click();
  await expect(page).toHaveURL(`${HERE}/k/deck/?open=new`);
  // The file is made once, and what was stored is not sent again.
  const at = '/api/home/context?name=';
  expect(it.asked).toEqual([
    '/api/deck/home/begin {"title":"Budget"}',
    `${at}a.txt&of=new&keep=false`,
    `${at}b.txt&folder=.canvas-engine%2Fcontext%2Fnew&keep=false`,
    `${at}b.txt&folder=.canvas-engine%2Fcontext%2Fnew&keep=false`,
    '/api/home/ask {"text":"Write a first version from these files.","file":{"kind":"deck","path":"new","title":"Budget"},"begins":true,"files":[".canvas-engine/context/new/a.txt",".canvas-engine/context/new/b.txt"]}',
  ]);
  const kept = await page.evaluate(() => sessionStorage.getItem('dc-first-versions'));
  expect(kept).toBe('[{"id":"a-1","kind":"deck","path":"new"}]');
});

test('after a failure halfway, it stores again what is gone and opens what was made', async ({
  page,
}) => {
  const it = await engine(page);
  await page.getByRole('button', { name: 'New file' }).click();
  await page.keyboard.type('Budget');
  const file = { name: 'a.txt', mimeType: '', buffer: Buffer.from('words') };
  await page
    .locator('.dc-give input')
    .first()
    .setInputFiles([file, { ...file, name: 'b.txt' }]);
  it.gone = 'a.txt';
  const start = page.getByRole('button', { name: /^Start the deck/ });
  const times = (name = 'a.txt') =>
    it.asked.filter((one) => one.startsWith(`/api/home/context?name=${name}`)).length;
  await start.click();
  await expect(page.getByRole('alert')).toContainText('“a.txt” is not there any more.');
  expect(times()).toBe(1);
  await start.click();
  await expect.poll(() => times()).toBe(2);
  // The one that is there is not stored twice.
  expect(times('b.txt')).toBe(1);
  await expect(page.getByRole('alert')).toContainText('“a.txt” is not there any more.');
  await page.getByRole('button', { name: 'Take out a.txt' }).click();
  await page.getByRole('button', { name: 'Take out b.txt' }).click();
  await expect(start).toHaveText('Start the deck');
  await start.click();
  await expect(page).toHaveURL(`${HERE}/k/deck/?open=new`);
  expect(it.asked.filter((one) => one.includes('/begin'))).toHaveLength(1);
});

test('a first version that is taken back keeps its files', async ({ page }) => {
  const it = await engine(page);
  it.now.asks = [
    {
      id: 'a-0',
      text: 'Ten slides',
      begins: true,
      files: ['notes/a.md', 'b.pdf'],
      file: { kind: 'deck', path: 'plan.deck', title: 'The plan' },
      state: 'waiting',
    },
  ];
  it.asked.push('changed');
  await page.reload();
  await page.getByRole('button', { name: 'Take back' }).click();
  const field = page.getByRole('textbox', { name: 'Question for the AI' });
  await expect(field).toHaveValue('Ten slides');
  await expect(page.getByText('From a.md, b.pdf')).toBeVisible();
  await field.fill('Nine slides');
  await field.press('Control+Enter');
  await expect(field).toHaveCount(0);
  const sent = it.asked.findLast((one) => one.startsWith('/api/home/ask {'));
  expect(JSON.parse(sent!.slice(sent!.indexOf('{')))).toEqual({
    text: 'Nine slides',
    begins: true,
    files: ['notes/a.md', 'b.pdf'],
    file: { kind: 'deck', path: 'plan.deck', title: 'The plan' },
  });
  await page.getByRole('button', { name: 'Take back' }).click();
  await page.getByRole('button', { name: 'Leave these files out' }).click();
  await expect(page.getByText('From a.md, b.pdf')).toHaveCount(0);
  // Another request about that file is no longer for a first version of it.
  await field.fill('');
  await field.fill('Check the spelling');
  await field.press('Control+Enter');
  await expect(field).toHaveCount(0);
  const last = it.asked.findLast((one) => one.startsWith('/api/home/ask {'));
  expect(last).toContain('Check the spelling');
  expect(last).not.toContain('begins');
});

test('it says why something was refused, in the words of the engine', async ({ page }) => {
  const it = await engine(page);
  it.refuses = 'It was not deleted: a tab has it open. Close it there first.';
  await open(page, /^The plan/).focus();
  await page.keyboard.press('Delete');
  await expect(page.getByRole('alert')).toHaveText(
    '“The plan” was not deleted: a tab has it open. Close it there first.',
  );
  await expect(open(page, /^The plan/)).toBeVisible();
});

/** The next look at the files waits for the answer to the last one, which can take longer than one turn of the clock. */
const stoppedIsSaid = (page: Page) =>
  expect
    .poll(async () => {
      await page.clock.runFor(1000);
      return page.getByText('Your files are safe.').count();
    })
    .toBeGreaterThan(0);

test('it says that the engine has stopped, and comes back by itself', async ({ page }) => {
  await page.clock.install();
  const it = await engine(page);
  await expect(open(page, /^The plan/)).toBeVisible();
  await page.clock.runFor(6000);
  await expect.poll(() => it.unchanged).toBeGreaterThan(0);
  it.stopped = true;
  await stoppedIsSaid(page);
  await expect(page.getByRole('alert')).toContainText('Your files are safe.');
  await expect(open(page, /^The plan/)).toBeVisible();
  await open(page, /^The plan/).focus();
  await page.keyboard.press('Delete');
  await expect(page.getByText('“The plan” was not deleted: the canvas has stopped.')).toBeVisible();
  // No press leads to the browser's error page.
  await page.keyboard.press('Control+k');
  await expect(page.getByRole('combobox')).toBeFocused();
  await page.keyboard.type('the plan');
  await page.getByRole('option', { name: /^The plan/ }).click();
  await expect(page.getByRole('combobox')).toBeHidden();
  await expect(page).toHaveURL(/home/);
  await open(page, /^The plan/).click();
  await expect(page.getByRole('alert').filter({ hasText: 'Your files are safe.' })).toHaveCount(2);
  await expect(page).toHaveURL(`${HERE}/k/home/`);
  // Whatever failed because of it is not said any longer than it is so.
  await page.getByRole('button', { name: 'New file' }).click();
  await page.keyboard.type('Budget');
  await page.keyboard.press('Enter');
  await expect(page.getByText('No deck was made: the canvas has stopped.')).toBeVisible();
  it.stopped = false;
  it.now.files.push(file('deck', 'new.deck', 'Made meanwhile'));
  it.asked.push('changed');
  await page.clock.runFor(6000);
  await expect(open(page, /^Made meanwhile/)).toBeVisible();
  await expect(page.getByText('Your files are safe.')).toHaveCount(0);
  await expect(page.getByText('the canvas has stopped')).toHaveCount(0);
});

test('a refusal is said also when the engine has just come back', async ({ page }) => {
  await page.clock.install();
  const it = await engine(page);
  await expect(open(page, /^The plan/)).toBeVisible();
  it.stopped = true;
  await stoppedIsSaid(page);
  await expect(page.getByRole('alert')).toBeVisible();
  it.stopped = false;
  it.refuses = 'It was not deleted: a tab has it open.';
  await open(page, /^The plan/).focus();
  await page.keyboard.press('Delete');
  await expect(page.getByText('Your files are safe.')).toHaveCount(0);
  await expect(page.getByRole('alert')).toHaveText(
    '“The plan” was not deleted: a tab has it open.',
  );
});

test('a proxy that answers for a stopped engine is not the engine', async ({ page }) => {
  await page.clock.install();
  await engine(page);
  await expect(open(page, /^The plan/)).toBeVisible();
  await page.route(`${HERE}/api/**`, (route) =>
    route.fulfill({ status: 502, body: 'Bad gateway' }),
  );
  await page.clock.runFor(6000);
  await expect(page.getByRole('alert')).toBeVisible();
  await open(page, /^The plan/).click();
  await expect(page.getByRole('alert')).toHaveCount(2);
  await expect(page).toHaveURL(`${HERE}/k/home/`);
});

test('a file opens at once when the engine is back before the page knew', async ({ page }) => {
  await page.clock.install();
  const it = await engine(page);
  await expect(open(page, /^The plan/)).toBeVisible();
  it.stopped = true;
  await stoppedIsSaid(page);
  await expect(page.getByRole('alert')).toContainText('Your files are safe.');
  it.stopped = false;
  await open(page, /^The plan/).click();
  await expect(page).toHaveURL(/open=plan.deck/);
});

test('one plugin alone shows its files, and one quiet line for the rest', async ({ page }) => {
  const it = await engine(page, {
    kinds: [KINDS[0]!, { ...KINDS[1]!, state: 'stopped', canBegin: false }],
    files: [
      file('deck', 'plan.deck', 'The plan'),
      { kind: 'sheet', path: 'costs.sheet', title: 'costs', changed: 0 },
      { kind: 'sheet', path: 'sales.sheet', title: 'sales', changed: 0 },
    ],
  });
  await expect(page.locator('.dc-home-files > li')).toHaveCount(1);
  await expect(page.getByRole('textbox', { name: 'Title of a new deck' })).toBeVisible();
  await expect(page.getByRole('group', { name: 'Kind of file' })).toHaveCount(0);
  await page.getByRole('button', { name: 'Workbooks that need sheet-canvas (2)' }).click();
  // One that cannot be opened here says what to do.
  await page.getByText('costs.sheet').click();
  await expect(page.getByText('“costs” cannot be opened from here yet. Ask the AI')).toBeVisible();
  await page.getByText('sales.sheet').click({ button: 'right' });
  await expect(page.getByRole('menuitem', { name: 'Ask AI to open' })).toBeVisible();
  await page.keyboard.press('Escape');
  expect(it.wrong).toEqual([]);
});

test('what is written inside files is found, and opens at its place', async ({ page }) => {
  const it = await engine(page);
  const search = page.getByRole('searchbox', { name: 'Search files' });
  const inside = page.getByRole('region', { name: 'Inside files' });
  it.found = { ...COSTS, unfinished: true };
  await search.fill('claim');
  await expect(inside.locator('li li a')).toHaveText([
    'Slide 4What each claim costs us',
    'Claims first',
  ]);
  await expect(inside.locator('mark')).toHaveText(['claim', 'Claims']);
  // The title and the path stand on one line.
  const feet = await inside.locator('h3').evaluate((h) =>
    [
      h.querySelector('.dc-file-open > span, :scope > span')!,
      h.querySelector('.dc-file-path')!,
    ].map((el) => {
      const mark = document.createElement('i');
      mark.style.cssText = 'display:inline-block';
      el.append(mark);
      const { bottom } = mark.getBoundingClientRect();
      mark.remove();
      return bottom;
    }),
  );
  expect(Math.abs(feet[0]! - feet[1]!)).toBeLessThan(0.6);
  // So does the icon, by its middle.
  const middles = await inside.locator('h3').evaluate((h) =>
    [h.querySelector('svg')!, h.querySelector('.dc-file-open > span, :scope > span')!].map((el) => {
      const { top, height } = el.getBoundingClientRect();
      return top + height / 2;
    }),
  );
  expect(Math.abs(middles[0]! - middles[1]!)).toBeLessThan(1);
  await expect(inside.getByText('4 more places in this deck')).toBeVisible();
  // No file has it in its title, and the page does not say that nothing was found.
  await expect(page.getByText('No files match.')).toBeHidden();
  // What was still being read is asked for again.
  await expect.poll(() => it.sought.length).toBeGreaterThan(1);
  it.found = { ...COSTS, more: 1, leftOut: 2, without: ['sheet'] };
  await expect(inside.getByRole('status')).toHaveText(
    '1 more file has these words. Type another word to narrow it down. Workbooks were not searched inside, as their canvas is not running or needs an update. 2 files were not searched to the end, as there is very much text.',
  );
  const asked = it.sought.length;
  await page.waitForTimeout(600);
  expect(it.sought.length).toBe(asked);
  await expectAccessible(page);

  await page.getByRole('button', { name: 'Decks' }).click();
  await expect.poll(() => it.sought.at(-1)).toBe('?q=claim&kind=deck');
  await inside.locator('li li a').first().click();
  await expect(page).toHaveURL(`${HERE}/k/deck/?a=1&at=s4&words=claim`);
  await page.goBack();
  await expect(search).toHaveValue('claim');
  await expect(inside.locator('li li a')).toHaveCount(2);

  it.found = NOTHING;
  await search.fill('nowhere');
  await expect(page.getByText('No decks match.')).toBeVisible();
  await expect(inside).toBeHidden();
  await search.press('Escape');
  await expect(open(page, /^The plan/)).toBeVisible();
  expect(it.wrong).toEqual([]);
  it.found = null;
  await search.fill('claim');
  await expect(inside.getByText('It is tried again by itself.')).toBeVisible();
  await expect(page.getByText('No decks match.')).toBeHidden();
  await search.fill('c');
  await expect(inside.getByText('Type another letter to search inside files too.')).toBeVisible();
});

test('the files opened last are there as soon as the search has the keys', async ({ page }) => {
  const files = [
    file('deck', 'plan.deck', 'The plan'),
    { ...file('sheet', 'costs.sheet', 'Unit costs'), opened: 1000 },
    { ...file('deck', 'old.deck', 'Last year'), opened: 2000 },
  ];
  await engine(page, { files });
  const search = page.getByRole('searchbox', { name: 'Search files' });
  const recent = page.getByRole('list', { name: 'Opened last' });
  await expect(recent).toBeHidden();
  await search.click();
  await expect(recent.getByRole('link')).toHaveText([/^Last year/, /^Unit costs/]);
  await expectAccessible(page);
  await page.keyboard.press('ArrowDown');
  await page.keyboard.press('ArrowDown');
  await expect(recent.getByRole('link').nth(1)).toBeFocused();
  await page.keyboard.press('Escape');
  await expect(recent).toBeHidden();
  await expect(search).toBeFocused();
  await page.keyboard.press('ArrowDown');
  await expect(recent).toBeVisible();
  await page.keyboard.type('plan');
  await expect(recent).toBeHidden();
  await search.fill('');
  await recent.getByRole('link').first().click();
  await expect(page).toHaveURL(`${HERE}/k/deck/?open=old.deck`);
});

test('the command menu finds every file, by its title and by what is in it', async ({ page }) => {
  const it = await engine(page);
  await expect(page.getByRole('link', { name: /The plan/ }).first()).toBeVisible();
  await page.keyboard.press('Control+k');
  const menu = page.getByRole('dialog', { name: 'Command menu' });
  it.found = COSTS;
  await expect(menu.getByRole('combobox')).toBeFocused();
  await page.keyboard.type('claim');
  await expect(menu.getByRole('option')).toHaveText([/^The plan, slide 4What each claim/]);
  await expect(menu.getByRole('option')).toHaveAttribute('data-selected', 'true');
  await expectAccessible(page);
  // What was found for other words is not what Enter opens: it waits for what these are in.
  const [plan] = COSTS.files;
  it.found = {
    ...COSTS,
    files: [{ ...plan!, places: [{ ...plan!.places[0]!, href: '/k/deck/?a=1&at=s9' }] }],
  };
  await page.keyboard.type('x');
  await page.keyboard.press('Enter');
  await expect(page).toHaveURL(`${HERE}/k/deck/?a=1&at=s9&words=claimx`);
});

test('a file with the name comes before a command that is only found by another word', async ({
  page,
}) => {
  await engine(page, { files: [file('deck', 'garden.deck', 'Create a garden')] });
  await expect(page.getByRole('link', { name: /Create a garden/ }).first()).toBeVisible();
  await page.keyboard.press('Control+k');
  const menu = page.getByRole('dialog', { name: 'Command menu' });
  const options = menu.getByRole('option');
  await expect(menu.getByRole('combobox')).toBeFocused();
  await page.keyboard.type('create');
  await expect(options.first()).toContainText('Create a garden');
  await expect(options.nth(1)).toContainText('New');
  await expect(options.first()).toHaveAttribute('data-selected', 'true');
});

test('the keys reach what the search found, and Enter opens the first', async ({ page }) => {
  const it = await engine(page);
  const search = page.getByRole('searchbox', { name: 'Search files' });
  const inside = page.getByRole('region', { name: 'Inside files' });
  await search.click();
  // Enter comes before the answer, and there is no title with these words.
  it.found = COSTS;
  await page.keyboard.type('claim');
  await page.keyboard.press('Enter');
  await expect(page).toHaveURL(`${HERE}/k/deck/?a=1&at=s4&words=claim`);
  await page.goBack();
  await expect(search).toHaveValue('claim');
  await expect(search).toBeFocused();
  await expect(inside.locator('li li a')).toHaveCount(2);
  await page.keyboard.press('ArrowDown');
  await expect(inside.locator('li li a').first()).toBeFocused();
  await page.keyboard.press('ArrowUp');
  await expect(search).toBeFocused();
  await page.keyboard.press('ArrowDown');
  await page.keyboard.press('ArrowDown');
  await page.keyboard.press('Enter');
  await expect(page).toHaveURL(`${HERE}/k/deck/?a=1&words=claim`);
  await page.goBack();
  await expect(inside.locator('li li a').nth(1)).toBeFocused();
  // It gives them back once, and not each time that the list is read again.
  await page.evaluate(() => (document.activeElement as HTMLElement).blur());
  await page.waitForTimeout(6000);
  await expect(page.locator('body')).toBeFocused();
  // An Enter that waits for an answer is no longer meant once the person goes on with something else.
  it.found = { ...NOTHING, unfinished: true };
  await search.fill('claims');
  await search.press('Enter');
  await page.keyboard.press('Alt+a');
  it.found = COSTS;
  await expect(inside).toHaveAttribute('aria-busy', 'false');
  await page.keyboard.press('Escape');
  await expect(search).toBeFocused();
  await expect(page).toHaveURL(/home/);
  // Undo leaves a search as it is where that finds the file.
  await search.fill('plan');
  await expect(open(page, /^The plan/)).toBeVisible();
  // The list may still be that of the search before.
  await expect(async () => {
    await search.focus();
    await page.keyboard.press('ArrowDown');
    await expect(open(page, /^The plan/)).toBeFocused({ timeout: 500 });
  }).toPass();
  await page.keyboard.press('Delete');
  await expect(open(page, /^The plan/)).toHaveCount(0);
  await page.getByRole('button', { name: 'Undo' }).click();
  await expect(open(page, /^The plan/)).toBeVisible();
  await expect(search).toHaveValue('plan');
  // A title is nearer than what is inside.
  await search.fill('costs');
  await search.press('Enter');
  await expect(page).toHaveURL(`${HERE}/k/sheet/?open=costs.sheet`);
});

test('what was found inside a file goes with it, and has its title', async ({ page }) => {
  const it = await engine(page);
  const inside = page.getByRole('region', { name: 'Inside files' });
  const places = Array.from({ length: 5 }, (_, i) => ({
    words: `slide ${i + 1}`,
    parts: ['', 'claim', ''],
    href: `/k/deck/?at=${i}`,
  }));
  it.found = { ...COSTS, files: [{ ...COSTS.files[0]!, places, more: 0 }] };
  await expect(open(page, /^The plan/)).toBeVisible();
  await page.getByRole('searchbox', { name: 'Search files' }).fill('claim');
  await expect(inside.locator('li li a')).toHaveCount(3);
  await inside.getByRole('button', { name: 'Show 2 more places' }).click();
  await expect(inside.locator('li li a')).toHaveCount(5);
  await expect(inside.locator('li li a').nth(3)).toBeFocused();
  // Another tab renames it, and then deletes it.
  const sought = it.sought.length;
  it.now.files = [{ ...it.now.files[0]!, title: 'Next year' }, it.now.files[1]!];
  await expect(inside.getByRole('heading', { level: 3 })).toContainText('Next year', {
    timeout: 8000,
  });
  await expect.poll(() => it.sought.length).toBeGreaterThan(sought);
  it.now.files = it.now.files.slice(1);
  await expect(inside).toBeHidden({ timeout: 8000 });
});

test('it asks the AI, and hears the answer by itself', async ({ page }) => {
  const it = await engine(page);
  await open(page, /^The plan/).click({ button: 'right' });
  await page.getByRole('menuitem', { name: 'Ask AI' }).click();
  await expect(page.getByRole('textbox', { name: 'Question for the AI' })).toBeFocused();
  await page.keyboard.type('Shorten it');
  await page.keyboard.press('Control+Enter');
  const asked = page.getByRole('list', { name: 'Asked the AI' });
  await expect(asked).toContainText('Waiting for the AI.');
  expect(it.asked).toEqual([
    '/api/home/ask {"text":"Shorten it","file":{"kind":"deck","path":"plan.deck","title":"The plan"}}',
  ]);
  it.now.asks![0] = { ...it.now.asks![0]!, state: 'answered', answer: 'It has 5 slides now.' };
  it.now.files[0]!.waiting = { suggestions: 2, answers: 0 };
  await expect(asked).toContainText('It has 5 slides now.');
  await expect(page.getByRole('button', { name: 'Waiting for you: 2 suggestions' })).toBeVisible();
  await asked.getByRole('button', { name: 'Close' }).click();
  await expect(asked).toHaveCount(0);
  expect(it.wrong).toEqual([]);
});

test('a file that was found by the words in it is used like any other', async ({ page }) => {
  const it = await engine(page);
  const inside = page.getByRole('region', { name: 'Inside files' });
  it.found = COSTS;
  await expect(open(page, /^The plan/)).toBeVisible();
  await page.getByRole('searchbox', { name: 'Search files' }).fill('claim');
  const head = inside.getByRole('heading', { level: 3 });
  await expect(head.getByRole('link')).toBeVisible();
  await head.getByRole('link').click({ button: 'right' });
  await expect(page.getByRole('menuitem', { name: /^Open/ }).first()).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(head.getByRole('link')).toBeFocused();
  // The keys go to the places, which is what was looked for.
  await page.getByRole('searchbox').press('ArrowDown');
  await expect(inside.locator('li li a').first()).toBeFocused();
});
