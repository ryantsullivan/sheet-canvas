import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { CallFailed } from '@canvas/design/view';
import { RemoteBook, type Call } from '../view/RemoteBook';
import { RemoteDashboard, remoteSheet } from '../view/sources';

interface Asked {
  version?: string;
  ask: { op: string }[];
  have: { op: string }[];
  values?: unknown;
}

/** An engine whose answers are the version and what was asked. */
class Engine {
  version = 'v1';
  fails: Error | null = null;
  /** The answers that do not fit any more. */
  leavesOut = (_: { op: string }) => false;
  readonly calls: ({ tool: string } & Asked)[] = [];

  call = (async (tool: string, args: object) => {
    const asked = args as Asked;
    this.calls.push({ tool, ...asked });
    if (this.fails) throw this.fails;
    const one = (ask: { op: string }) =>
      this.leavesOut(ask)
        ? null
        : ask.op === 'bad'
          ? { error: 'There is no such thing.' }
          : { ok: `${ask.op} ${this.version}` };
    return {
      version: this.version,
      ask: asked.ask.map(one),
      ...(asked.version !== this.version && { have: asked.have.map(one) }),
    };
  }) as unknown as Call;
}

const pass = (ms: number) => vi.advanceTimersByTimeAsync(ms);
let engine: Engine;
let book: RemoteBook;
beforeEach(() => {
  vi.useFakeTimers();
  engine = new Engine();
  book = new RemoteBook('a.sheet', engine.call);
});
afterEach(() => {
  book.close();
  vi.useRealTimers();
});

describe('a workbook that is asked through the app', () => {
  it('asks for everything at once, and tells when it is there', async () => {
    const heard = vi.fn();
    book.subscribe(heard);
    expect(book.ask('one', {})).toBeUndefined();
    book.ask('two', {});
    await pass(0);
    expect(engine.calls).toHaveLength(1);
    expect(engine.calls[0]!.ask).toEqual([{ op: 'one' }, { op: 'two' }]);
    expect(heard).toHaveBeenCalledTimes(1);
    expect(book.ask('one', {})).toBe('one v1');
  });

  it('shows the last answer until a new one is there, and all of them change together', async () => {
    const show = () => ['one', 'two'].map((op) => book.ask(op, {}));
    book.subscribe(() => void show());
    show();
    await pass(0);
    await pass(2_000);
    expect(engine.calls.at(-1)).toMatchObject({ version: 'v1', ask: [], have: [{ op: 'one' }, { op: 'two' }] }); // prettier-ignore
    engine.version = 'v2';
    expect(show()).toEqual(['one v1', 'two v1']);
    await pass(2_000);
    expect(show()).toEqual(['one v2', 'two v2']);
  });

  it('asks again for what was left out', async () => {
    const show = () => ['one', 'two'].map((op) => book.ask(op, {}));
    book.subscribe(() => void show());
    engine.leavesOut = ({ op }) => op === 'two' && engine.calls.length === 1;
    show();
    await pass(10);
    expect(engine.calls.map(({ ask }) => ask.length)).toEqual([2, 1]);
    expect(show()).toEqual(['one v1', 'two v1']);
  });

  it('has the last of a family meanwhile, and lets go of the one before', async () => {
    book.ask('chart', { width: 1 }, 'chart a');
    await pass(0);
    expect(book.ask('chart', { width: 2 }, 'chart a')).toBe('chart v1');
    await pass(0);
    expect(engine.calls[1]).toMatchObject({ ask: [{ op: 'chart', width: 2 }], have: [] });
  });

  it('keeps two of a family fresh that are drawn together', async () => {
    const both = () => [book.ask('chart', { w: 7 }, 'chart'), book.ask('chart', { w: 5 }, 'chart')];
    book.subscribe(both);
    both();
    await pass(0);
    expect(engine.calls[0]!.ask).toHaveLength(2);
    engine.version = 'v2';
    await pass(2_000);
    expect(both()).toEqual(['chart v2', 'chart v2']);
    expect(engine.calls.at(-1)!.have.length + engine.calls.at(-1)!.ask.length).toBe(2);
  });

  it('says what the workbook refuses, and goes on', async () => {
    book.ask('bad', {});
    await pass(0);
    expect(() => book.ask('bad', {})).toThrow('There is no such thing.');
    expect(book.getState().problem).toBeNull();
  });

  it('sets filters one after the other, and reads what came of them', async () => {
    book.ask('one', {});
    await pass(0);
    book.choose('board', [['B1', 'North']]);
    book.choose('board', [['B2', true]]);
    engine.version = 'v2';
    await pass(1);
    expect(engine.calls.slice(1, 3)).toMatchObject([
      { tool: 'workbook_view_filter', values: [['B1', 'North']], have: [{ op: 'one' }] },
      { tool: 'workbook_view_filter', values: [['B2', true]] },
    ]);
    expect(book.ask('one', {})).toBe('one v2');
  });

  it('sends only where a dragged slider is now, of what still waits', async () => {
    book.choose('board', [['B1', 1]]);
    for (const n of [2, 3, 4]) book.choose('board', [['B1', n]], true);
    book.choose('board', [['B2', 9]]);
    book.choose('board', [['B2', 8]]);
    await pass(100);
    const sent = engine.calls.map(({ values }) => values).filter(Boolean);
    expect(sent.at(-3)).toEqual([['B1', 4]]);
    // Two clicks are two steps.
    expect(sent.slice(-2)).toEqual([[['B2', 9]], [['B2', 8]]]);
    expect(sent.length).toBeLessThanOrEqual(4);
  });

  it('sets the filters after one that was refused, and still says so', async () => {
    book.ask('board', {});
    await pass(0);
    engine.fails = new CallFailed('There is no such region.', true);
    book.choose('main', [['Region', 'Gone']]);
    vi.advanceTimersByTime(0);
    engine.fails = null;
    book.choose('main', [['Month', 'May']]);
    await pass(0);
    await pass(0);
    expect(engine.calls.at(-1)!.values).toEqual([['Month', 'May']]);
    expect(book.getState()).toMatchObject({ said: 'There is no such region.', problem: null });
    book.choose('main', [['Region', 'River']]);
    expect(book.getState().said).toBeNull();
  });

  it('sets a filter at once, also after failures', async () => {
    book.ask('board', {});
    engine.fails = new Error('gone');
    await pass(30_000);
    engine.fails = null;
    const before = engine.calls.length;
    book.choose('main', [['Region', 'River']]);
    await pass(0);
    expect(engine.calls.slice(before)[0]!.tool).toBe('workbook_view_filter');
    expect(book.getState().problem).toBeNull();
  });

  it('never sets a filter again when nobody knows whether it was set', async () => {
    book.ask('one', {});
    await pass(0);
    engine.fails = new CallFailed('The value is not an option.', true);
    book.choose('board', [['B1', 'Moon']]);
    await pass(0);
    expect(book.getState()).toMatchObject({ said: 'The value is not an option.', problem: null });
    engine.fails = null;
    await pass(2_000);
    expect(engine.calls.map(({ tool }) => tool).slice(1)).toEqual(['workbook_view_filter', 'workbook_view']); // prettier-ignore
    // It stays said until another filter is set.
    expect(book.getState().said).toBe('The value is not an option.');
    book.choose('board', [['B1', 'North']]);
    await pass(0);
    expect(book.getState().said).toBeNull();
  });

  it('waits longer after each failure, keeps what it had, and recovers', async () => {
    book.ask('one', {});
    await pass(0);
    engine.fails = new CallFailed('MCP error -32000');
    await pass(2_000);
    expect(book.getState().problem).toBe('The workbook does not answer.');
    expect(book.ask('one', {})).toBe('one v1');
    const { length } = engine.calls;
    await pass(2_000 + 4_000 + 8_000);
    expect(engine.calls).toHaveLength(length + 3);
    engine.fails = null;
    book.again();
    await pass(0);
    expect(book.getState().problem).toBeNull();
  });

  it('asks seldom when nothing happens, and never while nobody can see it', async () => {
    book.ask('one', {});
    await pass(120_000);
    const { length } = engine.calls;
    await pass(30_000);
    expect(engine.calls).toHaveLength(length + 3);
    book.watch(false);
    await pass(60_000);
    expect(engine.calls.length).toBeLessThanOrEqual(length + 4);
    const hidden = engine.calls.length;
    await pass(60_000);
    expect(engine.calls).toHaveLength(hidden);
    book.watch(true);
    await pass(0);
    expect(engine.calls).toHaveLength(hidden + 1);
  });
});

/** An engine with these answers. */
const answering = (answers: Record<string, (asked: never) => unknown>) =>
  new RemoteBook('a.sheet', (async (_: string, { ask }: Asked) => ({
    version: 'v1',
    ask: ask.map((one) => ({ ok: answers[one.op]!(one as never) })),
  })) as unknown as Call);

it('finds the tile of a trend, and has an empty chart until there is one', async () => {
  const trend = [1, 2];
  const tiles = [{ type: 'kpi', id: 'sales', trend }];
  const book = answering({
    dashboard: () => ({ tiles }),
    spark: ({ tile }: { tile: string }) => `<svg ${tile}>`,
    chart: () => ({ svg: '<svg>' }),
  });
  const board = new RemoteDashboard('board', book);
  expect(board.first()).toBeUndefined();
  expect(board.chart('a', 'light', 300, 200)).toMatchObject({ svg: '', width: 300, spots: [] });
  await pass(0);
  expect(board.board({})).toEqual({ tiles });
  expect(board.chart('a', 'light', 300, 200).svg).toBe('<svg>');
  expect(board.spark(trend, 'light', 100, 20)).toBeNull();
  await pass(0);
  expect(board.spark(trend, 'light', 100, 20)).toBe('<svg sales>');
  book.close();
});

it('reads what was typed a block at a time', async () => {
  const inputs = vi.fn(() => [[17, 18, '=A1']]);
  const book = answering({ inputs });
  const sheet = remoteSheet('plan', book);
  expect(sheet.input(17, 18)).toBe('');
  expect(sheet.input(32, 32)).toBe('');
  await pass(0);
  expect(sheet.input(17, 18)).toBe('=A1');
  expect(inputs).toHaveBeenCalledExactlyOnceWith({
    op: 'inputs',
    sheet: 'plan',
    range: { top: 17, left: 17, bottom: 32, right: 32 },
  });
  book.close();
});
