import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';

// The page that ships with the plugin: `pnpm canvas` builds it into canvas/dist.
export default defineConfig({
  // Another canvas's engine may serve the page, at /k/sheet/.
  base: './',
  plugins: [react()],
  build: {
    outDir: 'dist',
    // Everything the page needs ships with it: fonts, icons and the workbook's own calculation.
    assetsInlineLimit: 0,
  },
});
