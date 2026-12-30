// The sheets and dashboards of a remote workbook, as the grid and the dashboard read them.
import type {
  Asked,
  Board,
  ChartSource,
  DashboardSource,
  Drawing,
  FilterValue,
  Theme,
} from '@sheet-canvas/dashboard';
import type { Cell, Range } from '@sheet-canvas/grid';
import { LiveSheet } from '../src/live/LiveSheet';
import type { RemoteBook } from './RemoteBook';

/** A chart whose picture is on its way. */
const blank = (width: number, height: number): Drawing => ({
  svg: '',
  width,
  height,
  alt: 'This chart is on its way.',
  entries: [],
  legend: 'none',
  spots: [],
  nearest: false,
  notes: [],
  skipped: 0,
});

export const chartsOf = (book: RemoteBook): ChartSource => ({
  chart: (chart, theme, width, height) =>
    book.ask<Drawing>('chart', { chart, theme, frame: { width, height } }, `chart ${chart}`) ??
    blank(width, height),
});

/** One dashboard. It has no `csv`, as a frame inside a conversation can save no file. */
export class RemoteDashboard implements DashboardSource {
  private at = 0;
  /** The tile that a trend belongs to, for the engine to find it by. */
  private readonly trends = new WeakMap<readonly unknown[], string>();

  constructor(
    private readonly sheet: string,
    private readonly book: RemoteBook,
  ) {}

  version = (): number => this.at;
  subscribe = (listener: () => void): (() => void) =>
    this.book.subscribe(() => {
      this.at++;
      listener();
    });

  /** Undefined until the engine has answered. */
  first = (): Board | undefined => this.read({});
  board = (asked: Asked): Board => {
    const board = this.read(asked);
    if (!board) throw new Error('The dashboard is on its way.');
    return board;
  };
  private read(asked: Asked): Board | undefined {
    const { sheet } = this;
    const board = this.book.ask<Board>('dashboard', { sheet, asked }, `dashboard ${sheet}`);
    for (const tile of board?.tiles ?? [])
      if (tile.type === 'kpi') this.trends.set(tile.trend, tile.id);
    return board;
  }

  choose = (values: readonly { filter: string; value: FilterValue }[], more = false): void =>
    this.book.choose(
      this.sheet,
      values.map(({ filter, value }) => [filter, value]),
      more,
    );
  chart = (chart: string, theme: Theme, width: number, height: number): Drawing =>
    chartsOf(this.book).chart(chart, theme, width, height);
  spark = (values: readonly unknown[], theme: Theme, width: number, height: number) => {
    const { sheet } = this;
    const tile = this.trends.get(values);
    if (!tile) return null;
    const request = { sheet, tile, theme, width, height };
    return this.book.ask<string | null>('spark', request, `spark ${sheet}/${tile}`) ?? null;
  };
}

/** How many cells the engine is asked for at a time. An answer to the view has a limit on its size. */
const ROWS = 16;
const COLS = 16;

/** How many of these blocks it asks for at once, for more cells than those in sight. */
const MOST_BLOCKS = 64;

/** The block of cells around one, always written the same, as the answers are found by it. */
function blockAt(row: number, col: number): Range {
  const [top, left] = [row - ((row - 1) % ROWS), col - ((col - 1) % COLS)];
  return { top, left, bottom: top + ROWS - 1, right: left + COLS - 1 };
}

/**
 * Asks for all cells of a range that hold something, also those out of sight. Whether they are there,
 * or null when they are too many to ask for.
 */
export function areThere(sheet: LiveSheet, id: string, book: RemoteBook, r: Range): boolean | null {
  const used = sheet.used();
  if (!used) return true;
  const first = blockAt(Math.max(r.top, used.top), Math.max(r.left, used.left));
  const [bottom, right] = [Math.min(r.bottom, used.bottom), Math.min(r.right, used.right)];
  const [down, across] = [
    Math.ceil((bottom - first.top + 1) / ROWS),
    Math.ceil((right - first.left + 1) / COLS),
  ];
  if (down <= 0 || across <= 0) return true;
  if (down * across > MOST_BLOCKS) return null;
  let all = true;
  for (let i = 0; i < down * across; i++) {
    const at = blockAt(first.top + Math.floor(i / across) * ROWS, first.left + (i % across) * COLS);
    for (const op of ['cells', 'inputs']) if (!book.ask(op, { sheet: id, range: at })) all = false;
  }
  return all;
}

/** One sheet, to read. */
export function remoteSheet(sheet: string, book: RemoteBook): LiveSheet {
  const inputs = (row: number, col: number): string => {
    const range = blockAt(row, col);
    const typed = book.ask<[row: number, col: number, input: string][]>('inputs', { sheet, range });
    return typed?.find((one) => one[0] === row && one[1] === col)?.[2] ?? '';
  };
  const ask = <T>(op: string, request: object, otherwise: T): T => {
    if (op === 'input') {
      const { at } = request as { at: Cell };
      return inputs(at.row, at.col) as T;
    }
    // The rest is for whoever edits.
    if (op !== 'sheet' && op !== 'cells') return otherwise;
    return book.ask<T>(op, request) ?? otherwise;
  };
  const nothing = () => {};
  return new LiveSheet(sheet, { ask, edit: () => false, undo: nothing, redo: nothing }, ROWS);
}
