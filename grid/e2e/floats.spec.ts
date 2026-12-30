import { expect, test, type Page } from '@playwright/test';
import { at, click, open, violations } from './helpers';

const FLOATS = 'sheet=bookings&rows=2000&floats=1';
const float = (page: Page, name = 'Boats') => page.getByRole('group', { name: `${name}, at` });
const box = async (page: Page, name?: string) => (await float(page, name).boundingBox())!;
const placed = (page: Page, id = 'boats') =>
  page.evaluate((id) => {
    const { cell, width, height } = window.sheet.floats().find((f) => f.id === id)!;
    return { cell, width, height };
  }, id);
const selected = (page: Page) => page.evaluate(() => window.grid.state.selection.active);
/** Drags from a point of it, by so much. */
const pull = async (page: Page, x: number, y: number, dx: number, dy: number) => {
  await page.mouse.move(x, y);
  await page.mouse.down();
  await page.mouse.move(x + dx, y + dy, { steps: 6 });
  await page.mouse.up();
};

test('what floats lies on its cell, and goes with it under the wheel', async ({ page }) => {
  await open(page, FLOATS);
  const corner = await at(page, 'D4', 0, 0);
  const before = await box(page);
  expect(Math.abs(before.x - corner.x)).toBeLessThanOrEqual(1);
  expect(Math.abs(before.y - corner.y)).toBeLessThanOrEqual(1);
  expect([before.width, before.height]).toEqual([300, 180]);

  await page.mouse.move(before.x + 150, before.y + 100);
  await page.mouse.wheel(0, 48);
  await expect.poll(async () => (await box(page)).y).toBe(before.y - 48);
  // It goes under the frozen row, and so do presses on that part of it.
  await page.mouse.wheel(0, 72);
  await expect.poll(async () => (await box(page)).y).toBe(before.y - 120);
  await click(page, 'E1');
  expect(await selected(page)).toEqual({ row: 1, col: 5 });
});

test('one that begins in the frozen row scrolls when it does not fit there', async ({ page }) => {
  await open(page, FLOATS);
  const before = await box(page, 'Hours');
  await page.locator('.sg-scroller').evaluate((el) => (el.scrollTop = 60));
  await expect.poll(async () => (await box(page, 'Hours')).y).toBe(before.y - 60);
});

test('it is dragged to another cell, resized by its corner, and undo brings it back', async ({
  page,
}) => {
  await open(page, FLOATS);
  const start = await placed(page);
  const { x, y } = await box(page);
  await pull(page, x + 40, y + 60, 90, 50);
  expect(await placed(page)).toEqual({ ...start, cell: { row: 6, col: 5 } });
  await expect(float(page)).toBeFocused();
  // The cells under it were left alone.
  expect(await selected(page)).toEqual({ row: 1, col: 1 });
  const corner = await at(page, 'E6', 0, 0);
  await expect.poll(async () => Math.abs((await box(page)).x - corner.x)).toBeLessThanOrEqual(1);

  const now = await box(page);
  await pull(page, now.x + now.width - 1, now.y + now.height - 1, 60, 40);
  expect(await placed(page)).toEqual({ cell: { row: 6, col: 5 }, width: 360, height: 220 });
  await pull(page, now.x + 360 - 1, now.y + 100, -400, 30);
  expect(await placed(page)).toMatchObject({ width: 160, height: 220 });

  await page.evaluate(() => {
    for (let i = 0; i < 3; i++) window.sheet.undo();
  });
  expect(await placed(page)).toEqual(start);
  await expect.poll(async () => (await box(page)).width).toBe(300);
});

test('Escape gives up a drag, and a press without one only selects', async ({ page }) => {
  await open(page, FLOATS);
  const start = await placed(page);
  const { x, y } = await box(page);
  await page.mouse.click(x + 40, y + 60);
  await expect(float(page)).toBeFocused();
  await page.mouse.down();
  await page.mouse.move(x + 200, y + 200, { steps: 4 });
  await expect(page.locator('.sg-float-target')).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(page.locator('.sg-float-target')).toBeHidden();
  await page.mouse.up();
  expect(await placed(page)).toEqual(start);
  await expect.poll(async () => (await box(page)).x).toBe(x);
  // Its own buttons are not for dragging.
  const more = (await float(page).getByRole('button').boundingBox())!;
  await pull(page, more.x + 5, more.y + 5, 200, 100);
  expect(await placed(page)).toEqual(start);
});

test('the keyboard reaches it, moves it, resizes it and removes it', async ({ page }) => {
  await open(page, FLOATS);
  await click(page, 'B3');
  await page.keyboard.press('Control+Alt+Digit5');
  await expect(float(page)).toBeFocused();
  await page.keyboard.press('ArrowRight');
  await page.keyboard.press('ArrowDown');
  await page.keyboard.press('ArrowDown');
  await page.keyboard.press('Shift+ArrowRight');
  await page.keyboard.press('Shift+ArrowUp');
  expect(await placed(page)).toEqual({ cell: { row: 6, col: 5 }, width: 310, height: 170 });
  await expect(page.locator('.sg-said')).toHaveText('310 by 170 pixels.');
  await page.keyboard.press('Enter');
  await expect(page.getByRole('group', { name: 'Inside Boats' })).toBeFocused();
  await page.keyboard.press('Escape');
  await expect(float(page)).toBeFocused();
  // Moved out of sight, the sheet follows it.
  for (let i = 0; i < 40; i++) await page.keyboard.press('ArrowDown');
  await expect(float(page)).toBeInViewport({ ratio: 1 });
  await page.keyboard.press('Delete');
  await expect(float(page)).toHaveCount(0);
  await expect(page.locator('.sg-said')).toHaveText('Boats removed.');
  await expect(page.locator('.sg-editor .sg-input-field')).toBeFocused();
  expect(await selected(page)).toEqual({ row: 3, col: 2 });
});

test('it stays where it is while the sheet cannot be changed', async ({ page }) => {
  await open(page, `${FLOATS}&readonly=1`);
  const start = await placed(page);
  const { x, y } = await box(page);
  await pull(page, x + 40, y + 60, 90, 50);
  await page.keyboard.press('ArrowRight');
  await page.keyboard.press('Delete');
  expect(await placed(page)).toEqual(start);
  await expect(page.locator('.sg-float-grip')).toHaveCount(0);
});

test('a drag past the edge scrolls the sheet', async ({ page }) => {
  await open(page, FLOATS);
  const { x, y } = await box(page);
  const grid = (await page.locator('.sg-grid').boundingBox())!;
  await page.mouse.move(x + 40, y + 60);
  await page.mouse.down();
  await page.mouse.move(x + 40, grid.y + grid.height + 40, { steps: 6 });
  await expect
    .poll(() => page.locator('.sg-scroller').evaluate((el) => el.scrollTop))
    .toBeGreaterThan(300);
  await page.mouse.move(x + 40, grid.y + 300);
  await page.mouse.up();
  expect((await placed(page)).cell.row).toBeGreaterThan(15);
});

test('beside the frozen row it stays in sight, however it is dropped or reached', async ({
  page,
}) => {
  await open(page, FLOATS);
  const scrollTo = async (y: number) => {
    await page.locator('.sg-scroller').evaluate((el, y) => (el.scrollTop = y), y);
    await page.waitForTimeout(100);
  };
  const top = () => page.locator('.sg-scroller').evaluate((el) => el.scrollTop);
  await page.evaluate(() => {
    const [boats, hours] = window.sheet.floats();
    window.grid.placeFloat(boats!, { ...boats!, cell: { row: 203, col: 4 } });
    window.grid.placeFloat(hours!, { ...hours!, cell: { row: 1, col: 9 } });
  });
  await scrollTo(4800);
  const { x, y } = await box(page);
  await pull(page, x + 40, y + 100, 0, 10 - y);
  const { cell } = await placed(page);
  expect(cell.row).toBeGreaterThan(190);

  // Pressed as Ctrl+Alt+5, it goes to the first; the other begins in the frozen row.
  await page.evaluate(() => (window.grid.takeFocus(), undefined));
  await page.keyboard.press('Control+Alt+Digit5');
  await page.keyboard.press('Tab');
  await page.keyboard.press('Tab');
  await page.keyboard.press('Tab');
  await expect(float(page, 'Hours')).toBeFocused();
  await expect.poll(top).toBe(0);
});

test('one in the frozen row is dragged along it without scrolling the sheet', async ({ page }) => {
  await open(page, FLOATS);
  await page.evaluate(() => {
    const [boats] = window.sheet.floats();
    window.grid.placeFloat(boats!, { cell: { row: 1, col: 2 }, width: 160, height: 24 });
  });
  await page.locator('.sg-scroller').evaluate((el) => (el.scrollTop = 4800));
  await page.waitForTimeout(100);
  const { x, y } = await box(page);
  await page.mouse.move(x + 140, y + 12);
  await page.mouse.down();
  await page.mouse.move(x + 236, y + 12, { steps: 4 });
  await page.waitForTimeout(150);
  await page.mouse.up();
  expect((await placed(page)).cell).toEqual({ row: 1, col: 3 });
  expect(await page.locator('.sg-scroller').evaluate((el) => el.scrollTop)).toBe(4800);
});

test('a drag ends when someone else takes the chart away', async ({ page }) => {
  await open(page, FLOATS);
  const { x, y } = await box(page);
  const grid = (await page.locator('.sg-grid').boundingBox())!;
  await page.mouse.move(x + 40, y + 60);
  await page.mouse.down();
  await page.mouse.move(x + 40, grid.y + grid.height + 40, { steps: 4 });
  // As when they do so in another window.
  await float(page).dispatchEvent('focusout', { bubbles: true });
  await page.evaluate(() => window.sheet.apply([{ type: 'lift', float: 'boats' }]));
  await expect(float(page)).toHaveCount(0);
  await expect(page.locator('.sg-editor .sg-input-field')).toBeFocused();
  const top = () => page.locator('.sg-scroller').evaluate((el) => el.scrollTop);
  const then = await top();
  await page.waitForTimeout(200);
  expect(await top()).toBe(then);
});

test('what someone else changes about one during a drag stays', async ({ page }) => {
  await open(page, FLOATS);
  const start = await placed(page);
  const { x, y } = await box(page);
  await page.mouse.move(x + 40, y + 60);
  await page.mouse.down();
  await page.mouse.move(x + 130, y + 110, { steps: 4 });
  await page.evaluate(() => {
    const [boats] = window.sheet.floats();
    const { cell } = boats!;
    window.sheet.apply([{ type: 'place', float: 'boats', cell, width: 420, height: 240 }]);
  });
  await expect.poll(async () => (await box(page)).width).toBe(420);
  await page.mouse.up();
  expect(await placed(page)).toEqual({ cell: { row: 6, col: 5 }, width: 420, height: 240 });

  // And a resize leaves it on the cell that it was moved to.
  const now = await box(page);
  await page.mouse.move(now.x + now.width - 1, now.y + 100);
  await page.mouse.down();
  await page.mouse.move(now.x + now.width + 39, now.y + 100, { steps: 4 });
  await page.evaluate((cell) => {
    window.sheet.apply([{ type: 'place', float: 'boats', cell, width: 420, height: 240 }]);
  }, start.cell);
  await expect.poll(async () => (await box(page)).x).not.toBe(now.x);
  await page.mouse.up();
  expect(await placed(page)).toMatchObject({ cell: start.cell, height: 240 });
});

test('what someone else changes in the moment that a drag ends stays', async ({ page }) => {
  await open(page, FLOATS);
  const start = await placed(page);
  const { x, y, width } = await box(page);
  await page.mouse.move(x + width - 1, y + 100);
  await page.mouse.down();
  await page.mouse.move(x + width + 39, y + 100, { steps: 4 });
  const cell = { row: start.cell.row + 2, col: start.cell.col + 1 };
  // Both come before the page is drawn again.
  await float(page).evaluate((el, cell) => {
    window.sheet.apply([{ type: 'place', float: 'boats', cell, width: 420, height: 240 }]);
    el.dispatchEvent(new PointerEvent('pointerup', { pointerId: 1, bubbles: true }));
  }, cell);
  await page.mouse.up();
  expect(await placed(page)).toMatchObject({ cell, height: 240 });
});

test('a press on it ends the typing in a cell', async ({ page }) => {
  await open(page, FLOATS);
  await click(page, 'B3');
  await page.keyboard.type('12');
  await page.evaluate(() => {
    const button = document.createElement('button');
    button.textContent = 'Own';
    document.querySelector('[data-float="boats"]')!.prepend(button);
  });
  await page.getByRole('button', { name: 'Own' }).click();
  expect(await page.evaluate(() => window.grid.state.edit)).toBeNull();
  expect(await selected(page)).toEqual({ row: 3, col: 2 });

  await click(page, 'B5');
  await page.keyboard.type('7');
  await float(page).click({ button: 'right', position: { x: 60, y: 100 } });
  expect(await page.evaluate(() => window.grid.state.edit)).toBeNull();
});

test('pressing one that is partly out of sight leaves the sheet where it is', async ({ page }) => {
  await open(page, `${FLOATS}&readonly=1`);
  await click(page, 'B2');
  await page.locator('.sg-scroller').evaluate((el) => (el.scrollTop = 120));
  await page.waitForTimeout(100);
  const { x, y, height } = await box(page);
  await page.mouse.click(x + 60, y + height - 20);
  await expect(float(page)).toBeFocused();
  await page.waitForTimeout(150);
  expect(await page.locator('.sg-scroller').evaluate((el) => el.scrollTop)).toBe(120);
});

test('the focus inside a large one does not scroll back to its corner', async ({ page }) => {
  await open(page, FLOATS);
  await page.evaluate(() => {
    const [boats] = window.sheet.floats();
    window.grid.placeFloat(boats!, { ...boats!, width: 2400 });
    const button = document.createElement('button');
    button.textContent = 'Far';
    button.style.cssText = 'position:absolute;right:0;top:0';
    document.querySelector('[data-float="boats"]')!.prepend(button);
    window.grid.takeFocus();
  });
  await page.keyboard.press('Control+Alt+Digit5');
  await expect(float(page)).toBeFocused();
  await page.keyboard.press('Tab');
  await expect(page.getByRole('button', { name: 'Far' })).toBeFocused();
  await page.waitForTimeout(150);
  await expect(page.getByRole('button', { name: 'Far' })).toBeInViewport();
});

test('dragged sideways with its top out of sight, it stays on its row', async ({ page }) => {
  await open(page, FLOATS);
  await page.locator('.sg-scroller').evaluate((el) => (el.scrollTop = 170));
  await page.waitForTimeout(100);
  const { x, y, height } = await box(page);
  await pull(page, x + 40, y + height - 20, 90, 0);
  expect((await placed(page)).cell).toEqual({ row: 4, col: 5 });
});

test('a second finger does not take a drag over', async ({ page }) => {
  await open(page, FLOATS);
  const start = await placed(page);
  const { x, y } = await box(page);
  await page.mouse.move(x + 40, y + 60);
  await page.mouse.down();
  await page.mouse.move(x + 130, y + 110, { steps: 4 });
  const second = (type: string) =>
    float(page).dispatchEvent(type, {
      ...{ pointerId: 7, pointerType: 'touch', button: 0, buttons: 1, bubbles: true },
      ...{ clientX: x + 250, clientY: y + 170 },
    });
  for (const type of ['pointerdown', 'pointermove', 'pointerup']) await second(type);
  expect(await placed(page)).toEqual(start);
  await page.mouse.up();
  expect(await placed(page)).toEqual({ ...start, cell: { row: 6, col: 5 } });
});

test('one that outgrows the frozen row stays in sight', async ({ page }) => {
  await open(page, FLOATS);
  await page.evaluate(() => {
    const [boats] = window.sheet.floats();
    window.grid.placeFloat(boats!, { cell: { row: 1, col: 2 }, width: 160, height: 22 });
  });
  await page.locator('.sg-scroller').evaluate((el) => (el.scrollTop = 4800));
  await page.waitForTimeout(100);
  const { x, y, height } = await box(page);
  await pull(page, x + 60, y + height - 1, 0, 120);
  expect((await placed(page)).height).toBeGreaterThan(100);
  await expect.poll(async () => (await box(page)).y).toBe(y);
});

test('one just past the frozen row leaves nothing there to press', async ({ page }) => {
  await open(page, FLOATS);
  const frozen = await at(page, 'D1');
  const { y, height } = await box(page);
  await page
    .locator('.sg-scroller')
    .evaluate((el, by) => (el.scrollTop = by), y + height - frozen.y + 2);
  await page.waitForTimeout(100);
  await page.mouse.click(frozen.x, frozen.y);
  expect(await selected(page)).toEqual({ row: 1, col: 4 });
});

test('moved sideways on a row that is hidden, it stays on that row', async ({ page }) => {
  await open(page, FLOATS);
  await page.evaluate(() => {
    window.sheet.apply([{ type: 'hide', axis: 'row', from: 4, to: 8, hidden: true }]);
  });
  const { x, y } = await box(page);
  await pull(page, x + 40, y + 60, 90, 0);
  expect((await placed(page)).cell).toEqual({ row: 4, col: 5 });
});

test('holding Delete on one leaves the cells alone', async ({ page }) => {
  await open(page, FLOATS);
  await click(page, 'B3');
  const text = () => page.evaluate(() => window.sheet.cell(3, 2)?.text);
  const was = await text();
  expect(was).toBeTruthy();
  await page.keyboard.press('Control+Alt+Digit5');
  for (let i = 0; i < 4; i++) await page.keyboard.down('Delete');
  await page.keyboard.up('Delete');
  await expect(float(page)).toHaveCount(0);
  expect(await text()).toBe(was);
  await page.keyboard.press('Delete');
  expect(await text()).not.toBe(was);
});

test('coming back to the window leaves the sheet where it was scrolled to', async ({ page }) => {
  await open(page, FLOATS);
  await click(page, 'B3');
  await page.keyboard.press('Control+Alt+Digit5');
  await expect(float(page)).toBeFocused();
  await page.locator('.sg-scroller').evaluate((el) => (el.scrollTop = 4800));
  await page.waitForTimeout(100);
  await float(page).dispatchEvent('focusout', { bubbles: true });
  await float(page).dispatchEvent('focusin', { bubbles: true });
  await page.waitForTimeout(100);
  const top = () => page.locator('.sg-scroller').evaluate((el) => el.scrollTop);
  expect(await top()).toBe(4800);
  // The keyboard goes to it as before.
  await page.evaluate(() => (window.grid.takeFocus(), undefined));
  await page.keyboard.press('Control+Alt+Digit5');
  await expect.poll(top).toBeLessThan(100);
});

test('a small one is not taken for one in the frozen row', async ({ page }) => {
  await open(page, FLOATS);
  const scroller = page.locator('.sg-scroller');
  await page.evaluate(() => {
    const [boats] = window.sheet.floats();
    window.grid.placeFloat(boats!, { cell: { row: 40, col: 4 }, width: 160, height: 22 });
  });
  const frozen = await at(page, 'D1');
  await scroller.evaluate((el) => (el.scrollTop = 600));
  await page.waitForTimeout(100);
  // Its upper part is under the frozen row, and the rest is dragged to the side.
  const { y } = await box(page);
  await scroller.evaluate((el, by) => (el.scrollTop += by), y - frozen.y);
  await page.waitForTimeout(100);
  const now = await box(page);
  await pull(page, now.x + 145, now.y + 14, 90, 0);
  expect((await placed(page)).cell).toEqual({ row: 40, col: 5 });
});

test('resizing one beside the frozen row does not scroll the sheet', async ({ page }) => {
  await open(page, FLOATS);
  await page.evaluate(() => {
    const [boats] = window.sheet.floats();
    window.grid.placeFloat(boats!, { cell: { row: 1, col: 2 }, width: 900, height: 200 });
    window.sheet.apply([{ type: 'lift', float: 'hours' }]);
  });
  const left = () => page.locator('.sg-scroller').evaluate((el) => el.scrollLeft);
  await page.locator('.sg-scroller').evaluate((el) => (el.scrollLeft = 300));
  await page.waitForTimeout(100);
  const { x, y, width } = await box(page);
  await pull(page, x + width - 1, y + 10, 60, 0);
  expect((await placed(page)).width).toBe(960);
  await page.waitForTimeout(100);
  expect(await left()).toBe(300);
});

test('it passes axe', async ({ page }) => {
  await open(page, FLOATS);
  await page.keyboard.press('Control+Alt+Digit5');
  expect(await violations(page)).toEqual([]);
});

test('a right click asks its content for a menu, unless a cell cannot be left', async ({
  page,
}) => {
  await open(page, FLOATS);
  await page.evaluate(() => {
    const asked: string[] = [];
    Object.assign(window, { asked });
    for (const el of document.querySelectorAll('.demo-float'))
      el.addEventListener('contextmenu', (e) => asked.push((e.target as Element).className));
  });
  const asked = () => page.evaluate(() => (window as unknown as { asked: string[] }).asked);
  await float(page).focus();
  await page.keyboard.press('Shift+F10');
  await expect.poll(asked).toEqual(['demo-float']);

  await click(page, 'B5');
  await page.keyboard.type('7');
  await page.evaluate(() => (window.grid.commit = () => false));
  await float(page).click({ button: 'right', position: { x: 60, y: 100 } });
  expect(await asked()).toHaveLength(1);
  expect(await page.evaluate(() => window.grid.state.edit?.text)).toBe('7');
});
