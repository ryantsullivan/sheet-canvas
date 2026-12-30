import type { Cell, Range } from './model';

export const MAX_ROWS = 1_048_576;
export const MAX_COLS = 16_384;

const names: string[] = [''];

/** The letters of a column: 1 is A, 27 is AA. */
export function colName(col: number): string {
  const known = names[col];
  if (known !== undefined) return known;
  let name = '';
  for (let n = col; n > 0; n = Math.floor((n - 1) / 26))
    name = String.fromCharCode(65 + ((n - 1) % 26)) + name;
  names[col] = name;
  return name;
}

/** The number of a column from its letters, in either case. */
export function colNumber(name: string): number {
  let n = 0;
  for (const c of name.toUpperCase()) n = n * 26 + c.charCodeAt(0) - 64;
  return n;
}

export const cellName = ({ row, col }: Cell): string => `${colName(col)}${row}`;

/** A range as Excel writes it: `B2`, `B2:D9`, `B:D` for whole columns and `2:9` for whole rows. */
export function rangeName(range: Range, rows = MAX_ROWS, cols = MAX_COLS): string {
  const { top, left, bottom, right } = range;
  if (top === bottom && left === right) return cellName({ row: top, col: left });
  if (top === 1 && bottom >= rows && !(left === 1 && right >= cols))
    return `${colName(left)}:${colName(right)}`;
  if (left === 1 && right >= cols) return `${top}:${bottom}`;
  return `${colName(left)}${top}:${colName(right)}${bottom}`;
}

/** Reads an address or a range, such as `B2` or `b2:d9`; null for anything else. */
export function parseRange(text: string, rows = MAX_ROWS, cols = MAX_COLS): Range | null {
  const m = /^\$?([a-z]{1,3})?\$?(\d{1,7})?(?::\$?([a-z]{1,3})?\$?(\d{1,7})?)?$/i.exec(text.trim());
  if (!m || (!m[1] && !m[2])) return null;
  const pair = text.includes(':');
  if (!pair && (!m[1] || !m[2])) return null;
  if (pair && (!!m[1] !== !!m[3] || !!m[2] !== !!m[4])) return null;
  const from = { row: m[2] ? +m[2] : 1, col: m[1] ? colNumber(m[1]) : 1 };
  const to = pair ? { row: m[4] ? +m[4] : rows, col: m[3] ? colNumber(m[3]) : cols } : { ...from };
  const range = span(from, to);
  return range.top < 1 || range.bottom > rows || range.right > cols ? null : range;
}

/** The range between two cells, whichever way round they are. */
export const span = (a: Cell, b: Cell): Range => ({
  top: Math.min(a.row, b.row),
  left: Math.min(a.col, b.col),
  bottom: Math.max(a.row, b.row),
  right: Math.max(a.col, b.col),
});

export const single = ({ row, col }: Cell): Range => ({
  top: row,
  left: col,
  bottom: row,
  right: col,
});

export const contains = (r: Range, row: number, col: number): boolean =>
  row >= r.top && row <= r.bottom && col >= r.left && col <= r.right;

export const sameRange = (a: Range, b: Range): boolean =>
  a.top === b.top && a.left === b.left && a.bottom === b.bottom && a.right === b.right;

export function intersect(a: Range, b: Range): Range | null {
  const r = {
    top: Math.max(a.top, b.top),
    left: Math.max(a.left, b.left),
    bottom: Math.min(a.bottom, b.bottom),
    right: Math.min(a.right, b.right),
  };
  return r.top <= r.bottom && r.left <= r.right ? r : null;
}

export const height = (r: Range): number => r.bottom - r.top + 1;
export const width = (r: Range): number => r.right - r.left + 1;
export const isSingle = (r: Range): boolean => r.top === r.bottom && r.left === r.right;
