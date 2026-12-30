// @ts-check
/**
 * Whether the top bar of a canvas is the one that every canvas has. A canvas calls this in a browser test of its
 * own page, and `scripts/suite.mjs` calls it for all of them side by side, so there is one place that says what
 * they share.
 */

/** @typedef {import('@playwright/test').Page} Page */

/**
 * @typedef {object} Bar
 * @property {string[]} [own] the names of the buttons in the place that is the canvas's own
 * @property {boolean} [presents] whether a file can be presented
 * @property {number[]} [widths] the widths of a window in which everything has to fit
 */

/** What the AI is called, as in `src/ai.ts`. This file has no packages, so it cannot take it from there. */
export const AI = 'AI';
const ASK = `Ask ${AI}`;
const UNDO = 'Undo the AI’s last change';

/** @type {[string, string][]} */
const REVIEW = [
  ['Next suggestion', 'Ctrl Alt .'],
  ['Previous suggestion', 'Ctrl Alt ,'],
  ['Accept', 'Ctrl Alt ↵'],
  ['Reject', 'Ctrl Alt Backspace'],
];
const VIEW = ['Theme', 'Command menu', 'Keyboard shortcuts'];

/** @param {string} name */
const plain = (name) =>
  name
    .replace(`${AI}, not listening`, AI)
    .replace(/^Review\b.*$/, 'Review')
    .replace(/^Exporting.*$/, 'Export');

/**
 * The names of the buttons that show in the bar, from left to right.
 * @param {Page} page
 */
const buttons = async (page) => {
  const names = await page
    .locator('.dc-topbar-actions button')
    .evaluateAll((all) =>
      all
        .filter((b) => b.checkVisibility())
        .map((b) => b.getAttribute('aria-label') ?? b.textContent ?? ''),
    );
  return names.map(plain);
};

/**
 * What a menu of the bar has: each entry's words, and its keys apart.
 * @param {Page} page
 * @param {string | RegExp} name
 */
async function entries(page, name) {
  const button = page.locator('.dc-topbar-actions').getByRole('button', { name, exact: true });
  await button.click();
  const menu = page.locator('[role="menu"][data-state="open"]');
  await menu.waitFor();
  const all = await menu.locator('[role^="menuitem"]').evaluateAll((items) =>
    items.map((item) => {
      const keys = [...item.querySelectorAll('kbd')].map((k) => k.textContent).join(' ');
      const words = /** @type {HTMLElement} */ (item.cloneNode(true));
      for (const kbd of words.querySelectorAll('.dc-kbd, kbd')) kbd.remove();
      return {
        name: words.textContent?.trim() ?? '',
        keys: keys.replace('⌘', 'Ctrl').replace('⌥', 'Alt'),
      };
    }),
  );
  await page.keyboard.press('Escape');
  await menu.waitFor({ state: 'detached' });
  return all;
}

/**
 * Every way in which the bar of an open file is not the shared one, in words. None when it is.
 * @param {Page} page a page of the canvas with a file open, that can be edited
 * @param {Bar} [bar]
 */
export async function barProblems(
  page,
  { own = [], presents = false, widths = [1440, 1100, 820, 600, 400] } = {},
) {
  /** @type {string[]} */
  const problems = [];
  await page.setViewportSize({ width: 1600, height: 900 });
  await page.locator('.dc-topbar-actions').waitFor();
  const wanted = [
    ...['Insert', 'Undo', 'Redo', ...own, AI, 'Review', 'More for the review', 'View'],
    ...(presents ? ['Present'] : []),
    'Export',
  ];
  /** @type {string[]} */
  let got = [];
  // The bar unfolds a moment after the window has grown.
  for (let tries = 0; tries < 20; tries++) {
    got = (await buttons(page)).filter((name) => name !== 'More ways to present');
    if (got.join() === wanted.join()) break;
    await page.waitForTimeout(100);
  }
  if (got.join() !== wanted.join())
    problems.push(`The bar has ${got.join(', ')}. It should have ${wanted.join(', ')}.`);

  const ai = (await entries(page, new RegExp(`^${AI}(, |$)`))).map(({ name }) => name);
  if (!ai[0]?.startsWith(ASK))
    problems.push(`The ${AI} menu begins with "${ai[0]}" and not with "${ASK}".`);
  if (!ai.some((name) => name.replace("'", '’').startsWith(UNDO)))
    problems.push(`The ${AI} menu has no "${UNDO}": ${ai.join(', ')}.`);

  const review = await entries(page, 'More for the review');
  REVIEW.forEach(([name, keys], at) => {
    const one = review[at];
    if (!one?.name.startsWith(name) || one.keys !== keys)
      problems.push(
        `The review menu has "${one?.name}" (${one?.keys}) where "${name}" (${keys}) goes.`,
      );
  });

  const view = (await entries(page, 'View')).map(({ name }) => name);
  if (view.slice(-VIEW.length).join() !== VIEW.join())
    problems.push(`The View menu ends with ${view.slice(-VIEW.length).join(', ')}.`);

  for (const width of widths) {
    await page.setViewportSize({ width, height: 900 });
    let over = 0;
    // The bar folds a moment after the window has changed.
    for (let tries = 0; tries < 20; tries++) {
      over = await page
        .locator('.dc-topbar')
        .evaluate((bar) => Math.max(0, bar.scrollWidth - bar.clientWidth));
      if (!over) break;
      await page.waitForTimeout(100);
    }
    if (over) problems.push(`At ${width} pixels the bar is ${over} pixels too wide.`);
    const shown = await buttons(page);
    for (const name of ['Insert', 'Undo', AI, 'Review', ...(presents ? ['Present'] : [])])
      if (!shown.includes(name)) problems.push(`At ${width} pixels the bar has no ${name}.`);
    if (!shown.includes('View') && !shown.includes('More'))
      problems.push(`At ${width} pixels the bar has no View or More.`);
  }
  return problems;
}
