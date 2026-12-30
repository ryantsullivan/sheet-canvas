import AxeBuilder from '@axe-core/playwright';
import { expect, test, type Page } from '@playwright/test';
import { THEMES } from './harness';

const menu = (page: Page, name: string) => page.getByRole('menu', { name, exact: true });
const ran = (page: Page, what: string) =>
  // By the attribute, as an open dialog hides the page from roles.
  expect(page.locator('[role="status"]')).toHaveText(`Ran ${what}`);

test.beforeEach(async ({ page }) => {
  await page.goto('/commands.html');
  await expect(page.getByRole('button', { name: 'An item' })).toBeVisible();
});

test('a right-click opens the menu of what is under it, and gives the focus back', async ({
  page,
}) => {
  const item = page.getByRole('button', { name: 'An item' });
  await item.focus();
  await item.click({ button: 'right' });
  await expect(menu(page, 'This item')).toBeVisible();
  await expect(menu(page, 'This page')).toHaveCount(0);
  await expect(page.getByRole('menuitem', { name: 'Paste' })).toBeDisabled();
  await page.getByRole('menuitem', { name: 'Delete' }).click();
  await ran(page, 'delete');
  await expect(item).toBeFocused();
});

test('the keys open it, go into a menu within it, and Escape closes it', async ({ page }) => {
  const item = page.getByRole('button', { name: 'An item' });
  await item.focus();
  await page.keyboard.press('Shift+F10');
  await expect(menu(page, 'This item')).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(menu(page, 'This item')).toHaveCount(0);
  await expect(item).toBeFocused();
  await page.keyboard.press('Shift+F10');
  await page.getByRole('menuitem', { name: 'Order' }).press('ArrowRight');
  await page.getByRole('menuitem', { name: 'To the front' }).press('Enter');
  await ran(page, 'front');
});

test('anywhere else has the menu of the page', async ({ page }) => {
  await page.getByRole('heading', { name: 'Commands' }).click({ button: 'right' });
  await expect(menu(page, 'This page')).toBeVisible();
  await page.getByRole('menuitem', { name: 'Undo' }).click();
  await ran(page, 'undo');
});

test('fields, links and picked words keep the menu of the browser', async ({ page }) => {
  const left = (on: string) =>
    page.locator(on).evaluate((el) => {
      const e = new MouseEvent('contextmenu', { bubbles: true, cancelable: true });
      return el.dispatchEvent(e);
    });
  expect(await left('input[aria-label="A field"]')).toBe(true);
  expect(await left('input[aria-label="Name of the item"]')).toBe(true);
  expect(await left('a')).toBe(true);
  // On the word itself, as the heading is wider than its words.
  await page.locator('h1').dblclick({ position: { x: 20, y: 15 } });
  expect(await page.evaluate(() => String(getSelection()).trim())).not.toBe('');
  await page.locator('h1').click({ button: 'right', position: { x: 20, y: 15 } });
  await expect(page.getByRole('menu')).toHaveCount(0);
});

test('a click outside only closes the menu', async ({ page }) => {
  await page.getByRole('button', { name: 'An item' }).click({ button: 'right' });
  await expect(menu(page, 'This item')).toBeVisible();
  await page.getByRole('button', { name: 'Press' }).click();
  await expect(page.getByRole('menu')).toHaveCount(0);
  await ran(page, 'nothing');
  await page.getByRole('button', { name: 'Press' }).click();
  await ran(page, 'pressed');
});

test('keys run commands, but not in a field', async ({ page }) => {
  await page.keyboard.press('Alt+c');
  await ran(page, 'copy');
  await page.getByRole('textbox', { name: 'A field' }).focus();
  await page.keyboard.press('Control+z');
  await ran(page, 'copy');
});

test('a second right-click still knows where the focus was', async ({ page }) => {
  await page.emulateMedia({ reducedMotion: 'no-preference' });
  await page.goto('/commands.html?slow');
  const item = page.getByRole('button', { name: 'An item' });
  await item.focus();
  const heading = page.getByRole('heading', { name: 'Commands' });
  for (const wait of [0, 50, 600]) {
    // On the same thing, then on another.
    for (const next of [{ x: 40, y: 10 }, null]) {
      await item.click({ button: 'right', position: { x: 5, y: 5 } });
      await expect(menu(page, 'This item')).toBeVisible();
      await page.waitForTimeout(wait);
      if (next) await item.click({ button: 'right', position: next, force: true });
      else await heading.click({ button: 'right', position: { x: 5, y: 5 } });
      await expect(menu(page, next ? 'This item' : 'This page')).toBeVisible();
      await page.waitForTimeout(wait);
      await expect(page.getByRole('menu')).toHaveCount(1);
      await page.keyboard.press('Escape');
      await expect(page.getByRole('menu')).toHaveCount(0);
      await expect(item).toBeFocused();
    }
  }
});

test('a press outside reaches nothing, and the next one does', async ({ page }) => {
  const drawing = page.getByTestId('drawing');
  const item = page.getByRole('button', { name: 'An item' });
  const help = page.getByRole('button', { name: 'Help' });
  for (const open of [() => item.click({ button: 'right' }), () => help.click()]) {
    await item.focus();
    await open();
    await expect(page.getByRole('menu')).toHaveCount(1);
    await drawing.click();
    await expect(page.getByRole('menu')).toHaveCount(0);
    await expect(drawing).not.toHaveAttribute('data-seen');
  }
  await expect(help).toBeFocused();
  await drawing.click();
  await expect(drawing).toHaveAttribute(
    'data-seen',
    'pointerdown mousedown pointerup mouseup click ',
  );
});

test('a press outside is held to its end, with a key that repeats and a second finger', async ({
  page,
}) => {
  const seen = await page
    .getByRole('button', { name: 'Help' })
    .click()
    .then(() =>
      page.evaluate(async () => {
        const on = document.querySelector<HTMLElement>('[data-testid="drawing"]')!;
        const send = (type: string, pointerId: number) =>
          on.dispatchEvent(new PointerEvent(type, { bubbles: true, cancelable: true, pointerId }));
        send('pointerdown', 1);
        on.dispatchEvent(
          new KeyboardEvent('keydown', { key: 'Shift', bubbles: true, repeat: true }),
        );
        send('pointerdown', 2);
        send('pointerup', 1);
        send('pointerup', 2);
        const held = on.dataset.seen;
        await new Promise((done) => setTimeout(done, 50));
        send('pointerdown', 3);
        return [held, on.dataset.seen];
      }),
    );
  expect(seen).toEqual([undefined, 'pointerdown ']);
});

test('a right-click just after Escape opens a menu that stays', async ({ page }) => {
  await page.emulateMedia({ reducedMotion: 'no-preference' });
  await page.goto('/commands.html?slow');
  const item = page.getByRole('button', { name: 'An item' });
  const heading = page.getByRole('heading', { name: 'Commands' });
  for (const wait of [0, 15, 100]) {
    for (const [next, name] of [
      [item, 'This item'],
      [heading, 'This page'],
    ] as const) {
      await item.click({ button: 'right', position: { x: 5, y: 5 } });
      await expect(menu(page, 'This item')).toBeVisible();
      // Come in to its end, so that going takes its time too.
      await page.waitForTimeout(450);
      await page.keyboard.press('Escape');
      await page.waitForTimeout(wait);
      await next.click({ button: 'right', position: { x: 8, y: 8 }, force: true });
      await page.waitForTimeout(600);
      await expect(page.getByRole('menu')).toHaveCount(1);
      await expect(menu(page, name)).toBeVisible();
      await page.keyboard.press('Escape');
      await expect(page.getByRole('menu')).toHaveCount(0);
    }
  }
});

test('a menu that goes takes no keys from another one that has just opened', async ({ page }) => {
  await page.getByRole('button', { name: 'An item' }).click({ button: 'right' });
  await expect(menu(page, 'This item')).toBeVisible();
  // At once after the key, before the first menu gives the focus back.
  await page.evaluate(
    () =>
      new Promise<void>((done) => {
        new MutationObserver((_, seen) => {
          if (document.querySelector('[role="menu"]')) return;
          seen.disconnect();
          const at = { bubbles: true, cancelable: true, clientX: 60, clientY: 90, button: 2 };
          document.querySelector('h1')!.dispatchEvent(new MouseEvent('contextmenu', at));
          done();
        }).observe(document.body, { childList: true, subtree: true });
        const escape = { key: 'Escape', bubbles: true, cancelable: true };
        document.activeElement!.dispatchEvent(new KeyboardEvent('keydown', escape));
      }),
  );
  await page.waitForTimeout(300);
  await expect(menu(page, 'This page')).toBeVisible();
});

test('a click right after a quick choice is not lost, and the choice runs once', async ({
  page,
}) => {
  await page.emulateMedia({ reducedMotion: 'no-preference' });
  await page.goto('/commands.html?slow');
  await page.getByRole('button', { name: 'An item' }).click({ button: 'right' });
  const all = await page.evaluate(async () => {
    const status = document.querySelector('[role="status"]')!;
    const all: string[] = [];
    new MutationObserver(() => all.push(status.textContent!)).observe(status, {
      subtree: true,
      characterData: true,
      childList: true,
    });
    const press = (on: Element) => {
      const how = { bubbles: true, cancelable: true, button: 0 };
      on.dispatchEvent(new PointerEvent('pointerdown', how));
      on.dispatchEvent(new PointerEvent('pointerup', how));
      on.dispatchEvent(new MouseEvent('click', how));
    };
    const named = (selector: string, name: string) =>
      [...document.querySelectorAll(selector)].find((e) => e.textContent!.startsWith(name))!;
    press(named('[role="menuitem"]', 'Delete'));
    await new Promise((done) => setTimeout(done, 30));
    press(named('button', 'Press'));
    await new Promise((done) => setTimeout(done, 1000));
    return all;
  });
  // The choice waits for the menu to go, which can take longer than the click.
  expect(all.sort()).toEqual(['Ran delete', 'Ran pressed']);
  await expect(page.getByRole('menu')).toHaveCount(0);
});

test('one element shows the menu of what was pressed, and says where the keys open it', async ({
  page,
}) => {
  await page.getByRole('img', { name: 'Shape two' }).click({ button: 'right' });
  await page.getByRole('menuitem', { name: 'Fill two' }).click();
  await ran(page, 'fill two');
  const one = page.getByRole('img', { name: 'Shape one' });
  await one.focus();
  await page.keyboard.press('Shift+F10');
  await expect(page.getByRole('menuitem', { name: 'Fill one' })).toBeVisible();
  // The menu is drawn off the screen for a moment, before it has its place.
  await expect(async () => {
    const box = (await menu(page, 'Shape one').boundingBox())!;
    expect(Math.abs(box.x - 500)).toBeLessThan(8);
    expect(Math.abs(box.y - 300)).toBeLessThan(8);
  }).toPass({ timeout: 5000 });
  await page.keyboard.press('Escape');
  await expect(one).toBeFocused();
});

test('a choice that is on has a tick', async ({ page }) => {
  const heading = page.getByRole('heading', { name: 'Commands' });
  const grid = page.getByRole('menuitemcheckbox', { name: 'Show the grid' });
  await heading.click({ button: 'right' });
  await expect(grid).toBeChecked();
  await grid.click();
  await heading.click({ button: 'right' });
  await expect(grid).not.toBeChecked();
});

test('a menu that is off leaves the page its own', async ({ page }) => {
  await page.getByTestId('off').click({ button: 'right' });
  await expect(page.getByRole('menu', { name: 'This page' })).toBeVisible();
});

test("where typing only starts, the keys and the menu are the canvas's", async ({ page }) => {
  const catches = page.getByTestId('catches');
  await catches.focus();
  await page.keyboard.press('Alt+c');
  await ran(page, 'copy');
  await catches.click({ button: 'right' });
  await expect(page.getByRole('menu', { name: 'This page' })).toBeVisible();
});

test('beside picked words the page still has its menu', async ({ page }) => {
  await page.locator('h1').dblclick();
  await page.locator('main').click({ button: 'right', position: { x: 700, y: 20 } });
  await expect(menu(page, 'This page')).toBeVisible();
});

test('a slider keeps its own keys and leaves the others to the page', async ({ page }) => {
  await page.getByRole('slider', { name: 'A slider' }).focus();
  await page.keyboard.press('Control+z');
  await ran(page, 'undo');
});

test('the sheet opened from a menu gives the focus back to its button, and holds the keys', async ({
  page,
}) => {
  const help = page.getByRole('button', { name: 'Help' });
  await help.click();
  await page.getByRole('menuitem', { name: 'Every key' }).click();
  await expect(page.getByRole('dialog')).toBeVisible();
  await page.evaluate(() => (document.activeElement as HTMLElement).blur());
  await page.keyboard.press('Alt+c');
  await ran(page, 'nothing');
  await page.keyboard.press('Escape');
  await expect(page.getByRole('dialog')).toHaveCount(0);
  await expect(help).toBeFocused();
});

test('a dropdown of commands has ticks and submenus, and gives the focus back before it runs one', async ({
  page,
}) => {
  const view = page.getByRole('button', { name: 'View' });
  await view.click();
  const grid = page.getByRole('menuitemcheckbox', { name: 'Show the grid' });
  await expect(grid).toBeChecked();
  await grid.click();
  await view.click();
  await expect(grid).not.toBeChecked();
  await page.getByRole('menuitem', { name: 'Shape' }).press('ArrowRight');
  await page.getByRole('menuitem', { name: 'Copy' }).press('Enter');
  await ran(page, 'copy');
  await expect(view).toBeFocused();
  // One that opens a dialog, which gives the focus back to the button too.
  await view.click();
  await page.getByRole('menuitem', { name: 'Keyboard shortcuts' }).click();
  await expect(page.getByRole('dialog')).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(view).toBeFocused();
});

test('a press outside a dialog in the page closes it, and one inside does not', async ({
  page,
}) => {
  const dialog = page.getByRole('dialog');
  for (const keys of ['Control+k', 'Control+/']) {
    await page.keyboard.press(keys);
    await expect(dialog).toBeVisible();
    await dialog.click({ position: { x: 20, y: 20 } });
    await expect(dialog).toBeVisible();
    await page.mouse.click(5, 5);
    await expect(dialog).toHaveCount(0);
  }
});

test('the command menu finds, runs and gives the focus back', async ({ page }) => {
  const item = page.getByRole('button', { name: 'An item' });
  const first = page.locator('.dc-command-item[data-selected="true"]');
  await item.focus();
  await page.keyboard.press('Control+k');
  await expect(page.getByRole('option', { name: 'Redo' })).toHaveAttribute('aria-disabled', 'true');
  await expect(page.getByRole('option', { name: /^Show the grid.*on$/ })).toBeVisible();
  await page.keyboard.type('und');
  await expect(first).toContainText('Undo');
  await page.keyboard.press('Enter');
  await ran(page, 'undo');
  await expect(item).toBeFocused();
  await page.keyboard.press('Control+k');
  await expect(page.getByRole('combobox')).toHaveValue('');
  // What has no key and is not listed is found by typing.
  await expect(page.getByRole('option', { name: 'Pie chart' })).toHaveCount(0);
  await page.keyboard.type('pie');
  await page.keyboard.press('Enter');
  await ran(page, 'pie');
  // It opens on its first line, not on the one that was chosen last.
  await page.keyboard.press('Control+k');
  const top = await first.textContent();
  await page.keyboard.press('ArrowDown');
  await page.keyboard.press('ArrowDown');
  await expect(first).not.toHaveText(top!);
  await page.keyboard.press('Escape');
  await expect(page.getByRole('dialog')).toHaveCount(0);
  await expect(item).toBeFocused();
  await page.keyboard.press('Control+k');
  await expect(first).toHaveText(top!);
  await page.keyboard.type('nothing like it');
  await expect(page.getByText('No commands match.')).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(page.getByRole('dialog')).toHaveCount(0);
  await expect(item).toBeFocused();
  // What no command does can go to the AI.
  await page.keyboard.press('Control+k');
  await page.keyboard.type('lock it');
  await expect(page.getByText('No commands match.')).toBeVisible();
  await expect(first).toContainText('Ask AI: “lock it”');
  await page.keyboard.press('Enter');
  await ran(page, 'ask lock it');
});

test.describe('by touch', () => {
  test.use({ hasTouch: true });
  test('a long press opens one menu, of the thing or of the page', async ({ page }) => {
    const hold = async (on: string, wobble = 0) => {
      await page.locator(on).evaluate(async (el, wobble) => {
        const box = el.getBoundingClientRect();
        const how = {
          bubbles: true,
          cancelable: true,
          pointerType: 'touch',
          clientX: box.x + 5,
          clientY: box.y + 5,
        };
        el.dispatchEvent(new PointerEvent('pointerdown', how));
        el.dispatchEvent(
          new PointerEvent('pointermove', { ...how, clientX: how.clientX + wobble }),
        );
        await new Promise((done) => setTimeout(done, 800));
        el.dispatchEvent(new PointerEvent('pointerup', how));
      }, wobble);
    };
    // A finger wobbles where it rests, and a drag is not a long press.
    await hold('[data-shape="two"]', 30);
    await expect(page.getByRole('menu')).toHaveCount(0);
    // A small move of a slider is not one either.
    await hold('input[aria-label="A slider"]', 6);
    await expect(page.getByRole('menu')).toHaveCount(0);
    await hold('[data-shape="two"]', 8);
    await expect(menu(page, 'Shape two')).toBeVisible();
    await page.keyboard.press('Escape');
    await hold('[data-shape="two"]');
    await expect(menu(page, 'Shape two')).toBeVisible();
    await expect(page.getByRole('menu')).toHaveCount(1);
    await page.keyboard.press('Escape');
    await hold('h1');
    await expect(menu(page, 'This page')).toBeVisible();
    await page.keyboard.press('Escape');
    await hold('input[aria-label="A field"]');
    await expect(page.getByRole('menu')).toHaveCount(0);
  });

  test('a tap outside the command menu closes it, and a long press in it opens no menu', async ({
    page,
  }) => {
    await page.keyboard.press('Control+k');
    const dialog = page.getByRole('dialog', { name: 'Command menu' });
    // It hears of presses a moment after it has the focus. One from before that would hide the next.
    await expect(dialog.getByRole('combobox')).toBeFocused();
    await page.evaluate(() => new Promise((done) => setTimeout(done)));
    await page
      .locator('.dc-command-group [cmdk-group-heading]')
      .first()
      .evaluate(async (el) => {
        const { x, y } = el.getBoundingClientRect();
        const how = { pointerId: 1, pointerType: 'touch', isPrimary: true, bubbles: true };
        el.dispatchEvent(new PointerEvent('pointerdown', { ...how, clientX: x, clientY: y }));
        await new Promise((done) => setTimeout(done, 800));
        el.dispatchEvent(new PointerEvent('pointerup', { ...how, clientX: x, clientY: y }));
      });
    await expect(page.getByRole('menu')).toHaveCount(0);
    await expect(dialog).toBeVisible();
    await page.touchscreen.tap(5, 5);
    await expect(dialog).toHaveCount(0);
  });

  test('a long press opens the menu of a thing that keeps the press for a drag', async ({
    page,
  }) => {
    const two = page.locator('[data-shape="two"]');
    await two.evaluate((el) => {
      el.addEventListener('pointerdown', (e) => e.stopPropagation());
      el.addEventListener('pointercancel', () => (el.dataset.let = 'go'));
    });
    /** Rests a finger, with a second one or a move of the first in between. */
    const rest = (then?: 'second' | 'move') =>
      two.evaluate(async (el, then) => {
        const box = el.getBoundingClientRect();
        const at = { clientX: box.x + 5, clientY: box.y + 5 };
        const how = { ...at, bubbles: true, cancelable: true, pointerType: 'touch', pointerId: 7 };
        const wait = (ms: number) => new Promise((done) => setTimeout(done, ms));
        el.dispatchEvent(new PointerEvent('pointerdown', { ...how, isPrimary: true }));
        await wait(300);
        if (then === 'second')
          el.dispatchEvent(new PointerEvent('pointerdown', { ...how, pointerId: 8 }));
        if (then === 'move')
          el.dispatchEvent(new PointerEvent('pointermove', { ...how, clientX: at.clientX + 30 }));
        await wait(600);
        if (then === 'second')
          el.dispatchEvent(new PointerEvent('pointerup', { ...how, pointerId: 8 }));
        el.dispatchEvent(new PointerEvent('pointerup', { ...how, isPrimary: true }));
      }, then);
    await rest('second');
    await rest('move');
    await expect(page.getByRole('menu')).toHaveCount(0);
    await expect(two).not.toHaveAttribute('data-let');
    await rest();
    await expect(menu(page, 'Shape two')).toBeVisible();
    await expect(page.getByRole('menu')).toHaveCount(1);
    // What was following the finger heard that it is over.
    await expect(two).toHaveAttribute('data-let', 'go');
  });

  test('the browser may ask for the menu itself, and the drag still ends', async ({ page }) => {
    const two = page.locator('[data-shape="two"]');
    await two.evaluate((el) => {
      el.addEventListener('pointerdown', (e) => e.stopPropagation());
      el.addEventListener('pointercancel', () => (el.dataset.let = 'go'));
      const how = { bubbles: true, cancelable: true, clientX: 20, clientY: 20 };
      const touch = { ...how, pointerType: 'touch', pointerId: 7, isPrimary: true };
      el.dispatchEvent(new PointerEvent('pointerdown', touch));
      el.dispatchEvent(new MouseEvent('contextmenu', { ...how, button: 2 }));
    });
    await expect(menu(page, 'Shape two')).toBeVisible();
    await expect(two).toHaveAttribute('data-let', 'go');
  });

  test('two fingers that rest open no menu, wherever the first one is', async ({ page }) => {
    await page.locator('[data-shape="two"]').evaluate(async (el) => {
      el.addEventListener('pointerdown', (e) => e.stopPropagation());
      const how = { bubbles: true, cancelable: true, pointerType: 'touch' };
      const first = new PointerEvent('pointerdown', { ...how, pointerId: 7, isPrimary: true });
      document.documentElement.dispatchEvent(first);
      el.dispatchEvent(new PointerEvent('pointerdown', { ...how, pointerId: 8 }));
      await new Promise((done) => setTimeout(done, 900));
      for (const pointerId of [7, 8])
        el.dispatchEvent(new PointerEvent('pointerup', { ...how, pointerId }));
    });
    await expect(page.getByRole('menu')).toHaveCount(0);
    // The mouse opens it right after.
    await page.locator('[data-shape="two"]').click({ button: 'right' });
    await expect(menu(page, 'Shape two')).toBeVisible();
  });
});

for (const theme of THEMES)
  test(`the menu and the sheet of keys pass axe in the ${theme} theme`, async ({ page }) => {
    await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
    const check = async () => {
      const { violations } = await new AxeBuilder({ page })
        .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
        .analyze();
      expect(violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target).join()}`)).toEqual([]);
    };
    await page.getByRole('button', { name: 'An item' }).click({ button: 'right' });
    await expect(menu(page, 'This item')).toBeVisible();
    await check();
    await page.keyboard.press('Escape');
    const item = page.getByRole('button', { name: 'An item' });
    await item.focus();
    await page.keyboard.press('Control+/');
    const sheet = page.getByRole('dialog', { name: 'Keyboard shortcuts' });
    await expect(sheet).toBeVisible();
    await expect(sheet.getByText('Let go')).toBeVisible();
    await expect(sheet.getByText('---', { exact: true })).toBeVisible();
    await check();
    await page.keyboard.press('Escape');
    await expect(sheet).toHaveCount(0);
    await expect(item).toBeFocused();
    await page.keyboard.press('Control+k');
    await expect(page.getByRole('dialog', { name: 'Command menu' })).toBeVisible();
    await check();
  });

test('with forced colors, lines show the menu and what has the keys', async ({ page }) => {
  await page.emulateMedia({ forcedColors: 'active', reducedMotion: 'reduce' });
  await page.getByRole('button', { name: 'An item' }).click({ button: 'right' });
  await page.keyboard.press('ArrowDown');
  await page.keyboard.press('ArrowDown');
  await expect(menu(page, 'This item')).toHaveCSS('border-style', 'solid');
  await expect(page.getByRole('menuitem', { name: 'Order' })).toHaveCSS('outline-style', 'solid');
  await expect(page.getByRole('menuitem', { name: 'Copy' })).toHaveCSS('outline-style', 'none');
  await page.keyboard.press('Escape');
  await expect(page.getByRole('menu')).toHaveCount(0);
  await page.keyboard.press('Control+k');
  await page.keyboard.press('ArrowDown');
  const on = page.locator('.dc-command-item[data-selected="true"]');
  await expect(on).toHaveCSS('outline-style', 'solid');
});

test('a choice from a menu with the mouse leaves no tooltip, and Tab still brings it', async ({
  page,
}) => {
  const view = page.getByRole('button', { name: 'View', exact: true });
  await view.click();
  await page.getByRole('menu').getByText('Show the grid').click();
  await expect(page.getByRole('menu')).toHaveCount(0);
  await expect(view).toBeFocused();
  await page.waitForTimeout(700);
  await expect(page.getByRole('tooltip')).toHaveCount(0);
  await page.keyboard.press('Tab');
  await page.keyboard.press('Shift+Tab');
  await expect(view).toBeFocused();
  await expect(page.getByRole('tooltip')).toHaveText(/View/);
});
