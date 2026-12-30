import { readFileSync } from 'node:fs';
import { gzipSync } from 'node:zlib';
import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';
import { ONE_FILE_BUILD, oneFile } from '@canvas/design/view/one-file';

/** Leaves out the fonts that a workbook has no text in. */
export const withoutUnused = (css: string) =>
  css.replace(/@font-face\s*\{[^}]*(?:Source Serif|JetBrains)[^}]*\}/g, '');

/** Puts the workbook's own calculation into the page. */
function withModule(html: string): string {
  const place = 'id="module">';
  if (!html.includes(place)) throw new Error(`The page has no ${place}.`);
  const wasm = readFileSync(new URL('./src/generated/sheet.wasm', import.meta.url));
  return html.replace(place, () => place + gzipSync(wasm, { level: 9 }).toString('base64'));
}

// A dashboard as one file, for the export tool to put a workbook into: canvas/dist/offline.html.
export default defineConfig({
  root: 'offline',
  base: './',
  plugins: [react(), oneFile({ name: 'offline.html', styles: withoutUnused, page: withModule })],
  build: { outDir: '../dist', emptyOutDir: false, target: 'es2023', ...ONE_FILE_BUILD },
});
