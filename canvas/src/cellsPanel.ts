// What the panels beside the sheet have in common: each sets something for cells that are typed in it.
import {
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  type FocusEvent,
  type RefObject,
} from 'react';
import {
  contains,
  parseRange,
  rangeName,
  useGridState,
  useSheetVersion,
  type GridController,
  type GridOverlay,
  type Range,
  type SheetEdit,
  type SheetSource,
} from '@sheet-canvas/grid';

const NONE: readonly Range[] = [];

/** Outlines the cells of what is open in a panel. */
export function panelOverlay(ranges: readonly Range[], words: string): GridOverlay | null {
  if (!ranges.length) return null;
  return {
    id: 'panel',
    draw: (frame) => {
      for (const range of ranges)
        frame.outline(range, { color: 'var(--color-accent)', width: 1.5, dashed: true });
    },
    describe: (row, col) => (ranges.some((range) => contains(range, row, col)) ? words : null),
  };
}

export interface CellsPanelProps {
  grid: GridController;
  readOnly: boolean;
  /** The person opened the panel just now, so the focus goes there. It is not so when another sheet shows. */
  asked: RefObject<boolean>;
  /** Another panel is in front of it. */
  hidden: boolean;
  onClose: () => void;
  /** The cells of what is open, to outline them on the sheet. */
  onShow: (ranges: readonly Range[]) => void;
  say: (text: string) => void;
}

/** Changes the sheet. False when the workbook refused, which the page tells. */
export function change(sheet: SheetSource, edits: SheetEdit[]): boolean {
  let taken = false;
  const stop = sheet.subscribe(() => (taken = true));
  sheet.apply(edits);
  stop();
  return taken;
}

/** `where` is the cells as typed, or null while nothing is open. */
export function useCells({ grid, say }: Pick<CellsPanelProps, 'grid' | 'say'>) {
  const { sheet } = grid;
  const { rows, cols } = useGridState(grid);
  useSheetVersion(sheet);
  const nameOf = (range: Range) => rangeName(range, rows.count, cols.count);
  return {
    nameOf,
    selected: () => grid.state.selection.ranges.map(nameOf).join(', '),
    /** The ranges that a text names, or null when a part of it names none. */
    rangesOf: (where: string): readonly Range[] | null => {
      const read = where.split(',').map((text) => {
        const plain = text.trim();
        return parseRange(plain, rows.count, cols.count) ?? sheet.resolveName?.(plain) ?? null;
      });
      return read.every((range) => range !== null) ? read : null;
    },
    /** Changes the sheet. False when the workbook refused, which the page tells. */
    act: (edits: SheetEdit[], done: string): boolean => {
      const taken = change(sheet, edits);
      if (taken) say(done);
      return taken;
    },
  };
}

/** Outlines cells for as long as the panel is there. */
export function useShown(ranges: readonly Range[] | null, onShow: CellsPanelProps['onShow']) {
  const key = JSON.stringify(ranges ?? NONE);
  const shown = useMemo(() => JSON.parse(key) as readonly Range[], [key]);
  useEffect(() => onShow(shown), [shown, onShow]);
  useEffect(() => () => onShow(NONE), [onShow]);
}

const IN_WORDS = 'textarea, input:not([type]), input[type="text"]';

/**
 * Takes what is changed in a form as it is changed, without a button: a choice at once, and text when
 * its field is left. Returns the handler for a field that loses the focus.
 */
export function useTaking(on: boolean, value: unknown, take: () => void): (e: FocusEvent) => void {
  const key = JSON.stringify(value);
  const seen = useRef(key);
  useEffect(() => {
    if (seen.current === key || document.activeElement?.matches(IN_WORDS)) return;
    seen.current = key;
    if (on) take();
  });
  return (e) => {
    if (!on || seen.current === key || !e.target.matches(IN_WORDS)) return;
    seen.current = key;
    take();
  };
}

/**
 * Moves the focus in a panel: `focus` takes selectors, and the first that is there and can takes it.
 * `onAgain` is for a panel that is asked for once more while it waits behind another.
 */
export function useFocusIn(asked: RefObject<boolean>, onAgain?: () => void) {
  const made = useRef(false);
  const panel = useRef<HTMLDivElement>(null);
  const focus = useRef<string[]>([]);
  useLayoutEffect(() => {
    if (asked.current) {
      focus.current = ['[data-first]'];
      if (made.current) onAgain?.();
    }
    made.current = true;
    asked.current = false;
  });
  useLayoutEffect(() => {
    // Once what it asks for is there. An effect that is not a layout effect may still be waiting from
    // an earlier drawing, and would then look for it too soon.
    if (!focus.current.length) return;
    const found = focus.current.map((one) => panel.current?.querySelector<HTMLElement>(one));
    (found.find((el) => el && !el.matches(':disabled')) ?? panel.current)?.focus();
    focus.current = [];
  });
  return { panel, focus };
}
