// Values that stand where a formula was, or should be: found some time after each change, marked in the
// corner of their cells, and put back from the card beside them.
import { useEffect, useState } from 'react';
import type { GridOverlay, SheetSource } from '@sheet-canvas/grid';
import type { ExplainSource } from './explain';

export interface TypedOver {
  /** The id of its sheet. */
  sheet: string;
  row: number;
  col: number;
  /** A cell with the formula, such as `C2`. */
  from: string;
  /** The formula it would have. */
  formula: string;
  /** What stands there instead, to tell when rows moved and another value does. */
  input?: string;
}

/** How long to wait after a change before looking again, in milliseconds. */
const SETTLE = 400;
/** Looking reads the whole workbook, and nobody can type meanwhile. This is as long as it may take. */
const QUICK = 60;

const NONE: readonly TypedOver[] = [];

export function useTypedOver(
  source: ExplainSource | undefined,
  sheetOf: (id: string) => SheetSource,
): readonly TypedOver[] {
  const [found, setFound] = useState(NONE);
  useEffect(() => {
    // One slow look can be chance, or the code getting going. After two, the workbook is too large to
    // be read at each change, and the panel that checks it finds the same cells when asked.
    let slow = 0;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const look = () => {
      const from = performance.now();
      try {
        const next = (source?.typedOver() ?? NONE).map((one) => ({
          ...one,
          input: sheetOf(one.sheet).input(one.row, one.col),
        }));
        setFound((was) => (JSON.stringify(was) === JSON.stringify(next) ? was : next));
      } catch {
        // The calculation is starting again, and tells of a change when it has.
      }
      slow = performance.now() - from > QUICK ? slow + 1 : 0;
    };
    const later = () => {
      clearTimeout(timer);
      // What was found last may have moved.
      if (slow > 1) setFound(NONE);
      else timer = setTimeout(look, SETTLE);
    };
    later();
    const stop = source?.subscribe(later);
    return () => {
      clearTimeout(timer);
      stop?.();
    };
  }, [source, sheetOf]);
  return found;
}

/** Whether a value still stands there: rows may have moved since it was found. */
const holdsValue = (sheet: SheetSource, { row, col, input }: TypedOver) => {
  const now = sheet.input(row, col);
  return !!now && !now.startsWith('=') && (input === undefined || now === input);
};

export function overAt(
  found: readonly TypedOver[],
  sheet: SheetSource,
  row: number,
  col: number,
): TypedOver | undefined {
  return found.find((one) => one.row === row && one.col === col && holdsValue(sheet, one));
}

/** A mark in the corner of each cell, for those of one sheet. */
export function typedOverlay(found: readonly TypedOver[], sheet: SheetSource): GridOverlay | null {
  if (!found.length) return null;
  return {
    id: 'typed-over',
    draw(frame) {
      for (const { cells } of frame.view.panes) {
        if (!cells) continue;
        for (const one of found) {
          const { row, col } = one;
          if (row < cells.top || row > cells.bottom || col < cells.left || col > cells.right)
            continue;
          if (holdsValue(sheet, one)) frame.mark(one, 'var(--color-warning)', 'top-left');
        }
      }
    },
    describe: (row, col) =>
      overAt(found, sheet, row, col) ? 'typed over, the cells around it have a formula' : null,
  };
}
