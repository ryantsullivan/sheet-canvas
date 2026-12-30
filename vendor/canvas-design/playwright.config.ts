import { defineConfig } from '@playwright/test';
import { galleryConfig } from './e2e/harness';

// The gallery's screenshot and accessibility suite. Baselines live in e2e/__screenshots__; update them
// with `pnpm test:e2e --update-snapshots` after a deliberate visual change.
export default defineConfig(
  galleryConfig({
    port: Number(process.env.GALLERY_PORT ?? 4760),
    command: 'vite',
  }),
);
