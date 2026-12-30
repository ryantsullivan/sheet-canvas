import {
  forwardRef,
  useId,
  useImperativeHandle,
  useLayoutEffect,
  useRef,
  type TextareaHTMLAttributes,
} from 'react';
import type { Edit, GridController } from './controller';
import { FormulaHelp, describeCall, optionId, refusalId } from './FormulaHelp';
import { refColors, tokenize } from './formula';
import { callAt } from './suggest';
import { refColor, shade } from './theme';
import { addressIn, isMarked, runsFor, wordStyle, type Run } from './words';
import type { CellStyle } from './model';

type Native = Omit<TextareaHTMLAttributes<HTMLTextAreaElement>, 'value' | 'onChange' | 'onSelect'>;

export interface FormulaInputProps extends Native {
  grid: GridController;
  /** The edit it shows, when it is the field being typed in or mirrors the one that is. */
  edit: Edit | null;
  /** What it shows when nothing is being edited. */
  idle?: string;
  /** Whether this is the field with the caret, which follows the places set by F4 and pointing. */
  live: boolean;
  /** Whether a long text scrolls in this element, rather than in one around it. */
  boxed?: boolean;
  onType: (text: string, start: number, end: number) => void;
}

/**
 * A text field whose references are coloured like the ranges they stand for. The colours are drawn in
 * a copy of the text behind a real textarea, so the caret, input methods and copying stay native.
 */
export const FormulaInput = forwardRef<HTMLTextAreaElement, FormulaInputProps>(
  function FormulaInput(
    { grid, edit, idle = '', live, onType, className, boxed = false, ...rest },
    outer,
  ) {
    const field = useRef<HTMLTextAreaElement>(null);
    const behind = useRef<HTMLPreElement>(null);
    useImperativeHandle(outer, () => field.current!);
    const listId = useId();
    const offered = live ? edit?.suggestions : null;
    const call = live && edit ? callAt(edit.text, edit.start) : null;
    const refused = live && !!edit?.refused;
    const text = edit ? edit.text : idle;
    const { row, col } = grid.state.selection.active;
    const runs = edit?.runs ?? runsFor(idle, idle ? grid.sheet.cell(row, col) : null);

    // Only a caret placed from outside the field; the field's own moves are already there.
    const placed = useRef(0);
    useLayoutEffect(() => {
      const count = edit?.placed ?? 0;
      if (live && edit && count !== placed.current)
        field.current?.setSelectionRange(edit.start, edit.end);
      placed.current = count;
    }, [live, edit]);

    return (
      <div className={`sg-input ${className ?? ''}`} data-formula-box={boxed || undefined}>
        <pre ref={behind} className="sg-input-colors" aria-hidden="true">
          {isMarked(runs) || (edit && Object.keys(edit.strip).length) ? (
            <Words runs={runs} grid={grid} style={edit ? grid.typedStyle(edit) : {}} />
          ) : (
            <Colored text={text} grid={grid} />
          )}
          {/* A last empty line only takes up room when something follows it. */}
          {'\u200b'}
        </pre>
        <textarea
          ref={field}
          className="sg-input-field"
          rows={1}
          spellCheck={false}
          autoComplete="off"
          autoCapitalize="off"
          {...rest}
          aria-autocomplete="list"
          aria-controls={offered ? listId : undefined}
          aria-activedescendant={
            offered && offered.index >= 0 ? optionId(listId, offered.index) : undefined
          }
          aria-invalid={refused || undefined}
          aria-describedby={refused ? refusalId(listId) : undefined}
          value={text}
          onPaste={(e) => {
            const to = addressIn(e.clipboardData.getData('text/plain'));
            if (live && to && grid.pasteAddress(to)) {
              e.preventDefault();
            } else rest.onPaste?.(e);
          }}
          onChange={(e) => {
            const t = e.currentTarget;
            onType(t.value, t.selectionStart, t.selectionEnd);
          }}
          onSelect={(e) => {
            const t = e.currentTarget;
            if (live) grid.setCaret(t.selectionStart, t.selectionEnd);
          }}
          onScroll={(e) => {
            if (behind.current) behind.current.scrollTop = e.currentTarget.scrollTop;
          }}
        />
        {/* There before it has something to say, since only a change is sure to be read out. */}
        <div role="status" className="dc-sr-only">
          {call && describeCall(call)}
        </div>
        {live && edit && <FormulaHelp grid={grid} edit={edit} text={behind} listId={listId} />}
      </div>
    );
  },
);

/** Words with their own looks, drawn so that each is as wide as in the field over them. */
function Words({ runs, grid, style }: { runs: readonly Run[]; grid: GridController; style: CellStyle }) {
  return runs.map((run, i) => {
    const { bold, italic, underline, strike } = wordStyle(style, run);
    const color = run.color ?? (run.link && 'accent');
    const line = [underline && 'underline', strike && 'line-through'].filter(Boolean).join(' ');
    return (
      <span
        key={i}
        className="sg-input-words"
        data-bold={bold || undefined}
        data-italic={italic || undefined}
        style={{ ...(color && { color: shade(color, grid.look) }), ...(line && { textDecoration: line }) }}
      >
        {run.text}
      </span>
    );
  });
} // prettier-ignore

function Colored({ text, grid }: { text: string; grid: GridController }) {
  const colors = refColors(text, (name) => !!grid.sheet.resolveName?.(name));
  if (!colors.size) return text;
  return tokenize(text).map((t) => {
    const color = colors.get(t.start);
    return color === undefined ? (
      t.text
    ) : (
      <span key={t.start} data-ref-color={color % 6} style={{ color: refColor(color) }}>
        {t.text}
      </span>
    );
  });
}
