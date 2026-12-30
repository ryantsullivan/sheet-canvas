#!/usr/bin/env node
// @ts-check
/**
 * What is particular to this plugin, for the release and check scripts that all canvases share. Those are in
 * vendor/canvas-design/plugin, and canvas.mjs there lists them:
 *
 *   node scripts/plugin.mjs assemble|check|notices|advisories|names|windows-tests|publish
 */
import { cpSync, existsSync, readFileSync, readdirSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { run } from '../vendor/canvas-design/plugin/canvas.mjs';
import { appears } from '../vendor/canvas-design/plugin/release-check.mjs';

const repo = resolve(import.meta.dirname, '..');

/** Where the engine keeps what is between it and its Claude. @param {string} home */
const stateIn = (home) =>
  join(home, process.platform === 'win32' ? 'state' : '.local/state', 'sheet-canvas');

/** @type {import('../vendor/canvas-design/plugin/canvas.mjs').Canvas} */
export const canvas = {
  repo,
  name: 'sheet-canvas',
  ships: ['kits'],
  needs: ['LICENSE'],
  // For the file of a dashboard, and for a workbook inside a conversation.
  pages: ['offline.html', 'conversation.html'],
  builds: [
    ['sheet-canvas', 'x86_64-unknown-linux-musl'],
    ['sheet-canvas', 'x86_64-pc-windows-gnu'],
    ['sheet-wasm', 'wasm32-wasip1'],
  ],
  licenceOf: { 'alloc-stdlib': 'alloc-no-stdlib' },
  noticesSay: `The source repository also holds test workbooks from the
IronCalc and Apache POI projects, which are not part of the plugin. They are in conformance/fixtures there,
each folder with its own licence.`,
  windowsTests: ['sheet-canvas', 'sheet-source'],
  check: {
    // A workbook in which a request waits.
    prepare: (project) =>
      cpSync(join(repo, 'examples/bike-share.sheet'), join(project, 'demo.sheet'), {
        recursive: true,
      }),
    says: /request from the canvas waits/,
    listeners: (home) => {
      const state = stateIn(home);
      return readdirSync(state).flatMap((project) => {
        const past = join(state, project, 'past');
        return existsSync(past) ? readdirSync(past).map(Number) : [];
      });
    },
    use: async ({ engine, project, home, expect }) => {
      const book = { path: 'check.sheet' };
      await engine.call('new_workbook', { ...book, name: 'Check', sheets: ['Plan'] });
      const { canvas: link, version } = await engine.call('open_workbook', book);
      const page = await fetch(link);
      const has = page.ok && /<script[^>]+src=/.test(await page.text());
      expect(has, 'the installed engine serves the canvas page');
      const blocks = [{ at: 'Plan!A1:A2', values: [[20], ['=A1*2+2']] }];
      await engine.call('write_range', { ...book, version, blocks });
      const { cells } = await engine.call('read_range', { ...book, range: 'Plan!A2' });
      expect(cells.join().includes('42'), 'it calculates');
      const { file } = await engine.call('export', book);
      const start = readFileSync(join(project, file)).subarray(0, 2).toString();
      expect(start === 'PK', 'it exports an Excel file');
      expect(await appears(stateIn(home)), 'it keeps notes for the listener');
    },
  },
};

if (import.meta.main) await run(canvas);
