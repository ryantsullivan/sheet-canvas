import { readFile } from 'node:fs/promises';
import AxeBuilder from '@axe-core/playwright';
import { expect, test, type Page } from '@playwright/test';
import { THEMES } from './harness';

const POSTER =
  '<svg xmlns="http://www.w3.org/2000/svg" width="320" height="180"><rect width="320" height="180" fill="#336699"/></svg>';

// The harness asks for less motion, under which a clip never begins by itself.
test.use({ contextOptions: { reducedMotion: 'no-preference' } });

/** Opens the clip, with the files of the versions that are there. */
async function open(page: Page, there: string[]) {
  const film = await readFile(new URL('./fixtures/clip.webm', import.meta.url));
  await page.route('**/api/motion/**', async (route) => {
    const [version, name] = new URL(route.request().url()).pathname.split('/').slice(-2);
    if (name === 'poster.svg') {
      return route.fulfill({ contentType: 'image/svg+xml', body: POSTER });
    }
    if (!there.includes(version!)) return route.fulfill({ status: 404 });
    if (name === 'clip.webm') {
      // In parts, as the engine serves it, or a browser cannot go to a moment of it.
      const asked = /bytes=(\d+)-/.exec((await route.request().headerValue('range')) ?? '');
      const from = Number(asked?.[1] ?? 0);
      return route.fulfill({
        status: asked ? 206 : 200,
        contentType: 'video/webm',
        headers: {
          'accept-ranges': 'bytes',
          ...(asked && { 'content-range': `bytes ${from}-${film.length - 1}/${film.length}` }),
        },
        body: film.subarray(from),
      });
    }
    if (name!.endsWith('.vtt')) {
      const body = 'WEBVTT\n\n00:00.000 --> 00:02.000\nFifteen days.\n';
      return route.fulfill({ contentType: 'text/vtt', body });
    }
    // Without an MP4 the player has to go on to the next format.
    return route.fulfill({ status: 404 });
  });
  await page.goto('/video.html');
}

const at = (page: Page) =>
  page.locator('video').evaluate((video: HTMLVideoElement) => ({
    paused: video.paused,
    src: video.currentSrc.split('/').slice(-2).join('/'),
    captions: [...video.textTracks].filter((t) => t.mode === 'hidden').map((t) => t.language),
  }));

test('a clip plays with captions in the language of the reader, and stops', async ({ page }) => {
  await open(page, ['v1']);
  await expect(page.getByRole('figure', { name: 'Access on day one' })).toBeVisible();
  expect((await at(page)).paused).toBe(true);
  await page.getByRole('button', { name: 'Show the slide' }).click();
  await expect
    .poll(() => at(page))
    .toEqual({ paused: false, src: 'v1/clip.webm', captions: ['en'] });
  await page.getByRole('button', { name: 'Show the slide' }).click();
  await expect.poll(async () => (await at(page)).paused).toBe(true);
  await page.getByText('Transcript').click();
  await expect(page.getByText('Day one.')).toBeVisible();
});

test('a clip is played, paused, gone through and captioned with its own controls', async ({
  page,
}) => {
  await open(page, ['v1']);
  await page.locator('.dc-video-frame').hover();
  await page.getByRole('button', { name: 'Play', exact: true }).click();
  await expect(page.locator('.dc-video-caption')).toHaveText('Fifteen days.');
  await page.locator('.dc-video-frame').hover();
  await page.getByRole('button', { name: 'Pause' }).click();
  expect((await at(page)).paused).toBe(true);
  const place = page.getByRole('slider', { name: 'Place in the clip' });
  await place.press('Home');
  await expect(place).toHaveAttribute('aria-valuetext', /^0:00 of/);
  await place.press('ArrowRight');
  await expect(place).toHaveAttribute('aria-valuetext', /^0:01 of/);
  await page.getByRole('combobox', { name: 'Captions' }).selectOption('');
  await expect(page.locator('.dc-video-caption')).toHaveCount(0);
  await page.locator('video').click({ position: { x: 20, y: 20 } });
  await expect.poll(async () => (await at(page)).paused).toBe(false);
  await page.locator('.dc-video-frame').hover();
  await page.getByRole('button', { name: 'Full screen' }).click();
  await expect(page.getByRole('button', { name: 'Leave full screen' })).toBeVisible();
});

test('where the list of captions has no room, a button goes through the languages', async ({
  page,
}) => {
  await open(page, ['v1']);
  await page.locator('main').evaluate((main) => (main.style.width = '300px'));
  await page.locator('.dc-video-frame').hover();
  await expect(page.getByRole('combobox', { name: 'Captions' })).toBeHidden();
  await page.getByRole('button', { name: 'Captions: English' }).click();
  await page.getByRole('button', { name: 'Captions: off' }).click();
  await expect(page.getByRole('button', { name: 'Captions: Dansk' })).toBeVisible();
  expect((await at(page)).captions).toEqual(['da']);
});

test('where only the video can fill the screen, it does once it is known', async ({ page }) => {
  await page.addInitScript(() => {
    Object.defineProperty(document, 'fullscreenEnabled', { get: () => false });
    Object.assign(HTMLVideoElement.prototype, {
      webkitSupportsFullscreen: true,
      webkitEnterFullscreen(this: HTMLVideoElement) {
        if (!this.readyState) throw new Error('InvalidStateError');
        this.dataset.full = 'yes';
      },
    });
  });
  await open(page, ['v1']);
  await page.locator('.dc-video-frame').hover();
  await page.getByRole('button', { name: 'Full screen' }).click();
  await expect(page.locator('video')).toHaveAttribute('data-full', 'yes');
});

test('the controls stay while the pointer rests on them', async ({ page }) => {
  await open(page, ['v1']);
  await page.locator('video').evaluate((video: HTMLVideoElement) => (video.loop = true));
  await page.locator('.dc-video-frame').hover();
  await page.getByRole('button', { name: 'Play', exact: true }).click();
  await page.getByRole('button', { name: 'Pause' }).evaluate((it: HTMLElement) => it.blur());
  await page.getByRole('slider', { name: 'Place in the clip' }).hover();
  await page.waitForTimeout(3000);
  await expect(page.locator('.dc-video-bar')).toHaveCSS('opacity', '1');
  await page.locator('video').hover({ position: { x: 20, y: 20 } });
  await expect(page.locator('.dc-video-bar')).toHaveCSS('opacity', '0');
});

test.describe('by touch', () => {
  test.use({ hasTouch: true });
  test('a finger on a clip plays it, wakes its controls, and then pauses it', async ({ page }) => {
    await open(page, ['v1']);
    await page.locator('video').evaluate((video: HTMLVideoElement) => (video.loop = true));
    const box = (await page.locator('.dc-video-frame').boundingBox())!;
    const tap = (up: number) =>
      page.touchscreen.tap(box.x + box.width / 2, box.y + box.height - up);
    // Where the controls are going to be, which are not there yet.
    await tap(20);
    await expect.poll(async () => (await at(page)).paused).toBe(false);
    const bar = page.locator('.dc-video-bar');
    await expect(bar).toHaveCSS('opacity', '0', { timeout: 6000 });
    await tap(120);
    await expect(bar).toHaveCSS('opacity', '1');
    expect((await at(page)).paused).toBe(false);
    await tap(120);
    await expect.poll(async () => (await at(page)).paused).toBe(true);
  });
});

test('a newer version is offered, and shown once someone accepts it', async ({ page }) => {
  await open(page, ['v1', 'v2']);
  await expect(page.getByText('A newer version of this clip is available.')).toBeVisible();
  await page.getByRole('button', { name: 'Update', exact: true }).click();
  await expect(page.getByRole('button', { name: 'Update', exact: true })).toHaveCount(0);
  await page.getByRole('button', { name: 'Show the slide' }).click();
  await expect.poll(async () => (await at(page)).src).toBe('v2/clip.webm');
});

test('accepting a newer version keeps the place of the keyboard', async ({ page }) => {
  await open(page, ['v1', 'v2']);
  await page.getByRole('button', { name: 'Update', exact: true }).press('Enter');
  await expect(page.getByRole('button', { name: /^(Play|Pause)$/ })).toBeFocused();
});

test('a clip waits for a press when the reader wants less motion', async ({ page }) => {
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await open(page, ['v1']);
  await page.getByRole('button', { name: 'Show the slide' }).click();
  await page.waitForTimeout(300);
  expect((await at(page)).paused).toBe(true);
});

test('a clip whose files were away for a moment can be tried again', async ({ page }) => {
  const there: string[] = [];
  await open(page, there);
  await page.getByRole('button', { name: 'Show the slide' }).click();
  await expect(page.getByRole('status')).toBeVisible();
  there.push('v1');
  await page.getByRole('button', { name: 'Try again' }).press('Enter');
  await expect(page.getByRole('button', { name: /^(Play|Pause)$/ })).toBeFocused();
  await expect.poll(async () => (await at(page)).paused).toBe(false);
});

test('an update that did not take leaves the keyboard alone later', async ({ page }) => {
  await open(page, ['v1', 'v2']);
  await page.getByRole('button', { name: 'Go offline' }).click();
  await page.getByRole('button', { name: 'Update', exact: true }).click();
  await page.getByRole('button', { name: 'Update as someone else' }).click();
  await page.getByLabel('A note').focus();
  await expect(page.getByRole('button', { name: 'Update', exact: true })).toBeHidden();
  await expect(page.getByLabel('A note')).toBeFocused();
});

test('a clip that broke does not start its next version by itself', async ({ page }) => {
  await open(page, ['v2']);
  // It is played by hand, and none of its files are there.
  await page.getByRole('button', { name: 'Play', exact: true }).focus();
  await page.locator('video').evaluate((video: HTMLVideoElement) => {
    video.dispatchEvent(new Event('error'));
  });
  await expect(page.getByRole('button', { name: 'Try again' })).toBeFocused();
  await page.getByRole('button', { name: 'Update', exact: true }).click();
  await expect(page.getByRole('button', { name: /^(Play|Pause)$/ })).toBeFocused();
  await page.waitForTimeout(300);
  expect((await at(page)).paused).toBe(true);
});

test('a clip whose files are gone shows its poster and says so', async ({ page }) => {
  await open(page, ['v2']);
  await page.getByRole('button', { name: 'Show the slide' }).click();
  await expect(page.getByRole('status')).toHaveText('This clip cannot be played here.');
  await expect(page.locator('.dc-video-gone img')).toBeVisible();
  // Another version starts afresh.
  await page.getByRole('button', { name: 'Update', exact: true }).click();
  await expect.poll(async () => (await at(page)).paused).toBe(false);
});

for (const theme of THEMES) {
  test(`a clip has no accessibility problems in ${theme}`, async ({ page }) => {
    await page.emulateMedia({ colorScheme: theme });
    await open(page, ['v1']);
    const { violations } = await new AxeBuilder({ page }).analyze();
    expect(violations).toEqual([]);
    await page.locator('.dc-video-frame').hover();
    await page.getByRole('button', { name: 'Play', exact: true }).click();
    await expect(page.locator('.dc-video-caption')).toBeVisible();
    await page.locator('.dc-video-frame').hover();
    await page.getByRole('button', { name: 'Pause' }).click();
    expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
    if (process.env.SHOTS)
      await page.screenshot({ path: `${process.env.SHOTS}/video-${theme}.png` });
  });
}

test('a format that breaks while it plays gives way to the next', async ({ page }) => {
  await open(page, ['v1']);
  // All is whole but the third frame, so it is chosen and then breaks.
  const broken = await readFile(new URL('./fixtures/clip.webm', import.meta.url));
  broken.fill(0xff, 558, 576);
  await page.route('**/clip.mp4', (route) =>
    route.fulfill({ contentType: 'video/webm', body: broken }),
  );
  await page.getByRole('button', { name: 'Show the slide' }).click();
  await expect.poll(() => at(page)).toMatchObject({ paused: false, src: 'v1/clip.webm' });
});

test('captions follow the order of the languages that the reader has', async ({ browser }) => {
  const context = await browser.newContext({ locale: 'en-US' });
  const page = await context.newPage();
  await page.addInitScript(() =>
    Object.defineProperty(navigator, 'languages', { get: () => ['en-US', 'da'] }),
  );
  await open(page, ['v1']);
  await expect.poll(async () => (await at(page)).captions).toEqual(['en']);
  await context.close();
});
