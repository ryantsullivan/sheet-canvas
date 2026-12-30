// One sheet of the live workbook, as the grid reads it. The module answers in milliseconds, but a frame
// asks for every visible cell, so cells are fetched a block at a time and kept until something changes.
import type {
  Printed,
  AxisSizes,
  Cell,
  Moment,
  CellView,
  Choice,
  ColumnValues,
  Float,
  Range,
  SheetChange,
  SheetEdit,
  SheetName,
  SheetSource,
  Summary,
} from '@sheet-canvas/grid';
import type { SheetAnswer, Sizes } from './module';

const COLS = 16;
/** Enough for a few screens; scrolling a long sheet does not keep all of it. */
const MOST_BLOCKS = 400;

const NOTHING: SheetAnswer = {
  name: '',
  rows: { count: 1_048_576, size: 24, bands: [], outline: [], filtered: [] },
  cols: { count: 16_384, size: 96, bands: [], outline: [], filtered: [] },
  frozen: { rows: 0, cols: 0 },
  gridlines: true,
  used: null,
  merges: [],
  names: [],
  rules: [],
  limits: [],
  tables: [],
  floats: [],
};

/** What a sheet asks of its workbook. */
export interface Asked {
  ask<T>(op: string, request: object, otherwise: T): T;
  edit(id: string, edits: SheetEdit[]): boolean;
  undo(): void;
  redo(): void;
}

function sizesOf({ count, size, bands, outline, filtered, grown }: Sizes): AxisSizes {
  const exceptions = new Map<number, number>();
  for (const [from, to, own] of bands)
    for (let i = from; i <= Math.min(to, count); i++) exceptions.set(i, own);
  if (!grown) return { count, size, exceptions, outline, filtered };
  const fixed = new Set(exceptions.keys());
  for (const [from, to, own] of grown) for (let i = from; i <= to; i++) exceptions.set(i, own);
  return { count, size, exceptions, outline, filtered, fits: (i) => !fixed.has(i) };
}

interface Made {
  from: Sizes;
  sizes: AxisSizes;
}

const made = (from: Sizes, was?: Made): Made => ({
  from,
  sizes: was && JSON.stringify(was.from) === JSON.stringify(from) ? was.sizes : sizesOf(from),
});

export class LiveSheet implements SheetSource {
  private shape: SheetAnswer | null = null;
  /** The sizes last given, and what they were made of: the grid takes the same object for no change. */
  private axes: { rows: Made; cols: Made } | null = null;
  private merged: readonly Range[] = [];
  private blocks = new Map<number, (CellView | null)[]>();
  private readonly listeners = new Set<(change: SheetChange) => void>();

  constructor(
    readonly id: string,
    private readonly book: Asked,
    /** How many rows of cells are fetched at a time. */
    private readonly block = 64,
  ) {}

  /** Forgets what it knows, and tells the grid to ask again. */
  changed(): void {
    this.shape = null;
    this.blocks.clear();
    for (const listener of [...this.listeners]) listener({});
  }

  private get info(): SheetAnswer {
    return (this.shape ??=
      this.book.ask<SheetAnswer | null>('sheet', { sheet: this.id }, null) ?? NOTHING);
  }

  get name() {
    return this.info.name;
  }
  rows = () => this.sizes().rows.sizes;
  cols = () => this.sizes().cols.sizes;
  frozen = () => this.info.frozen;
  merges = (): readonly Range[] => {
    const { merges } = this.info;
    // The same list until it changes, for the grid to see that nothing did.
    if (merges !== this.merged && JSON.stringify(merges) !== JSON.stringify(this.merged))
      this.merged = merges;
    return this.merged;
  };
  rules = () => this.info.rules;
  limits = () => this.info.limits;
  tables = () => this.info.tables;
  choices = (at: Cell): readonly Choice[] =>
    this.book.ask<Choice[]>('choices', { sheet: this.id, at }, []);
  column = (table: string, column: string, words = ''): ColumnValues | null =>
    this.book.ask<ColumnValues | null>('column', { sheet: this.id, table, column, words }, null);
  entered = (at: Cell, input: string): string =>
    this.book.ask<string>('entered', { sheet: this.id, at, input }, input);
  refusal = (at: Cell, input: string): string | null =>
    this.book.ask<string | null>('check', { sheet: this.id, at, input }, null);
  floatFile = (id: string): unknown => this.book.ask('chartFile', { id }, null);
  floats = (): readonly Float[] => this.info.floats;
  gridlines = () => this.info.gridlines;
  used = () => this.info.used;

  cell = (row: number, col: number): CellView | null => {
    const rows = this.block;
    const [down, right] = [Math.floor((row - 1) / rows), Math.floor((col - 1) / COLS)];
    const key = down * 4096 + right;
    let block = this.blocks.get(key);
    if (!block) {
      if (this.blocks.size >= MOST_BLOCKS) this.blocks.delete(this.blocks.keys().next().value!);
      this.blocks.set(key, (block = this.fetch(down * rows + 1, right * COLS + 1)));
    }
    return block[((row - 1) % rows) * COLS + ((col - 1) % COLS)] ?? null;
  };

  private sizes() {
    const { rows, cols } = this.info;
    if (this.axes?.rows.from !== rows || this.axes.cols.from !== cols)
      this.axes = { rows: made(rows, this.axes?.rows), cols: made(cols, this.axes?.cols) };
    return this.axes;
  }

  private fetch(top: number, left: number): (CellView | null)[] {
    const range: Range = { top, left, bottom: top + this.block - 1, right: left + COLS - 1 };
    const cells = this.book.ask<[number, number, CellView][]>(
      'cells',
      { sheet: this.id, range },
      [],
    );
    const block = new Array<CellView | null>(this.block * COLS).fill(null);
    for (const [row, col, view] of cells) block[(row - top) * COLS + (col - left)] = view;
    return block;
  }

  input = (row: number, col: number): string =>
    this.book.ask('input', { sheet: this.id, at: { row, col } }, '');
  moment = (at: Cell): Moment | null =>
    this.book.ask<Moment | null>('moment', { sheet: this.id, at }, null);
  momentTyped = (at: Cell, text: string): string | null =>
    this.book.ask<string | null>('momentTyped', { sheet: this.id, at, text }, null);

  names = (): readonly SheetName[] => this.info.names;

  resolveName = (name: string): Range | null => {
    const wanted = name.toLowerCase();
    return this.info.names.find((n) => n.name.toLowerCase() === wanted)?.range ?? null;
  };

  summary = (ranges: readonly Range[]): Summary =>
    this.book.ask('summary', { sheet: this.id, ranges }, { count: 0 });

  printed = (range?: Range): Printed | null =>
    this.book.ask<Printed | null>('print', { sheet: this.id, range: range ?? null }, null);
  examples = (at: Cell, codes: readonly string[], own = false): readonly string[] =>
    this.book.ask('examples', { sheet: this.id, at: { row: at.row, col: at.col }, codes, own }, []);

  apply = (edits: SheetEdit[]): boolean => this.book.edit(this.id, edits);
  undo = (): void => this.book.undo();
  redo = (): void => this.book.redo();

  subscribe = (listener: (change: SheetChange) => void): (() => void) => {
    this.listeners.add(listener);
    return () => void this.listeners.delete(listener);
  };
}
