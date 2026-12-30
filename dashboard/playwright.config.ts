import { defineConfig } from '@playwright/test';

export default defineConfig({
  testDir: 'e2e',
  fullyParallel: true,
  forbidOnly: !!process.env.CI,
  reporter: process.env.CI ? [['list'], ['html', { open: 'never' }]] : 'list',
  use: {
    baseURL: 'http://127.0.0.1:4790',
    browserName: 'chromium',
    viewport: { width: 1280, height: 800 },

    launchOptions: process.env.PW_CHROMIUM_PATH
      ? { executablePath: process.env.PW_CHROMIUM_PATH }
      : {},
    trace: 'off',
  },
  webServer: {
    command: 'pnpm run build:demo && pnpm exec vite preview --strictPort',
    url: 'http://127.0.0.1:4790',
    // The first run builds the workbook's own code.
    timeout: 300_000,
    reuseExistingServer: !process.env.CI,
  },
});
