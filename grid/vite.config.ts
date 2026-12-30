import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';

// The demo: `pnpm --filter @sheet-canvas/grid demo`, then open http://127.0.0.1:4770/.
export default defineConfig({
  root: 'demo',
  plugins: [react()],
  build: { outDir: '../dist/demo', emptyOutDir: true, assetsInlineLimit: 0 },
  server: { host: '127.0.0.1', port: 4770 },
  preview: { host: '127.0.0.1', port: 4770 },
});
