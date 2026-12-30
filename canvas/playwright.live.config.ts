import { defineConfig } from '@playwright/test';

// The built page against a real engine. First run
// `cargo build -p sheet-canvas --bins --example notes-engine && pnpm canvas`.
export default defineConfig({
  testDir: 'live',
  timeout: 60_000,
  // Each test starts an engine of its own, on its own copy of a workbook.
  fullyParallel: true,
  workers: 2,
  forbidOnly: !!process.env.CI,
  reporter: process.env.CI ? [['list'], ['html', { open: 'never' }]] : 'list',
  use: {
    browserName: 'chromium',
    viewport: { width: 1280, height: 800 },
    launchOptions: process.env.PW_CHROMIUM_PATH
      ? { executablePath: process.env.PW_CHROMIUM_PATH }
      : {},
    trace: 'off',
  },
});
