import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';
import { ONE_FILE_BUILD, oneFile } from '@canvas/design/view/one-file';
import { withoutUnused } from './vite.offline.config.ts';

// A workbook inside a conversation, as the one file that an app can show: canvas/dist/conversation.html.
export default defineConfig({
  root: 'view',
  base: './',
  plugins: [react(), oneFile({ name: 'conversation.html', styles: withoutUnused })],
  build: { outDir: '../dist', emptyOutDir: false, target: 'es2023', ...ONE_FILE_BUILD },
});
