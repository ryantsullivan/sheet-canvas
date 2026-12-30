import { contains, height, intersect, isSingle, rangeName, span, width } from '../src/address';
import { MARKS, isMarked, marked, type Run } from '../src/words';
import { isFormula } from '../src/formula';
import type {
  AxisSizes,
  Cell,
  CellMark,
  CellStyle,
  CellView,
  Float,
  LookChange,
  OutlineRun,
  Range,
  SheetChange,
  SheetEdit,
  SheetSource,
  StyleRole,
  Summary,
} from '../src/model';
import { codeOf, formatNumber } from './format';
import { formulaAfter, lineAfter, lineBefore, rangeAfter, type LinesChange } from './lines';
import { CellError, evaluate, type Value } from './evaluate';

export interface MockCell {
  input: string;
  role?: StyleRole;
  /** A built-in format's name, or an Excel code. */
  format?: string;
  style?: CellStyle;
  /** Its text piece by piece, when some words have a look of their own. */
  words?: readonly Run[];
  /** What rules would make of it; the mock has none of its own. */
  mark?: CellMark;
}

export interface MockOptions {
  name?: string;
  rows?: number;
  cols?: number;
  frozen?: { rows: number; cols: number };
  widths?: Record<number, number>;
  heights?: Record<number, number>;
  gridlines?: boolean;
  names?: Record<string, Range>;
  merges?: Range[];
  /** The groups of its rows and columns. */
  outline?: { rows?: OutlineRun[]; cols?: OutlineRun[] };
  floats?: Float[];
  cells?: Record<string, MockCell | string>;
  /** Makes up a cell when it is first looked at, so a large sheet costs nothing to open. */
  generate?: { range: Range; cell: (row: number, col: number) => MockCell | null };
}

const NUMBER = /^[+-]?(?:\d+\.?\d*|\.\d+)(?:e[+-]?\d+)?$/i;

const keyOf = (row: number, col: number): number => row * 16_384 + col;
const LIMIT = 50;

/** With the sizes that hidden rows or columns had, for when they show again. */
type Sizes = AxisSizes & { before: ReadonlyMap<number, number> };

interface Step {
  cells: Map<number, MockCell | null>;
  rows: Sizes;
  cols: Sizes;
  extent: Range | null;
  generate: MockOptions['generate'];
  named: Map<string, { name: string; range: Range }>;
  merged: readonly Range[];
  floating: readonly Float[];
}

/** A sheet held in memory, for the demo and the tests: SheetSource without the shared engine. */
export class MockSheet implements SheetSource {
  name: string;
  /** The workbook's own number formats. */
  formats: Record<string, string> = {};
  private cells = new Map<number, MockCell | null>();
  private views = new Map<number, CellView | null>();
  private values = new Map<number, Value>();
  private busy = new Set<number>();
  private listeners = new Set<(change: SheetChange) => void>();
  private rowSizes: Sizes;
  private colSizes: Sizes;
  private still: { rows: number; cols: number };
  private named: Map<string, { name: string; range: Range }>;
  private readonly lines: boolean;
  private merged: readonly Range[];
  private floating: readonly Float[];
  private generate: MockOptions['generate'];
  private extent: Range | null = null;
  private done: Step[] = [];
  private undone: Step[] = [];

  constructor(options: MockOptions = {}) {
    const {
      name = 'Sheet1',
      rows = 1000,
      cols = 26,
      widths = {},
      heights = {},
      cells = {},
    } = options;
    this.name = name;
    const own = (sizes: Record<number, number>) =>
      new Map(Object.entries(sizes).map(([k, v]) => [Number(k), v]));
    this.rowSizes = { count: rows, size: 24, exceptions: own(heights), before: new Map() };
    this.colSizes = { count: cols, size: 96, exceptions: own(widths), before: new Map() };
    if (options.outline?.rows) this.rowSizes.outline = options.outline.rows;
    if (options.outline?.cols) this.colSizes.outline = options.outline.cols;
    this.lines = options.gridlines ?? true;
    this.still = options.frozen ?? { rows: 0, cols: 0 };
    this.named = new Map(
      Object.entries(options.names ?? {}).map(([name, range]) => [
        name.toLowerCase(),
        { name, range },
      ]),
    );
    this.merged = options.merges ?? [];
    this.floating = options.floats ?? [];
    this.generate = options.generate;
    this.extent = options.generate ? { ...options.generate.range } : null;
    for (const [address, cell] of Object.entries(cells)) {
      const [, letters, row] = /^([A-Z]+)(\d+)$/.exec(address)!;
      const col = [...letters!].reduce((n, c) => n * 26 + c.charCodeAt(0) - 64, 0);
      this.put(+row!, col, typeof cell === 'string' ? { input: cell } : cell);
    }
  }

  rows = () => this.rowSizes;
  cols = () => this.colSizes;
  frozen = () => this.still;
  floats = () => this.floating;
  gridlines = () => this.lines;
  merges = () => this.merged;
  used = () => this.extent;
  resolveName = (name: string) => this.named.get(name.toLowerCase())?.range ?? null;
  names = () =>
    [...this.named.values()].map(({ name, range }) => ({ name, refersTo: rangeName(range) }));

  summary = (ranges: readonly Range[]): Summary => {
    const numbers: number[] = [];
    let count = 0;
    ranges.forEach((range, i) => {
      const r = this.extent && intersect(range, this.extent);
      if (!r) return;
      for (let row = r.top; row <= r.bottom; row++)
        for (let col = r.left; col <= r.right; col++) {
          if (ranges.slice(0, i).some((o) => contains(o, row, col))) continue;
          const value = this.value(row, col);
          if (value === null) continue;
          count++;
          if (typeof value === 'number') numbers.push(value);
        }
    });
    if (!numbers.length) return { count };
    const sum = numbers.reduce((a, b) => a + b, 0);
    const text = (n: number) => n.toLocaleString('en-US', { maximumFractionDigits: 2 });
    const [min, max] = [numbers.reduce((a, b) => Math.min(a, b)), numbers.reduce((a, b) => Math.max(a, b))]; // prettier-ignore
    return {
      count,
      numbers: {
        sum: text(sum),
        average: text(sum / numbers.length),
        min: text(min),
        max: text(max),
      },
    };
  };

  subscribe = (listener: (change: SheetChange) => void) => {
    this.listeners.add(listener);
    return () => void this.listeners.delete(listener);
  };

  private held(row: number, col: number): MockCell | null {
    const key = keyOf(row, col);
    const cell = this.cells.get(key);
    if (cell !== undefined) return cell;
    const g = this.generate;
    return g && contains(g.range, row, col) ? g.cell(row, col) : null;
  }

  private put(row: number, col: number, cell: MockCell | null): void {
    this.cells.set(keyOf(row, col), cell);
    if (!cell?.input) return;
    const e = this.extent;
    this.extent = e
      ? {
          top: Math.min(e.top, row),
          left: Math.min(e.left, col),
          bottom: Math.max(e.bottom, row),
          right: Math.max(e.right, col),
        }
      : span({ row, col }, { row, col });
  }

  input(row: number, col: number): string {
    return this.held(row, col)?.input ?? '';
  }

  value(row: number, col: number): Value {
    const key = keyOf(row, col);
    const known = this.values.get(key);
    if (known !== undefined) return known;
    const input = this.input(row, col);
    if (!isFormula(input)) return literal(input);
    if (this.busy.has(key)) return new CellError('#CIRC!');
    this.busy.add(key);
    const value = evaluate(input, {
      sheet: this.name,
      name: this.resolveName,
      used: this.used,
      value: (r, c) => this.value(r, c),
    });
    this.busy.delete(key);
    this.values.set(key, value);
    return value;
  }

  cell(row: number, col: number): CellView | null {
    const key = keyOf(row, col);
    let view = this.views.get(key);
    if (view === undefined) {
      view = this.show(row, col);
      if (this.views.size > 200_000) this.views.clear();
      this.views.set(key, view);
    }
    return view;
  }

  private show(row: number, col: number): CellView | null {
    const held = this.held(row, col);
    if (!held) return null;
    const more = {
      ...(held.role ? { role: held.role } : {}),
      ...(held.style ? { style: held.style } : {}),
      ...(held.mark ? { mark: held.mark } : {}),
      ...(held.format
        ? { format: codeOf(held.format, this.formats), formatName: held.format }
        : {}),
    };
    if (!held.input) return Object.keys(more).length ? { text: '', kind: 'empty', ...more } : null;
    const value = this.value(row, col);
    if (value instanceof CellError) return { text: value.code, kind: 'error', ...more };
    if (typeof value === 'boolean')
      return { text: value ? 'TRUE' : 'FALSE', kind: 'boolean', ...more };
    if (typeof value === 'number') {
      const text = held.format
        ? formatNumber(value, codeOf(held.format, this.formats))
        : String(Number(value.toPrecision(11)));
      return { text, kind: 'number', ...more };
    }
    return { text: value ?? '', kind: 'text', ...(held.words && { words: held.words }), ...more };
  }

  private snapshot = (): Step => ({
    cells: new Map(this.cells),
    rows: this.rowSizes,
    cols: this.colSizes,
    extent: this.extent,
    generate: this.generate,
    named: this.named,
    merged: this.merged,
    floating: this.floating,
  });

  apply(edits: SheetEdit[]): void {
    this.done = [...this.done.slice(-LIMIT + 1), this.snapshot()];
    this.undone = [];
    for (const edit of edits) this.change(edit);
    this.changed();
  }

  private change(edit: SheetEdit): void {
    if (edit.type === 'place') {
      const { float, cell, width, height } = edit;
      this.floating = this.floating.map((f) =>
        f.id === float ? { ...f, cell, width, height } : f,
      );
    } else if (edit.type === 'freeze') {
      this.still = { rows: edit.rows, cols: edit.cols };
    } else if (edit.type === 'lift') {
      this.floating = this.floating.filter((f) => f.id !== edit.float);
    } else if (edit.type === 'set') {
      const from = edit.fill?.source;
      for (const { row, col, input, words } of edit.cells) {
        // Filled cells take the look of the ones they came from.
        const like = from
          ? this.held(
              from.top + ((((row - from.top) % height(from)) + height(from)) % height(from)),
              from.left + ((((col - from.left) % width(from)) + width(from)) % width(from)),
            )
          : this.held(row, col);
        const { words: _, ...bare } = like ?? {};
        const kept = from && like?.input === input && like.words;
        const own = words ?? (kept || undefined);
        this.put(row, col, { ...bare, input, ...(own && { words: own }) });
      }
    } else if (edit.type === 'clear') {
      for (const r of edit.ranges)
        for (let row = r.top; row <= Math.min(r.bottom, this.extent?.bottom ?? 0); row++)
          for (let col = r.left; col <= Math.min(r.right, this.extent?.right ?? 0); col++) {
            const was = this.held(row, col);
            if (was) this.cells.set(keyOf(row, col), { ...was, input: '' });
          }
    } else if (edit.type === 'merge' || edit.type === 'unmerge') {
      this.split(edit.ranges);
      if (edit.type === 'unmerge') return;
      for (const r of edit.ranges)
        for (let row = r.top; row <= r.bottom; row++)
          for (let col = r.left; col <= r.right; col++) {
            const was = row === r.top && col === r.left ? null : this.held(row, col);
            if (was) this.cells.set(keyOf(row, col), { ...was, input: '' });
          }
      this.merged = [...this.merged, ...edit.ranges];
    } else if (edit.type === 'look') {
      for (const r of edit.ranges)
        for (let row = r.top; row <= Math.min(r.bottom, r.top + 9999); row++)
          for (let col = r.left; col <= r.right; col++) this.dress(row, col, edit);
    } else if (edit.type === 'outline') {
      const was = edit.axis === 'row' ? this.rowSizes : this.colSizes;
      const levels = new Map<number, OutlineRun>();
      for (const run of [...(was.outline ?? []), ...edit.runs])
        for (let i = run.from; i <= run.to; i++) levels.set(i, run);
      const outline: OutlineRun[] = [];
      for (const [i, { level, closed = false }] of [...levels].sort(([a], [b]) => a - b)) {
        const last = outline.at(-1);
        if (last?.to === i - 1 && last.level === level && last.closed === closed) last.to = i;
        else if (level) outline.push({ from: i, to: i, level, closed });
      }
      const next = { ...was, outline };
      if (edit.axis === 'row') this.rowSizes = next;
      else this.colSizes = next;
    } else if (edit.type === 'move') this.move(edit.from, edit.to);
    else if (edit.type === 'insert' || edit.type === 'remove') this.renumber(edit);
    else if (edit.type === 'resize' || edit.type === 'hide') {
      const was = edit.axis === 'row' ? this.rowSizes : this.colSizes;
      const exceptions = new Map(was.exceptions);
      const before = new Map(was.before);
      for (let i = edit.from; i <= edit.to; i++) {
        const size = exceptions.get(i) ?? was.size;
        if (edit.type === 'resize') exceptions.set(i, edit.size ?? was.size);
        else if (edit.hidden && size) {
          before.set(i, size);
          exceptions.set(i, 0);
        } else if (!edit.hidden && !size) {
          const shown = before.get(i) ?? was.size;
          if (shown === was.size) exceptions.delete(i);
          else exceptions.set(i, shown);
        }
      }
      const next = { ...was, exceptions, before };
      if (edit.axis === 'row') this.rowSizes = next;
      else this.colSizes = next;
    }
  }

  private split(ranges: Range[]): void {
    if (this.merged.some((m) => ranges.some((r) => intersect(m, r))))
      this.merged = this.merged.filter((m) => !ranges.some((r) => intersect(m, r)));
  }

  private dress(row: number, col: number, { role, format, style }: LookChange): void {
    const cell: MockCell = { ...(this.held(row, col) ?? { input: '' }) };
    if (role !== undefined) cell.role = role ?? undefined;
    if (format !== undefined) cell.format = format ?? undefined;
    if (style === null) cell.style = undefined;
    else if (style) {
      const kept = (of: object) => Object.entries(of).filter(([, v]) => v !== null);
      const next: Record<string, unknown> = { ...cell.style, ...style };
      if (style.border) {
        const edges = kept({ ...cell.style?.border, ...style.border });
        next.border = edges.length ? Object.fromEntries(edges) : null;
      }
      const all = kept(next);
      cell.style = all.length ? (Object.fromEntries(all) as CellStyle) : undefined;
    }
    if (cell.words && style !== undefined) {
      // What the whole cell says from now on, its words no longer do.
      const names = style === null ? [...MARKS, 'color'] : Object.keys(style);
      const none = Object.fromEntries(names.map((name) => [name, null]));
      cell.words = marked(cell.words, 0, cell.input.length, none);
      if (!isMarked(cell.words)) delete cell.words;
    }
    this.put(row, col, cell);
  }

  /** Moves cells as they are. Unlike the real engine, it leaves formulas that read them alone. */
  private move(from: Range, to: Cell): void {
    const moving: [number, number, MockCell | null][] = [];
    for (let row = from.top; row <= from.bottom; row++)
      for (let col = from.left; col <= from.right; col++) {
        moving.push([to.row + row - from.top, to.col + col - from.left, this.held(row, col)]);
        this.cells.set(keyOf(row, col), null);
      }
    for (const [row, col, cell] of moving) this.put(row, col, cell);
    const [down, across] = [to.row - from.top, to.col - from.left];
    const shift = (r: Range) => ({
      top: r.top + down,
      left: r.left + across,
      bottom: r.bottom + down,
      right: r.right + across,
    });
    const along = this.merged.filter((m) => contains(from, m.top, m.left) && contains(from, m.bottom, m.right)); // prettier-ignore
    if (along.length) this.merged = this.merged.filter((m) => !along.includes(m));
    this.split([shift(from)]);
    if (along.length) this.merged = [...this.merged, ...along.map(shift)];
  }

  /** Moves everything after new or deleted lines along, and what formulas on this sheet read. */
  private renumber(change: LinesChange): void {
    const row = change.axis === 'row';
    const kept = (cell: MockCell | null) =>
      cell && { ...cell, input: formulaAfter(change, cell.input, this.name) };
    const cells = new Map<number, MockCell | null>();
    for (const [key, cell] of this.cells) {
      const [r, c] = [Math.floor(key / 16_384), key % 16_384];
      const to = lineAfter(change, row ? r : c);
      if (to !== null) cells.set(row ? keyOf(to, c) : keyOf(r, to), kept(cell));
    }
    this.cells = cells;
    const was = row ? this.rowSizes : this.colSizes;
    const moved = (sizes: ReadonlyMap<number, number>) =>
      new Map(
        [...sizes].flatMap(([i, size]) => {
          const to = lineAfter(change, i);
          return to === null ? [] : [[to, size] as const];
        }),
      );
    const outline = was.outline?.flatMap((run) => {
      const across = { top: 1, bottom: 1, left: 1, right: 1 };
      const at = row ? { top: run.from, bottom: run.to } : { left: run.from, right: run.to };
      const to = rangeAfter(change, { ...across, ...at });
      return to ? [{ ...run, from: row ? to.top : to.left, to: row ? to.bottom : to.right }] : [];
    });
    const next = {
      ...was,
      exceptions: moved(was.exceptions),
      before: moved(was.before),
      ...(outline ? { outline } : {}),
    };
    if (row) this.rowSizes = next;
    else this.colSizes = next;
    this.extent = this.extent && rangeAfter(change, this.extent);
    if (this.merged.length)
      this.merged = this.merged.flatMap((m) => {
        const to = rangeAfter(change, m);
        return to && !isSingle(to) ? [to] : [];
      });
    const made = this.generate;
    const range = made && rangeAfter(change, made.range);
    this.generate =
      made && range
        ? {
            range,
            cell: (r, c) => {
              const from = lineBefore(change, row ? r : c);
              return from === null ? null : kept(row ? made.cell(from, c) : made.cell(r, from));
            },
          }
        : undefined;
    this.named = new Map(
      [...this.named].flatMap(([key, { name, range }]) => {
        const to = rangeAfter(change, range);
        return to ? [[key, { name, range: to }] as const] : [];
      }),
    );
  }

  private changed(): void {
    this.views.clear();
    this.values.clear();
    for (const listener of [...this.listeners]) listener({});
  }

  private restore(from: Step[], to: Step[]): void {
    const step = from.pop();
    if (!step) return;
    to.push(this.snapshot());
    [this.cells, this.rowSizes, this.colSizes] = [step.cells, step.rows, step.cols];
    [this.extent, this.generate, this.named] = [step.extent, step.generate, step.named];
    this.merged = step.merged;
    this.floating = step.floating;
    this.changed();
  }

  undo = () => this.restore(this.done, this.undone);
  redo = () => this.restore(this.undone, this.done);
}

function literal(input: string): Value {
  if (input === '') return null;
  if (NUMBER.test(input)) return Number(input);
  if (/^(true|false)$/i.test(input)) return input.toLowerCase() === 'true';
  return input;
}
