import { runsFor, typedOver, wordsFor } from './words';
import type { Cell, CellInput, Moment, SheetSource } from './model';

/** What to look for. The text is taken as it is: it has no wildcards. */
export interface FindQuery {
  text: string;
  matchCase: boolean;
  /** Only cells that hold the text and nothing else. */
  whole: boolean;
  /** Looks at what was typed, such as `=B4*2`, rather than at what shows. */
  formulas: boolean;
}

function pattern({ text, matchCase, whole }: FindQuery): RegExp {
  const plain = text.replace(/[\\^$.*+?()[\]{}|/]/g, '\\$&');
  return new RegExp(whole ? `^${plain}$` : plain, matchCase ? 'gu' : 'giu');
}

/** The day or the time that a cell holds. Null for anything else. */
const momentIn = (sheet: SheetSource, cell: Cell, input: string): Moment | null =>
  // Either is a number, or starts with the year. Other cells need no second question.
  /^-?\d/.test(input) ? (sheet.moment?.(cell) ?? null) : null;

/** Whether just this day is looked for, as the formula bar has it. */
const isDayTyped = (input: string, query: FindQuery): boolean =>
  query.text === input && /^\d+-/.test(input);

/** What was typed, but a day or a time as it shows, unless it is looked for just as it was typed. */
function sought(sheet: SheetSource, { row, col }: Cell, query: FindQuery): string {
  const input = sheet.input(row, col);
  if (isDayTyped(input, query) || !momentIn(sheet, { row, col }, input)) return input;
  return sheet.cell(row, col)?.text ?? '';
}

/** The `'` before text that would read as something else. It is not part of the text. */
const marker = (input: string): string => (input.startsWith("'") ? "'" : '');

const typed = (input: string): string => input.slice(marker(input).length);

/**
 * Looks through a sheet that has no search of its own, a row at a step, so that a page can look through
 * a large one in between other work. Each step adds what it finds to `found`.
 */
export function* findSteps(sheet: SheetSource, query: FindQuery, found: Cell[]): Generator<void> {
  const used = sheet.used();
  if (!used || !query.text) return;
  const wanted = pattern(query);
  for (let row = used.top; row <= used.bottom; row++) {
    for (let col = used.left; col <= used.right; col++) {
      const text = query.formulas
        ? typed(sought(sheet, { row, col }, query))
        : (sheet.cell(row, col)?.text ?? '');
      // From the start of the next text, whatever the last one left.
      wanted.lastIndex = 0;
      if (text && wanted.test(text)) found.push({ row, col });
    }
    yield;
  }
}

/** Every cell that matches, row by row, at once. */
export function findCells(sheet: SheetSource, query: FindQuery): Cell[] {
  const found: Cell[] = [];
  for (const steps = findSteps(sheet, query, found); !steps.next().done;);
  return found;
}

/** What was typed with every match replaced, or null when there is none. */
export function replaceIn(input: string, query: FindQuery, by: string): string | null {
  if (!query.text) return null;
  const text = typed(input);
  const changed = text.replace(pattern(query), () => by);
  if (changed === text) return null;
  return changed && marker(input) + changed;
}

/**
 * What to type into the cells to replace what matches in them, and how many days and times are left as they
 * are. That is one that would be neither any more, as removing the `/` of a date would make a large number
 * of it, and one that does not show all of itself.
 */
export function replaced(
  sheet: SheetSource,
  cells: readonly Cell[],
  query: FindQuery,
  by: string,
): { changes: CellInput[]; kept: number } {
  const changes: CellInput[] = [];
  let kept = 0;
  for (const { row, col } of cells) {
    const was = sheet.input(row, col);
    const moment = momentIn(sheet, { row, col }, was);
    if (!moment) {
      const input = replaceIn(was, query, by);
      if (input === null) continue;
      // What replaces a word looks like it.
      let runs = runsFor(was, sheet.cell(row, col));
      const from = marker(was).length;
      for (const { index, 0: found } of [...typed(was).matchAll(pattern(query))].reverse())
        runs = typedOver(runs, from + index, from + index + found.length, by);
      changes.push({ row, col, input, ...wordsFor(input, runs) });
      continue;
    }
    const text = replaceIn(sought(sheet, { row, col }, query), query, by);
    if (text === null) continue;
    const isWhole = moment.text !== null || isDayTyped(was, query);
    const input = text && (isWhole ? (sheet.momentTyped?.({ row, col }, text) ?? was) : was);
    if (input === was) kept++;
    else changes.push({ row, col, input });
  }
  return { changes, kept };
}

const before = (a: Cell, b: Cell): boolean => a.row < b.row || (a.row === b.row && a.col < b.col);

/** The first of the cells at or after a place, by a search through halves; the count when there is none. */
export function placeIn(cells: readonly Cell[], at: Cell): number {
  let [low, high] = [0, cells.length];
  while (low < high) {
    const middle = (low + high) >> 1;
    if (before(cells[middle]!, at)) low = middle + 1;
    else high = middle;
  }
  return low;
}

export const isAmong = (cells: readonly Cell[], row: number, col: number): boolean => {
  const cell = cells[placeIn(cells, { row, col })];
  return cell?.row === row && cell.col === col;
};
