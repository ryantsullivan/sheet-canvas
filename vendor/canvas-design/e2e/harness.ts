/**
 * A reusable screenshot and accessibility harness for a canvas plugin's gallery. Any plugin (doc,
 * deck, sheet) can point it at its own gallery page: each pattern renders as
 * `<section data-pattern="id">`, and the page takes its theme from `?theme=light|dark`.
 *
 *   // playwright.config.ts
 *   export default defineConfig(galleryConfig({ port: 4761, command: 'vite' }));
 *
 *   // e2e/gallery.spec.ts
 *   import { test } from '@playwright/test';
 *   definePatternScreenshots(test, { patterns: ['my-pattern'] });
 *   defineAxeCheck(test);
 */
import AxeBuilder from '@axe-core/playwright';
import {
  devices,
  expect,
  type Page,
  type PlaywrightTestConfig,
  type TestType,
} from '@playwright/test';

export const THEMES = ['light', 'dark'] as const;
export type Theme = (typeof THEMES)[number];

// eslint-disable-next-line @typescript-eslint/no-explicit-any
type AnyTest = TestType<any, any>;

/** Playwright settings every gallery shares: one Chromium, reduced motion, a stable viewport. */
export function galleryConfig({
  port,
  command,
  testDir = './e2e',
  maxDiffPixelRatio = 0.002,
}: {
  port: number;
  /** Starts the gallery's dev server; `--port` and `--strictPort` are added. */
  command: string;
  testDir?: string;
  /**
   * How much of a screenshot may differ from its baseline. Fonts are bundled, so pictures are stable
   * for one browser build (0.2%).
   */
  maxDiffPixelRatio?: number;
}): PlaywrightTestConfig {
  return {
    testDir,
    fullyParallel: true,
    forbidOnly: !!process.env.CI,
    reporter: process.env.CI ? [['list'], ['html', { open: 'never' }]] : 'list',
    // One set of baselines per platform and per place: CI installs a newer Chromium build than local
    // machines carry, and text anti-aliases a little differently between builds. CI's set is written
    // by CI itself (the workflow's update-snapshots run), so neither set needs a loose tolerance.
    snapshotPathTemplate: `{testDir}/__screenshots__/{platform}-${process.env.CI ? 'ci' : 'local'}/{arg}{ext}`,
    expect: { toHaveScreenshot: { maxDiffPixelRatio, animations: 'disabled' } },
    use: {
      baseURL: `http://127.0.0.1:${port}`,
      trace: 'off',
      viewport: { width: 1100, height: 900 },
      contextOptions: { reducedMotion: 'reduce' },
      // Browsers are never downloaded at run time: point PW_CHROMIUM_PATH at an installed Chromium.
      launchOptions: process.env.PW_CHROMIUM_PATH
        ? { executablePath: process.env.PW_CHROMIUM_PATH }
        : {},
    },
    projects: [
      {
        name: 'chromium',
        use: { ...devices['Desktop Chrome'], viewport: { width: 1100, height: 900 } },
      },
    ],
    webServer: {
      command: `${command} --port ${port} --strictPort`,
      url: `http://127.0.0.1:${port}/?theme=light`,
      reuseExistingServer: !process.env.CI,
      stdout: 'ignore',
      stderr: 'pipe',
    },
  };
}

/** Opens the gallery in a theme and waits for the fonts, so screenshots never catch a fallback face. */
export async function openGallery(page: Page, theme: Theme, path = '/'): Promise<void> {
  await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
  await page.goto(`${path}?theme=${theme}`);
  await page.locator('[data-pattern]').first().waitFor();
  await page.evaluate(async () => {
    await document.fonts.ready;
  });
}

/** One screenshot test per pattern and theme: `<pattern>-<theme>.png`. */
export function definePatternScreenshots(
  test: AnyTest,
  { patterns, path = '/' }: { patterns: readonly string[]; path?: string },
): void {
  for (const theme of THEMES) {
    test.describe(`${theme} theme`, () => {
      for (const pattern of patterns) {
        test(`${pattern} looks the same`, async ({ page }) => {
          await openGallery(page, theme, path);
          const section = page.locator(`[data-pattern="${pattern}"]`);
          await expect(section).toHaveCount(1);
          await expect(section).toHaveScreenshot(`${pattern}-${theme}.png`);
        });
      }
    });
  }
}

/** The whole gallery passes axe's WCAG 2.2 A and AA rules in both themes. */
export function defineAxeCheck(test: AnyTest, { path = '/' }: { path?: string } = {}): void {
  for (const theme of THEMES) {
    test(`the gallery has no axe violations in the ${theme} theme`, async ({ page }) => {
      await openGallery(page, theme, path);
      const results = await new AxeBuilder({ page })
        .withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'])
        .analyze();
      const summary = results.violations.map(
        (v) => `${v.id}: ${v.help} (${v.nodes.map((n) => n.target.join(' ')).join(', ')})`,
      );
      expect(summary).toEqual([]);
    });
  }
}
