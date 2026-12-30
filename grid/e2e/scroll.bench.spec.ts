import { expect, test } from '@playwright/test';
import { open } from './helpers';

// Run with `pnpm --filter @sheet-canvas/grid bench`, on a machine doing nothing else. It is not part of
// CI, where a shared machine without a graphics card would measure the machine. The target is 60 frames
// a second; the check is on what the grid itself controls, its own time in each frame.
declare global {
  interface Window {
    drawing: number;
  }
}

const SCREENS = [
  ['laptop', { width: 1440, height: 900 }, 2],
  ['large monitor', { width: 2560, height: 1440 }, 1],
] as const;
/** Pixels to a frame: a quick turn of the wheel, and the whole sheet in seven seconds. */
const SPEEDS = { wheel: 60, flick: 6000 };

for (const [name, viewport, scale] of SCREENS)
  test.describe(name, () => {
    test.use({ viewport, deviceScaleFactor: scale });
    for (const [speed, pixels] of Object.entries(SPEEDS))
      test(`${name}, ${speed} @bench`, async ({ page }) => {
        // Times every callback that draws, which is where the grid does all of its work.
        await page.addInitScript(() => {
          const own = window.requestAnimationFrame.bind(window);
          window.drawing = 0;
          window.requestAnimationFrame = (callback) =>
            own((now) => {
              const from = performance.now();
              callback(now);
              window.drawing += performance.now() - from;
            });
        });
        await open(page, 'sheet=bookings&rows=100000&floats=1');
        await page.waitForTimeout(500);
        const result = await page.evaluate(async (pixels) => {
          const el = document.querySelector('.sg-scroller')!;
          const frame = () => new Promise<number>((r) => requestAnimationFrame(r));
          const frames: number[] = [];
          const script: number[] = [];
          await frame();
          let before = await frame();
          for (let i = 0; i < 400; i++) {
            window.drawing = 0;
            el.scrollTop += pixels;
            const now = await frame();
            // Scrolling asks for the grid's drawing after this callback, in the same frame.
            await new Promise((r) => setTimeout(r));
            script.push(window.drawing);
            frames.push(now - before);
            before = now;
          }
          const at = (a: number[], q: number) =>
            Number([...a].sort((x, y) => x - y)[Math.floor(a.length * q)]!.toFixed(1));
          return {
            lastRow: Math.round(el.scrollTop / 24),
            framesPerSecond: Number((400_000 / frames.reduce((a, b) => a + b, 0)).toFixed(1)),
            frame: { median: at(frames, 0.5), p95: at(frames, 0.95) },
            script: { median: at(script, 0.5), p95: at(script, 0.95) },
          };
        }, pixels);
        process.stdout.write(`${name}, ${speed}: ${JSON.stringify(result)}\n`);
        expect(result.script.median).toBeLessThan(12);
      });
  });
