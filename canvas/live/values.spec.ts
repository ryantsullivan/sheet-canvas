// The page calculates a workbook itself. This puts its values beside the engine's, cell by cell.
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { expect, test } from '@playwright/test';
import type { CellView } from '@sheet-canvas/grid';
import * as Y from 'yjs';
import { WebsocketProvider } from 'y-websocket';
import { instantiate, start, type BookAnswer } from '../src/live/module';
import { Engine } from './engine';

const wasm = join(fileURLToPath(new URL('.', import.meta.url)), '../src/generated/sheet.wasm');

/** The engine takes a socket only from its own page. */
const fromPage = (host: string) =>
  class extends WebSocket {
    constructor(url: string | URL) {
      // Node's own option, which browsers do not have.
      super(url, { headers: { origin: `http://${host}` } } as unknown as string[]);
    }
  };

for (const path of ['bike-share.sheet', 'harbour-kayaks.sheet'])
  test(`the page and the engine show the same values in ${path}`, async () => {
    const engine = await Engine.start(`examples/${path}`);
    try {
      const { canvas } = await engine.tool<{ canvas: string }>('open_workbook', { path });
      const { host, searchParams } = new URL(canvas);
      const doc = new Y.Doc();
      const provider = new WebsocketProvider(`ws://${host}`, 'ws', doc, {
        params: { doc: `sheet:${path}`, token: searchParams.get('token')! },
        disableBc: true,
        WebSocketPolyfill: fromPage(host),
      });
      await new Promise<void>((done) => provider.on('sync', (now: boolean) => now && done()));
      const page = start(await instantiate(await WebAssembly.compile(readFileSync(wasm))), {
        year: 2027,
        dayFirst: false,
        chance: 1,
        calculate: true,
      });
      page.restart(Y.encodeStateAsUpdate(doc));
      provider.destroy();

      let compared = 0;
      for (const { id, name } of page.ask<BookAnswer>('workbook').sheets) {
        const range = { top: 1, left: 1, bottom: 400, right: 60 };
        const cells = page.ask<[number, number, CellView][]>('cells', { sheet: id, range });
        const shown = new Map(cells.map(([row, col, view]) => [`${row},${col}`, view.text]));
        let from: string | undefined;
        do {
          const read: { cells?: string[]; next?: string } = await engine.tool('read_range', {
            path,
            range: name,
            ...(from && { from }),
          });
          for (const line of read.cells ?? []) {
            const said = /^([A-Z]+)(\d+) .* {2}-> (.*?)(?: \(shows (.*)\))?$/.exec(line);
            if (!said) continue;
            const col = [...said[1]!].reduce((n, c) => n * 26 + c.charCodeAt(0) - 64, 0);
            const value = (said[4] ?? said[3]!).replace(/^"(.*)"$/, '$1');
            expect(shown.get(`${said[2]},${col}`), line).toBe(value);
            compared++;
          }
          from = read.next;
        } while (from);
      }
      expect(compared).toBeGreaterThan(20);
    } finally {
      await engine.stop();
    }
  });
