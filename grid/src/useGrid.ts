import { useCallback, useMemo, useRef, useSyncExternalStore } from 'react';
import { GridController, type GridState } from './controller';
import type { SheetSource } from './model';

/** One controller for a sheet, to hand to the grid and the formula bar. */
export const useGrid = (sheet: SheetSource, readOnly = false): GridController =>
  useMemo(() => new GridController(sheet, readOnly), [sheet, readOnly]);

export const useGridState = (grid: GridController): GridState =>
  useSyncExternalStore(grid.subscribe, grid.getState);

/** A number that goes up whenever the sheet changes, to draw again what is read from it. */
export function useSheetVersion(sheet: SheetSource): number {
  const version = useRef(0);
  const subscribe = useCallback(
    (listener: () => void) =>
      sheet.subscribe(() => {
        version.current++;
        listener();
      }),
    [sheet],
  );
  return useSyncExternalStore(subscribe, () => version.current);
}
