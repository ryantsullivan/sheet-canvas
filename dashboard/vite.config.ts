import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';

// The demo: `pnpm --filter @sheet-canvas/dashboard demo`, then open http://127.0.0.1:4790/.
export default defineConfig({
  root: 'demo',
  plugins: [react()],
  build: { outDir: '../dist/demo', emptyOutDir: true, assetsInlineLimit: 0, target: 'es2022' },
  server: { host: '127.0.0.1', port: 4790 },
  preview: { host: '127.0.0.1', port: 4790 },
});
