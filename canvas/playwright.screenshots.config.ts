import { defineConfig } from '@playwright/test';
import live from './playwright.live.config';

// The pictures in the README, taken from the built page on a real engine. `pnpm screenshots`
// builds both and runs this.
export default defineConfig({
  ...live,
  testDir: 'screenshots',
  use: {
    ...live.use,
    viewport: { width: 1440, height: 900 },
    deviceScaleFactor: 2,
    locale: 'en-US',
    timezoneId: 'UTC',
    reducedMotion: 'reduce',
  },
});
