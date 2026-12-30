import { contains, intersect, sameRange, single, span } from './address';
import type { Axis } from './axis';
import type { Merges } from './merges';
import { isFilled, type Cell, type Range, type SheetSource } from './model';

/**
 * What is selected. One or more ranges; the last is the one being worked on, stretched from `anchor` to
 * `head`. The active cell, where typing goes, is always inside one of the ranges.
 */
export interface Selection {
  ranges: Range[];
  active: Cell;
  anchor: Cell;
  head: Cell;
}

export interface Bounds {
  rows: Axis;
  cols: Axis;
  merges: Merges;
}

export const selectCell = (cell: Cell): Selection => ({
  ranges: [single(cell)],
  active: cell,
  anchor: cell,
  head: cell,
});

export const selectRange = (range: Range, active?: Cell): Selection => {
  const from = { row: range.top, col: range.left };
  return {
    ranges: [range],
    active: active ?? from,
    anchor: active ?? from,
    head: {
      row: active?.row === range.bottom ? range.top : range.bottom,
      col: active?.col === range.right ? range.left : range.right,
    },
  };
};

/** Stretches the last range so it runs from the anchor to `head`. */
export const extendTo = (s: Selection, head: Cell): Selection => ({
  ...s,
  ranges: [...s.ranges.slice(0, -1), span(s.anchor, head)],
  head,
});

/** Starts another range, keeping the ones there are. */
export const addRange = (s: Selection, range: Range, active: Cell): Selection => {
  const next = selectRange(range, active);
  return { ...next, ranges: [...s.ranges.filter((r) => !sameRange(r, range)), range] };
};

export const last = (s: Selection): Range => s.ranges[s.ranges.length - 1]!;
export const isOneCell = (s: Selection, { merges }: Bounds): boolean =>
  s.ranges.length === 1 && merges.isOne(s.ranges[0]!);
export const isSelected = (s: Selection, row: number, col: number): boolean =>
  s.ranges.some((r) => contains(r, row, col));
export const coversRows = (r: Range, b: Bounds): boolean => r.left === 1 && r.right >= b.cols.count;
export const coversCols = (r: Range, b: Bounds): boolean => r.top === 1 && r.bottom >= b.rows.count;

/** Whether a cell holds something, or the merged cell it is part of does. */
function filled(sheet: SheetSource, { merges }: Bounds, row: number, col: number): boolean {
  if (!merges.ranges.length) return isFilled(sheet.cell(row, col));
  const cell = merges.first({ row, col });
  return isFilled(sheet.cell(cell.row, cell.col));
}

/** Ctrl+arrow: to the end of a run of filled cells, or on to the next filled cell, or to the edge. */
export function jump(
  sheet: SheetSource,
  bounds: Bounds,
  from: Cell,
  dRow: -1 | 0 | 1,
  dCol: -1 | 0 | 1,
): Cell {
  const axis = dRow ? bounds.rows : bounds.cols;
  const dir = (dRow || dCol) as -1 | 1;
  const place = (i: number): Cell => (dRow ? { row: i, col: from.col } : { row: from.row, col: i });
  const has = (i: number) => {
    const c = place(i);
    return filled(sheet, bounds, c.row, c.col);
  };
  const edge = axis.visible(dir > 0 ? axis.count : 1, dir > 0 ? -1 : 1) ?? 1;
  const used = sheet.used();
  const end = !used ? 0 : dir < 0 ? (dRow ? used.top : used.left) : dRow ? used.bottom : used.right;
  const start = dRow ? from.row : from.col;
  let at = axis.visible(start + dir, dir);
  if (at === null) return from;
  if (has(start) && has(at)) {
    for (;;) {
      const next = axis.visible(at + dir, dir);
      if (next === null || !has(next)) return place(at);
      at = next;
    }
  }
  // Past the used range there is nothing to find, so the sheet's edge is the answer.
  while (at !== null && used && (dir > 0 ? at <= end : at >= end)) {
    if (has(at)) return place(at);
    at = axis.visible(at + dir, dir);
  }
  return place(edge);
}

/** The block of filled cells around a cell, bounded by empty rows and columns: Ctrl+A's first press. */
export function region(sheet: SheetSource, bounds: Bounds, cell: Cell): Range {
  const r = single(cell);
  const any = (part: Range) => {
    for (let row = part.top; row <= part.bottom; row++)
      for (let col = part.left; col <= part.right; col++)
        if (filled(sheet, bounds, row, col)) return true;
    return false;
  };
  for (let grew = true; grew;) {
    grew = false;
    const left = Math.max(1, r.left - 1);
    const right = Math.min(bounds.cols.count, r.right + 1);
    while (
      r.bottom < bounds.rows.count &&
      any({ top: r.bottom + 1, bottom: r.bottom + 1, left, right })
    )
      [r.bottom, grew] = [r.bottom + 1, true];
    while (r.top > 1 && any({ top: r.top - 1, bottom: r.top - 1, left, right }))
      [r.top, grew] = [r.top - 1, true];
    const top = Math.max(1, r.top - 1);
    const bottom = Math.min(bounds.rows.count, r.bottom + 1);
    if (r.right < bounds.cols.count && any({ left: r.right + 1, right: r.right + 1, top, bottom }))
      [r.right, grew] = [r.right + 1, true];
    if (r.left > 1 && any({ left: r.left - 1, right: r.left - 1, top, bottom }))
      [r.left, grew] = [r.left - 1, true];
  }
  return r;
}

/** Tab and Enter inside a selection: the next cell along, wrapping from range to range. */
export function cycle(s: Selection, bounds: Bounds, by: 1 | -1, across: boolean): Selection {
  let at = s.ranges.findIndex((r) => contains(r, s.active.row, s.active.col));
  if (at < 0) at = 0;
  const r = s.ranges[at]!;
  const [main, other] = across ? [bounds.cols, bounds.rows] : [bounds.rows, bounds.cols];
  const [from, to, from2, to2] = across
    ? [r.left, r.right, r.top, r.bottom]
    : [r.top, r.bottom, r.left, r.right];
  let i = main.visible((across ? s.active.col : s.active.row) + by, by);
  let j: number | null = across ? s.active.row : s.active.col;
  if (i === null || i < from || i > to) {
    j = other.visible(j + by, by);
    i = main.visible(by > 0 ? from : to, by);
    if (j === null || j < from2 || j > to2) {
      const next = s.ranges[(at + by + s.ranges.length) % s.ranges.length]!;
      const row = bounds.rows.visible(by > 0 ? next.top : next.bottom, by);
      const col = bounds.cols.visible(by > 0 ? next.left : next.right, by);
      return { ...s, active: { row: row ?? next.top, col: col ?? next.left } };
    }
  }
  const active = across ? { row: j, col: i! } : { row: i!, col: j };
  return { ...s, active };
}

/** Clips ranges to the cells that hold something, so an edit to a whole column stays small. */
export const withinUsed = (ranges: Range[], used: Range | null): Range[] =>
  used ? ranges.flatMap((r) => intersect(r, used) ?? []) : [];
