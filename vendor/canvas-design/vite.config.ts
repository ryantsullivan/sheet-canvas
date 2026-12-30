import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';

// The gallery: `pnpm gallery`, then open http://127.0.0.1:4760/.
export default defineConfig({
  root: 'gallery',
  plugins: [react()],
  build: { outDir: '../dist/gallery', emptyOutDir: true, assetsInlineLimit: 0 },
  server: { host: '127.0.0.1', port: 4760 },
});
