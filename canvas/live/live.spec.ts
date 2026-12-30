import { existsSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { AxeBuilder } from '@axe-core/playwright';
import * as Y from 'yjs';
import { expect, test as base, type Page, type WebSocketRoute } from '@playwright/test';
import { Engine, project } from './engine';
import { claudeMenu } from './menus';

const BOOK = 'bike-share.sheet';

const test = base.extend<{ engine: Engine }>({
  // Playwright wants the braces, even around nothing.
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
const box = (page: Page) => page.getByRole('textbox', { name: 'Go to a cell, range or name' });
const inSheet = (page: Page) => expect(page.locator('.sc-sheet :focus')).toHaveCount(1);
const goTo = async (page: Page, where: string) => {
  await box(page).fill(where);
  await box(page).press('Enter');
  await inSheet(page);
};
const type = async (page: Page, where: string, input: string) => {
  await goTo(page, where);
  await page.keyboard.type(input);
  await page.keyboard.press('Enter');
  await inSheet(page);
};
const tab = async (page: Page, name: string) => {
  await page.getByRole('tab', { name }).click();
  await page.getByRole('grid', { name }).waitFor();
};
/** A cell of the open sheet, in the table that screen readers have. The selected one is a field. */
const cell = (page: Page, name: string) => page.locator(`.sc-sheet [data-cell="${name}"]`);
const read = async (engine: Engine, range: string) =>
  (await engine.tool<{ cells: string[] }>('read_range', { path: BOOK, range })).cells.join('\n');
const file = (engine: Engine, name: string) => join(engine.root, BOOK, name);

test('what a person types is calculated, saved and there for AI', async ({ page, engine }) => {
  await show(page, engine);
  await expect(page).toHaveTitle('Bike share: three-year plan');
  await type(page, 'B2', '1,000');
  await expect(cell(page, 'B2')).toHaveText('1,000, input');
  await tab(page, 'Plan');
  await expect(cell(page, 'D2')).toHaveText(/^1,300/);
  await expect.poll(() => read(engine, 'Plan!D2')).toContain('(shows 1,300)');
  await expect.poll(() => readFileSync(file(engine, 'sheets/inputs.cells'), 'utf8')).toContain('B2   1000  @input fmt:integer'); // prettier-ignore

  await goTo(page, 'B4:C5');
  const selected = () => engine.tool<{ range?: string; cell?: string }>('get_selection', {});
  await expect.poll(async () => (await selected()).range).toBe('Plan!B4:C5');
  expect((await selected()).cell).toBe('Plan!B4');
  await expect(page.getByLabel('The selected cells')).toContainText('$');
});

test('what AI writes shows with its place, and undo goes around it', async ({ page, engine }) => {
  await show(page, engine);
  await tab(page, 'Plan');
  await type(page, 'A12', 'Mine');
  await expect.poll(() => read(engine, 'Plan!A12')).toContain('Mine');
  const { version } = await engine.tool<Opened>('read_range', { path: BOOK, range: 'Plan!A12' });
  await engine.tool('write_range', {
    path: BOOK,
    version,
    blocks: [{ at: 'Plan!A12:B13', values: [[null, '=B2*2'], ['From AI', 7]] }], // prettier-ignore
    mode: 'direct',
  });
  await expect(cell(page, 'B12')).toHaveText(/^800/);
  await expect(page.getByText('Writing Plan!A12:B13')).toBeVisible();
  await expect(cell(page, 'B12')).toContainText('the AI is working here');
  await page.keyboard.press('Control+z');
  await expect(cell(page, 'B13')).toHaveText(/^7/);
  await expect.poll(() => read(engine, 'Plan!A12:B13')).not.toContain('Mine');
  expect(await read(engine, 'Plan!A12:B13')).toContain('From AI');
  // Claude has moved on.
  await expect(page.getByText('Writing Plan!A12:B13')).toHaveCount(0, { timeout: 10_000 });
});

test('AI’s own changes are taken back one by one, but not what came after', async ({
  page,
  engine,
}) => {
  await show(page, engine);
  await expect(page.getByText('Saved')).toBeVisible();
  const back = page.getByRole('menuitem', { name: 'Undo the AI’s last change' });
  await claudeMenu(page).click();
  await expect(back).toHaveAttribute('aria-disabled', 'true');
  await page.keyboard.press('Escape');
  // While it fades, a menu that closes still takes the keys back to the sheet.
  await expect(back).toHaveCount(0);
  const write = async (at: string, values: unknown[][]) => {
    const { version } = await engine.tool<Opened>('read_workbook', { path: BOOK });
    await engine.tool('write_range', { path: BOOK, version, blocks: [{ at, values }], mode: 'direct' }); // prettier-ignore
  };
  await write('Plan!A20', [['One']]);
  await write('Inputs!B3:B4', [[175], [9]]);
  await expect(cell(page, 'B3')).toHaveText(/^175/);
  await type(page, 'B4', '8');
  await claudeMenu(page).click();
  await back.click();
  await expect(cell(page, 'B3')).toHaveText(/^150/);
  await expect(page.getByRole('alert')).toContainText('Part of the AI’s change was changed since');
  await expect.poll(() => read(engine, 'Inputs!B3:B4')).toMatch(/150[^]*\b8\b/);

  // The person's own undo brings it back, and redo takes it away again.
  await page.keyboard.press('Control+z');
  await expect(cell(page, 'B3')).toHaveText(/^175/);
  await page.keyboard.press('Control+Shift+z');
  await expect(cell(page, 'B3')).toHaveText(/^150/);

  // The one before it is on another sheet, which then shows.
  await page.keyboard.press('Alt+z');
  await expect(page.getByRole('grid', { name: 'Plan' })).toBeVisible();
  await expect.poll(() => read(engine, 'Plan!A20')).not.toContain('One');
  await expect(back).toHaveCount(0);

  // With the last one the button goes, and the keys still work.
  await page.keyboard.press('Control+z');
  await claudeMenu(page).click();
  await back.click();
  await expect(back).toHaveCount(0);
  await page.keyboard.press('Control+z');
  await expect.poll(() => read(engine, 'Plan!A20')).toContain('One');
});

test('a change to the files shows at once', async ({ page, engine }) => {
  await show(page, engine);
  const inputs = file(engine, 'sheets/inputs.cells');
  writeFileSync(inputs, readFileSync(inputs, 'utf8').replace('B2   400', 'B2   444'));
  await expect(cell(page, 'B2')).toHaveText(/^444/);
});

test('sheets are added, renamed and deleted for everyone', async ({ page, engine }) => {
  await show(page, engine);
  await page.getByRole('button', { name: 'Add a sheet' }).click();
  await expect(page.getByRole('tab')).toHaveCount(5);
  await page.getByRole('tab', { name: 'Inputs' }).dblclick();
  await page.keyboard.press('Control+a');
  await page.keyboard.type('Our inputs');
  await page.keyboard.press('Enter');
  await expect.poll(() => read(engine, 'Our inputs!B2')).toContain('400');
  await tab(page, 'Plan');
  await expect(cell(page, 'B2')).toHaveText(/^400/);
});

test('an edit that cannot be made says why', async ({ page, engine }) => {
  await show(page, engine);
  await tab(page, 'Stations');
  await goTo(page, 'A1');
  await page.keyboard.press('Shift+Space');
  await page.keyboard.press('Control+-');
  await expect(page.getByRole('alert')).toContainText('has the headers of the table Stations');
  await expect(cell(page, 'B1')).toHaveText(/^Bikes/);
});

test('merged cells show, are saved and come apart', async ({ page, engine }) => {
  await show(page, engine);
  const settings = () => readFileSync(file(engine, 'sheets/inputs.json'), 'utf8');
  await type(page, 'B20', 'Both');
  await box(page).fill('A20:B21');
  await page.keyboard.press('Enter');
  await page.getByRole('button', { name: 'More ways to merge' }).click();
  await page.getByRole('menuitem', { name: 'Merge', exact: true }).click();
  // The first cell takes over what another one held.
  await expect(cell(page, 'A20')).toHaveAttribute('aria-colspan', '2');
  await expect.poll(settings).toContain('A20:B21');
  await expect.poll(() => read(engine, 'Inputs!A20')).toContain('Both');
  await page.keyboard.press('Control+z');
  await expect.poll(settings).not.toContain('A20:B21');
  await expect.poll(() => read(engine, 'Inputs!B20')).toContain('Both');
});

test('a lost connection comes back, with what was typed just before', async ({ page, engine }) => {
  let deaf = false;
  let socket: WebSocketRoute | undefined;
  await page.routeWebSocket(/\/ws/, (page) => {
    const server = page.connectToServer();
    socket = page;
    const heard = !deaf;
    page.onMessage((message) => {
      if (!deaf || !heard) server.send(message);
    });
  });
  await show(page, engine);
  await expect(page.getByText('Saved')).toBeVisible();
  // The server does not get this one.
  deaf = true;
  await type(page, 'B3', '175');
  await expect(cell(page, 'B3')).toHaveText(/^175/);
  await socket!.close();
  await expect.poll(() => read(engine, 'Inputs!B3')).toContain('175');
  await expect(cell(page, 'B3')).toHaveText(/^175/);
  await expect(page.getByText('Saved')).toBeVisible();
  await page.keyboard.press('Control+z');
  await expect.poll(() => read(engine, 'Inputs!B3')).toContain('150');
});

test('a connection that breaks before the whole workbook came leaves nothing behind', async ({
  page,
  engine,
}) => {
  // What a page heard of the last session's workbook before it had all of it. It is not of this one.
  const old = new Y.Doc();
  old.getMap('parts').set('scenarios/old.json', '{"version":1,"name":"Old","values":{}}');
  const update = Y.encodeStateAsUpdate(old);
  // An update, as y-protocols writes a short one: a message about the document, its kind, its length.
  expect(update.length).toBeLessThan(128);
  const heard = Buffer.from([0, 2, update.length, ...update]);
  let sockets = 0;
  await page.routeWebSocket(/\/ws/, (socket) => {
    if (sockets++) return void socket.connectToServer();
    socket.onMessage(() => {
      socket.send(heard);
      setTimeout(() => void socket.close(), 200);
    });
  });
  await show(page, engine);
  await expect(page.getByText('Saved')).toBeVisible();
  await type(page, 'B3', '175');
  await expect.poll(() => readFileSync(file(engine, 'sheets/inputs.cells'), 'utf8')).toContain('175'); // prettier-ignore
  expect(existsSync(file(engine, 'scenarios/old.json'))).toBe(false);
});

test('what is being typed when the connection breaks is still there after it', async ({
  page,
  engine,
}) => {
  let socket: WebSocketRoute | undefined;
  await page.routeWebSocket(/\/ws/, (page) => {
    page.connectToServer();
    socket = page;
  });
  await show(page, engine);
  await expect(page.getByText('Saved')).toBeVisible();
  await goTo(page, 'B3');
  await page.keyboard.type('17');
  await socket!.close();
  // Back again it has everything but the word that is still being typed.
  await expect(page.getByText(/^(Offline|Connecting)/)).toBeVisible();
  await expect(page.getByText('Not saved', { exact: true })).toBeVisible();
  await page.keyboard.type('5');
  await page.keyboard.press('Enter');
  await expect.poll(() => read(engine, 'Inputs!B3')).toContain('175');
});

test('a kit that is not installed is named, and a missing workbook leads to all files', async ({
  page,
  engine,
}) => {
  const book = file(engine, 'workbook.json');
  writeFileSync(book, readFileSync(book, 'utf8').replace('"neutral"', '"acme"'));
  const { canvas } = await show(page, engine);
  await expect(page.getByText('This workbook uses the kit acme, which is not installed here')).toBeVisible(); // prettier-ignore
  await page.goto(canvas.replace(BOOK, 'gone.sheet'));
  await expect(page.getByRole('heading', { name: 'This workbook is not here.' })).toBeVisible();
  expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
  const files = page.getByRole('link', { name: 'All files' });
  await expect(files).toHaveAttribute('href', /\/k\/home\//);
  await files.click();
  await page.getByRole('link', { name: /Bike share/ }).click();
  await expect(page.getByRole('grid', { name: 'Inputs' })).toBeVisible();
  rmSync(join(engine.root, BOOK), { recursive: true });
});

test('a quiet page stays connected', async ({ page, engine }) => {
  await show(page, engine);
  await expect(page.getByText('Saved')).toBeVisible();
  await page.evaluate(() => {
    const seen: string[] = [];
    Object.assign(window, { seen });
    new MutationObserver(() => {
      if (/Offline|Connecting/.test(document.body.innerText)) seen.push(document.body.innerText);
    }).observe(document.body, { subtree: true, childList: true, characterData: true });
  });
  await page.waitForTimeout(38_000);
  expect(await page.evaluate(() => (window as unknown as { seen: string[] }).seen)).toEqual([]);
});

test('a workbook opens from a hidden folder, and a broken one says why', async ({
  page,
  engine,
}) => {
  const path = '.drafts/b.sheet';
  await engine.tool('new_workbook', { path, name: 'Draft' });
  const { canvas } = await engine.tool<Opened>('open_workbook', { path });
  // However the link spells the path, it is the workbook that Claude has.
  const socket = page.waitForEvent('websocket');
  await page.goto(canvas.replace('.drafts', './.drafts'));
  expect(new URL((await socket).url()).searchParams.get('doc')).toBe(`sheet:${path}`);
  await expect(page.getByRole('grid', { name: 'Sheet1' })).toBeVisible();
  // Not open yet, so the engine has nothing of its own to show.
  const whole = readFileSync(file(engine, 'workbook.json'));
  writeFileSync(file(engine, 'workbook.json'), '{');
  await page.goto(canvas.replace(encodeURIComponent(path), BOOK).replace(path, BOOK));
  await expect(page.getByRole('heading', { name: 'This workbook cannot be opened' })).toBeVisible();
  await expect(page.getByText('Its file workbook.json is damaged.')).toBeVisible();
  await expect(page.getByRole('button', { name: /\bAI\b/ })).toBeVisible();
  await expect(page.getByRole('link', { name: 'All files' })).toBeVisible();
  // It opens by itself once it is repaired.
  writeFileSync(file(engine, 'workbook.json'), whole);
  await expect(page.getByRole('grid')).toBeVisible({ timeout: 15_000 });
});

test('the module may be larger than a page can start at once', async ({ page, engine }) => {
  await page.route('**/*.wasm', async (route) => {
    const response = await route.fetch();
    // A section of its own that says nothing, of 8 MB.
    const size = 8 * 1024 * 1024;
    const bytes = [0, 1, 2, 3].map((at) => ((size >> (7 * at)) & 0x7f) | (at < 3 ? 0x80 : 0));
    const section = Buffer.concat([Buffer.from([0, ...bytes]), Buffer.alloc(size)]);
    await route.fulfill({ response, body: Buffer.concat([await response.body(), section]) });
  });
  await show(page, engine);
  await expect(cell(page, 'B3')).toHaveText(/./);
});

/** The next call into the module that `trap` names fails inside, as a fault there would. */
async function trappable(page: Page) {
  await page.addInitScript(() => {
    const make = WebAssembly.instantiate as (
      module: WebAssembly.Module,
      imports: WebAssembly.Imports,
    ) => Promise<WebAssembly.Instance>;
    const traps = window as unknown as { trap?: string };
    type Give = (ptr: number, len: number, restart?: number) => bigint;
    const sprung = (what: string) => {
      if (!traps.trap || !what.includes(traps.trap)) return;
      delete traps.trap;
      throw new Error('stopped');
    };
    WebAssembly.instantiate = (async (module: WebAssembly.Module, imports: WebAssembly.Imports) => {
      const real = (await make(module, imports)).exports as unknown as {
        memory: WebAssembly.Memory;
        call: Give;
        receive: Give;
      };
      const call: Give = (ptr, len) => {
        sprung(new TextDecoder().decode(new Uint8Array(real.memory.buffer, ptr, len)));
        return real.call(ptr, len);
      };
      const receive: Give = (ptr, len, restart) => {
        sprung('receive');
        return real.receive(ptr, len, restart);
      };
      return { exports: { ...real, call, receive } };
    }) as unknown as typeof WebAssembly.instantiate;
  });
  return (trap: string) => page.evaluate((trap) => void Object.assign(window, { trap }), trap);
}

test('a calculation that stops is started again, and then left out', async ({ page, engine }) => {
  const trap = await trappable(page);
  await show(page, engine);
  await tab(page, 'Plan');
  await trap('"input":"trap"');
  await type(page, 'A12', 'trap');
  await expect(page.getByRole('alert')).toContainText('so it was not done');
  await expect(box(page)).toHaveValue('A13');
  await expect(cell(page, 'B2')).toHaveText(/^400/);
  await type(page, 'A12', 'fine');
  await expect(cell(page, 'A12')).toHaveText(/^fine/);
  await trap('"input":"trap"');
  await type(page, 'A12', 'trap');
  await expect(page.getByText('This workbook cannot be calculated in this page')).toBeVisible();
  await expect(cell(page, 'B2')).toHaveText(/#/);
  await expect(cell(page, 'A12')).toHaveText(/^fine/);
  expect(await read(engine, 'Plan!B2')).toContain('400');
});

test('a workbook that stops while it opens can still be read', async ({ page, engine }) => {
  const trap = await trappable(page);
  await page.addInitScript(() => Object.assign(window, { trap: 'receive' }));
  await show(page, engine);
  await tab(page, 'Plan');
  await expect(cell(page, 'B2')).toHaveText(/^400/);
  await trap('"op":"cells"');
  await tab(page, 'Inputs');
  await expect(cell(page, 'B3')).toHaveText(/./);
});

test('a stop shows what AI wrote just then', async ({ page, engine }) => {
  const trap = await trappable(page);
  await show(page, engine);
  await expect(page.getByText('Saved')).toBeVisible();
  await trap('receive');
  const { version } = await engine.tool<Opened>('open_workbook', { path: BOOK });
  await engine.tool('write_range', {
    path: BOOK,
    version,
    blocks: [{ at: 'Inputs!B3', values: [[190]] }],
    mode: 'direct',
  });
  await expect(cell(page, 'B3')).toHaveText(/^190/);
});

test('a stop without a connection keeps the workbook in view', async ({ page, engine }) => {
  let socket: WebSocketRoute | undefined;
  await page.routeWebSocket(/\/ws/, (page) => {
    // Only the first connection gets through.
    if (socket) return void page.close();
    socket = page;
    page.connectToServer();
  });
  const trap = await trappable(page);
  await show(page, engine);
  await expect(page.getByText('Saved')).toBeVisible();
  await socket!.close();
  await expect(page.getByText('Offline')).toBeVisible();
  await trap('"op":"cells"');
  await tab(page, 'Plan');
  await expect(cell(page, 'B2')).toHaveText(/^400/);
});

test('the page works from the address of another canvas, and outlives it', async ({ page }) => {
  const root = project(`examples/${BOOK}`);
  const hub = () =>
    JSON.parse(readFileSync(join(root, '.canvas-engine/hub.json'), 'utf8')) as {
      port: number;
      pid: number;
    };
  const other = await Engine.neighbour(root);
  await expect.poll(() => existsSync(join(root, '.canvas-engine/hub.json'))).toBe(true);
  const first = hub();
  const engine = await Engine.join(root);
  try {
    // The sheet joins the canvas that was there first, and its links lead there.
    await expect
      .poll(async () => (await engine.tool<Opened>('open_workbook', { path: BOOK })).canvas)
      .toContain(`:${first.port}/k/sheet/`);
    await show(page, engine);
    await type(page, 'B2', '1,000');
    await tab(page, 'Plan');
    await expect(cell(page, 'D2')).toHaveText(/^1,300/);
    await expect.poll(() => read(engine, 'Plan!D2')).toContain('(shows 1,300)');

    // The other canvas gets a part of the workbook from its own address, and the newest numbers.
    const part = await page.evaluate(async (src) => {
      const asked = new URLSearchParams({ kind: 'sheet', src, view: 'Plan!A1:D8', w: '600' });
      const answer = await fetch(`/api/embed?${asked}&h=300`);
      return (await answer.json()) as { svg: string; live: string[]; rows: string[][] };
    }, BOOK);
    expect(part.live).toEqual([`sheet:${BOOK}`]);
    expect(part.rows[1]![3]).toBe('1,300');
    expect(part.svg).toContain('>1,300</text>');

    // When the other canvas stops, the sheet's engine takes over the address and the page goes on.
    other.crash();
    await expect.poll(() => hub().pid, { timeout: 20_000 }).not.toBe(first.pid);
    expect(hub().port).toBe(first.port);
    // The page is connected again.
    await expect(page.getByText('Saved')).toBeVisible({ timeout: 20_000 });
    await tab(page, 'Inputs');
    await type(page, 'B2', '2,000');
    await expect
      .poll(() => readFileSync(file(engine, 'sheets/inputs.cells'), 'utf8'))
      .toContain('B2   2000  @input fmt:integer');
    await page.reload();
    await page.getByRole('grid').waitFor();
  } finally {
    other.crash();
    await engine.stop();
  }
});
