import { useEffect, useId, useLayoutEffect, useRef, useState } from 'react';
import { IconButton } from '@canvas/design';
import { Check, ICON_SIZE, X } from '@canvas/design/icons';
import { cellName, parseRange, rangeName, sameRange } from './address';
import type { GridController } from './controller';
import type { Range } from './model';
import { FormulaInput } from './FormulaInput';
import { keyOf } from './Grid';
import { pressKey } from './keyboard';
import { last, selectRange } from './selection';
import { useGridState, useSheetVersion } from './useGrid';

/** The bar above the grid: where the selection is, and what the active cell holds. */
export function FormulaBar({
  grid,
  elsewhere,
}: {
  grid: GridController;
  /**
   * Goes to cells on another sheet, for a text that means none on this one. Null when it did, and the words
   * for the person when there is no such place.
   */
  elsewhere?: ((text: string) => string | null) | undefined;
}) {
  const state = useGridState(grid);
  useSheetVersion(grid.sheet);
  const { edit, selection } = state;
  const { active } = selection;
  const field = useRef<HTMLTextAreaElement>(null);
  const inBar = edit?.place === 'bar';

  useLayoutEffect(() => {
    if (state.focus && grid.state.edit?.place === 'bar') field.current?.focus();
  }, [grid, state.focus]);

  const begin = () => {
    if (edit) {
      if (!inBar) grid.setMode('edit', 'bar');
    } else grid.startEdit({ place: 'bar', caret: field.current?.selectionStart });
  };

  return (
    <div className="sg-bar" role="group" aria-label="Formula bar">
      <NameBox grid={grid} elsewhere={elsewhere} />
      {edit && (
        <div className="sg-bar-actions">
          <IconButton size="sm" label="Cancel" shortcut="Esc" onClick={() => grid.cancelEdit()}>
            <X size={ICON_SIZE.md} />
          </IconButton>
          <IconButton size="sm" label="Enter" shortcut="Enter" onClick={() => grid.commit()}>
            <Check size={ICON_SIZE.md} />
          </IconButton>
        </div>
      )}
      <span className="sg-bar-fx" aria-hidden="true">
        fx
      </span>
      <FormulaInput
        ref={field}
        className="sg-bar-input"
        boxed
        grid={grid}
        edit={edit}
        idle={grid.sheet.input(active.row, active.col)}
        live={inBar}
        readOnly={grid.readOnly}
        aria-label={`Contents of ${cellName(edit?.cell ?? active)}`}
        onFocus={begin}
        onType={(text, start, end) => {
          begin();
          grid.type(text, start, end);
        }}
        onKeyDown={(e) => {
          if (e.nativeEvent.isComposing) return;
          if (!grid.state.edit) return;
          if (pressKey(grid, keyOf(e), { rows: 1, cols: 1 })) e.preventDefault();
        }}
      />
    </div>
  );
}

/** Shows the selected cell or range; typing an address or a name goes there. */
function NameBox({ grid, elsewhere }: Parameters<typeof FormulaBar>[0]) {
  const says = useId();
  const { selection, edit, rows, cols, merges } = useGridState(grid);
  const range = last(selection);
  const one = selection.ranges.length === 1;
  const place =
    edit || !one || merges.isOne(range)
      ? cellName(edit?.cell ?? selection.active)
      : rangeName(range, rows.count, cols.count);
  // Cells with a name of their own show it, as in Excel.
  const own =
    !edit && one
      ? grid.sheet.names?.().find(({ range: r }) => r && sameRange(merges.isOne(range) ? merges.grow(r) : r, range)) // prettier-ignore
      : undefined;
  const here = own ? own.name : place;
  const [draft, setDraft] = useState<string | null>(null);
  const [wrong, setWrong] = useState<string | null>(null);
  useEffect(() => {
    setDraft(null);
    setWrong(null);
  }, [here, grid]);

  const go = () => {
    const text = (draft ?? '').trim();
    if (!text) {
      // Nothing was typed, so it stays where it is and goes on in the sheet, as Excel does.
      setDraft(null);
      return grid.takeFocus();
    }
    const placeOf = (one: string) =>
      parseRange(one, rows.count, cols.count) ?? grid.sheet.resolveName?.(one);
    // `A1:A4, C1:C4` selects both, as in Excel.
    const parts = text.split(',').map((one) => placeOf(one.trim()));
    const [to] = parts;
    if (!to || !parts.every(Boolean)) {
      const why = elsewhere ? elsewhere(text) : 'There is no cell or name like this on the sheet.';
      if (why === null) setDraft(null);
      return setWrong(why);
    }
    // Going somewhere ends the typing, as a click on another cell does.
    if (!grid.commit({ focus: false })) return;
    setDraft(null);
    if (parts.length > 1) grid.select({ ...selectRange(parts.at(-1)!), ranges: parts as Range[] });
    else grid.selectRange(to);
    grid.takeFocus();
  };

  return (
    <div className="sg-bar-place">
      <input
        className="sg-bar-name"
        aria-label="Go to a cell, range or name"
        aria-invalid={wrong ? true : undefined}
        aria-describedby={says}
        title={own ? `${own.name} is ${place}` : undefined}
        value={draft ?? here}
        spellCheck={false}
        autoComplete="off"
        onFocus={(e) => e.currentTarget.select()}
        onChange={(e) => {
          setDraft(e.currentTarget.value);
          setWrong(null);
        }}
        onBlur={() => {
          setDraft(null);
          setWrong(null);
        }}
        onKeyDown={(e) => {
          if (e.nativeEvent.isComposing) return;
          if (e.key === 'Enter') go();
          else if (e.key === 'Escape') {
            setDraft(null);
            grid.takeFocus();
          } else return;
          e.preventDefault();
        }}
      />
      <span id={says} role="status" className="sg-bar-wrong">
        {wrong}
      </span>
    </div>
  );
}
