// The audit of an open workbook, as `crates/sheet-live/src/check.rs` writes it, and its marks on a sheet.
import type { GridOverlay, Range } from '@sheet-canvas/grid';
import { contains } from '@sheet-canvas/grid';

export type Severity = 'error' | 'warning' | 'note';

export interface FoundPlace {
  /** The id of the sheet. */
  sheet: string;
  range: Range;
  /** `'My sheet'!B4:D4` */
  address: string;
}

export interface Finding {
  rule: string;
  severity: Severity;
  message: string;
  /** What the calculation said of an error. */
  detail?: string;
  formula?: string;
  places: readonly FoundPlace[];
  /** How many more places there are than are listed. */
  more?: number;
}

export interface Checked {
  /** The most serious first. */
  findings: readonly Finding[];
  more?: number;
  notCalculated?: string;
}

/** Checks a workbook. A check that cannot be done throws an error with a sentence. */
export interface CheckSource {
  /** Changes whenever the findings may have. */
  version(): number;
  subscribe(listener: () => void): () => void;
  /** Reads the whole workbook, which takes a second or more in a large one. */
  check(): Checked;
}

export const COLORS: Record<Severity, string> = {
  error: 'var(--color-danger)',
  warning: 'var(--color-warning)',
  note: 'var(--color-text-muted)',
};

/** A mark in the corner of each cell with a finding, in the colour of the most serious one. */
export function checkOverlay(findings: readonly Finding[], sheet: string): GridOverlay | null {
  const marked = findings.flatMap(({ message, severity, places }) =>
    places.filter((at) => at.sheet === sheet).map(({ range }) => ({ range, message, severity })),
  );
  if (!marked.length) return null;
  return {
    id: 'check',
    draw(frame) {
      for (const pane of frame.view.panes) {
        const { cells } = pane;
        if (!cells) continue;
        // The least serious first, so the others lie over them.
        for (let i = marked.length - 1; i >= 0; i--) {
          const { range, severity } = marked[i]!;
          const [bottom, right] = [
            Math.min(range.bottom, cells.bottom),
            Math.min(range.right, cells.right),
          ];
          for (let row = Math.max(range.top, cells.top); row <= bottom; row++)
            for (let col = Math.max(range.left, cells.left); col <= right; col++)
              frame.mark({ row, col }, COLORS[severity], 'top-left');
        }
      }
    },
    describe(row, col) {
      const here = marked.filter(({ range }) => contains(range, row, col));
      return here.length ? here.map(({ message }) => message).join(' ') : null;
    },
  };
}
