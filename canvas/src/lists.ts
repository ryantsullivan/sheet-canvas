// What a person means by the cells they are in when they sort or filter: the list around them.
import type { Cell, CellView, GridController, Range, SheetSource } from '@sheet-canvas/grid';
import { isFilled } from '@sheet-canvas/grid';

/** Whether the first row looks like names of columns: some text over what is no text, or all text. */
export function hasHeaders(sheet: SheetSource, range: Range): boolean {
  return range.top === range.bottom || namesColumns(sheet, range, true);
}

function namesColumns(sheet: SheetSource, range: Range, allText: boolean): boolean {
  const { top, left, right } = range;
  const end = Math.min(right, left + 99);
  let all = true;
  for (let col = left; col <= end; col++) {
    const [first, next] = [sheet.cell(top, col)?.kind, sheet.cell(top + 1, col)?.kind];
    const text = first === 'text';
    if (text && next !== 'text' && next !== undefined && next !== 'empty') return true;
    all &&= text;
  }
  return all && allText;
}

/** Whether a row adds up the ones above it. */
function isTotal(sheet: SheetSource, row: number, { left, right }: Range): boolean {
  for (let col = left; col <= Math.min(right, left + 99); col++) {
    const sum = /^=(?:SUM|SUBTOTAL|AVERAGE|COUNTA?|MIN|MAX)\((?:\d+,)?\$?[A-Z]+\$?(\d+):\$?[A-Z]+\$?(\d+)\)/i.exec(sheet.input(row, col)); // prettier-ignore
    if (sum && Number(sum[1]) < Number(sum[2]) && Number(sum[2]) === row - 1) return true;
  }
  return false;
}

export interface List {
  /** With the headers, and without a row of totals. */
  range: Range;
  headers: boolean;
}

/**
 * The list of plain cells that the active cell is in. Of a selection it takes the rows, over all of the
 * columns that belong together, so that no row comes apart.
 */
export function listAt(grid: GridController, at: Cell = grid.state.selection.active): List {
  const { sheet } = grid;
  const around = grid.regionAt(at);
  const whole = grid.wholeLines;
  const { left, right } = around;
  // A whole column stands for its list, and whole rows for their part of it.
  const own = whole === 'col' ? around : whole ? { ...grid.block, left, right } : grid.block;
  const same = own.top === around.top && own.bottom === around.bottom;
  const one = same || own.top === own.bottom;
  const range = {
    top: one ? around.top : own.top,
    bottom: one ? around.bottom : Math.min(own.bottom, around.bottom),
    left: Math.min(own.left, around.left),
    right: Math.max(own.right, around.right),
  };
  if (one && range.left < range.right) {
    // A title right above the list stays where it is.
    const filled = (row: number) => {
      let n = 0;
      for (let col = range.left; col <= range.right && n < 2; col++)
        if (sheet.cell(row, col)?.text) n++;
      return n;
    };
    while (range.top < range.bottom - 1 && filled(range.top) < 2) range.top++;
  }
  if (range.bottom - range.top > 1 && isTotal(sheet, range.bottom, range)) range.bottom--;
  // Rows from inside a list have no headers of their own, unless a title is all that stands over them.
  const isInside = range.top > around.top && !one;
  const headers = isInside
    ? namesColumns(sheet, range, false) && !namesColumns(sheet, around, false)
    : hasHeaders(sheet, range);
  return { range, headers };
}

/** How many cells of a column are gone through for its list. */
const MOST_PASSED = 1000;

/** The cell whose list is meant: the active one, or with a whole column the first one of a list in it. */
export function listCell(grid: GridController): Cell | null {
  const { sheet, state } = grid;
  const { active } = state.selection;
  if (grid.wholeLines !== 'col')
    return isFilled(sheet.cell(active.row, active.col)) ? active : null;
  const { col } = active;
  const end = Math.min(sheet.used()?.bottom ?? 0, MOST_PASSED);
  let first: Cell | null = null;
  for (let row = 1; row <= end; row++) {
    if (!isFilled(sheet.cell(row, col))) continue;
    first ??= { row, col };
    // A title stands by itself. The menus ask this as they open, so the list itself is not gone through.
    if (isFilled(sheet.cell(row + 1, col))) return { row, col };
  }
  return first;
}

const isDate = (view: CellView) =>
  /[dy]|m{3}/i.test((view.format ?? '').replace(/"[^"]*"|\\.|\[[^\]]*\]/g, ''));

/** What a column holds, from the cells at and below one of its cells. */
export function kindAt(sheet: SheetSource, row: number, col: number): 'number' | 'date' | 'text' {
  let kind: 'number' | 'date' | null = null;
  for (let at = row; at < row + 20; at++) {
    const view = sheet.cell(at, col);
    if (!view || view.kind === 'empty') break;
    if (view.kind === 'number') kind ??= isDate(view) ? 'date' : 'number';
    // The first can be the column's name.
    else if (at > row) return 'text';
  }
  return kind ?? 'text';
}
