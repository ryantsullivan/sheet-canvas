import { mapRefs } from '../src/formula';
import type { Range, SheetEdit } from '../src/model';

export type LinesChange = Extract<SheetEdit, { type: 'insert' | 'remove' }>;

/** Where a row or column is after the change, or null when it is gone. */
export function lineAfter(change: LinesChange, i: number): number | null {
  if (change.type === 'insert') return i >= change.at ? i + change.count : i;
  if (i < change.from) return i;
  return i > change.to ? i - (change.to - change.from + 1) : null;
}

/** Where it was before the change, or null when it is new. */
export function lineBefore(change: LinesChange, i: number): number | null {
  if (change.type === 'remove') return i < change.from ? i : i + (change.to - change.from + 1);
  if (i < change.at) return i;
  return i >= change.at + change.count ? i - change.count : null;
}

/** What is left of the lines from one to another. */
function runAfter(change: LinesChange, from: number, to: number): [number, number] | null {
  const start = lineAfter(change, from) ?? (change.type === 'remove' ? change.from : from);
  const end = lineAfter(change, to) ?? (change.type === 'remove' ? change.from - 1 : to);
  return start <= end ? [start, end] : null;
}

export function rangeAfter(change: LinesChange, r: Range): Range | null {
  const row = change.axis === 'row';
  const run = runAfter(change, row ? r.top : r.left, row ? r.bottom : r.right);
  if (!run) return null;
  return row ? { ...r, top: run[0], bottom: run[1] } : { ...r, left: run[0], right: run[1] };
}

/** The formula with its references to this sheet moved along; `#REF!` where the cells are gone. */
export function formulaAfter(change: LinesChange, formula: string, sheet: string): string {
  const { axis } = change;
  return mapRefs(formula, (parts, token) => {
    if (token.sheet !== undefined && token.sheet.toLowerCase() !== sheet.toLowerCase())
      return parts;
    const [first, second = first] = parts;
    const [from, to] = [first![axis], second![axis]];
    if (from === null || to === null) return parts;
    const run = runAfter(change, Math.min(from, to), Math.max(from, to));
    if (!run) return null;
    const ends = from <= to ? run : [run[1], run[0]];
    return parts.map((p, i) => ({ ...p, [axis]: ends[i]! }));
  });
}
