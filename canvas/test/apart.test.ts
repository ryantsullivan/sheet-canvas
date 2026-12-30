// Work that is done while the engine is away, when the module that holds it stops as well.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import * as Y from 'yjs';
import type { LiveWorkbook as Live } from '../src/live/LiveWorkbook';

/** What each module was asked, the last module last, and which calls stop it. */
const modules: string[][] = [];
let stopsAt: (op: string) => boolean = () => false;
let waiting: Uint8Array[] = [];
/** What the browser keeps for the next page. */
const kept = new Map<string, string>();
const providers: { doc: Y.Doc; tell: (event: string, about: unknown) => void }[] = [];

vi.mock('../src/live/module', () => {
  class Stopped extends Error {}
  class Refused extends Error {}
  const start = () => {
    const asked: string[] = [];
    modules.push(asked);
    const isFirst = modules.length === 1;
    const does = <T>(op: string, answer: T): T => {
      asked.push(op);
      if (stopsAt(op)) throw new Stopped();
      return answer;
    };
    return {
      ask: (op: string) => {
        if (op === 'workbook')
          return does(op, { name: 'Plan', sheets: [], formats: {}, kit: null });
        // Only the first one knows what the person did.
        return does(op, op.startsWith('uns') ? (isFirst ? ['an edit'] : []) : null);
      },
      receive: () => does('receive', true),
      restart: () => does('restart', { cells: [], others: false, unplaced: 0 }),
      send: () => waiting.shift() ?? null,
    };
  };
  return { Stopped, Refused, start };
});
vi.mock('y-websocket', () => ({
  WebsocketProvider: class {
    heard = new Map<string, (about: unknown) => void>();
    awareness = {
      setLocalState: () => {},
      setLocalStateField: () => {},
      getStates: () => new Map(),
      on: () => {},
    };
    constructor(_: string, __: string, doc: Y.Doc) {
      providers.push({ doc, tell: (event, about) => this.heard.get(event)?.(about) });
    }
    on(event: string, listener: (about: unknown) => void) {
      this.heard.set(event, listener);
    }
    destroy() {}
  },
}));

const typed = () => {
  const doc = new Y.Doc();
  doc.getMap('cells').set('a', 1);
  return Y.encodeStateAsUpdate(doc);
};
const sync = () => {
  const { doc, tell } = providers.at(-1)!;
  doc.getMap('cells').set('there', 1);
  tell('sync', true);
};

describe('a workbook without its engine', () => {
  let book: Live;
  beforeEach(async () => {
    vi.stubGlobal('location', { protocol: 'http:', host: 'canvas.example' });
    vi.stubGlobal('addEventListener', () => {});
    vi.stubGlobal('removeEventListener', () => {});
    vi.stubGlobal('localStorage', {
      getItem: (key: string) => kept.get(key) ?? null,
      setItem: (key: string, text: string) => kept.set(key, text),
      removeItem: (key: string) => kept.delete(key),
    });
    kept.clear();
    modules.length = providers.length = 0;
    [stopsAt, waiting] = [() => false, []];
    const { LiveWorkbook } = await import('../src/live/LiveWorkbook');
    book = new LiveWorkbook('plan.sheet', { take: () => ({}), hasExtra: false } as never);
    sync();
    providers.at(-1)!.tell('status', { status: 'disconnected' });
    expect(book.getState().connection).toBe('offline');
  });
  afterEach(() => {
    book.destroy();
    vi.unstubAllGlobals();
  });

  it('tells a new module that the connection is gone', () => {
    let once = true;
    stopsAt = (op) => op === 'together' && once && !(once = false);
    book.applyTogether([]);
    expect(modules.at(-1)!.slice(0, 2)).toEqual(['restart', 'lost']);
  });

  it('keeps the last edits for the next page, also when the module stops after that', () => {
    const { until } = JSON.parse([...kept.values()][0]!) as { until: number };
    expect(until).toBeGreaterThan(Date.now());
    stopsAt = (op) => op === 'together';
    book.applyTogether([]);
    // As when the page closes.
    (book as unknown as { keep: () => void }).keep();
    expect([...kept.values()].join()).toContain('an edit');
  });

  it('says that work is lost when the module stops while it does it again', () => {
    waiting = [typed()];
    book.applyTogether([]);
    expect(book.getState().unsent).toBe(true);
    let once = true;
    stopsAt = (op) => op === 'restart' && once && !(once = false);
    sync();
    expect(book.getState()).toMatchObject({ connection: 'connected', unsent: false });
    expect(book.getState().refused).toContain('could not be kept');
  });
});
