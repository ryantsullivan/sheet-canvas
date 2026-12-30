import { useCallback, useEffect, useLayoutEffect, useRef, useState, type RefObject } from 'react';
import { THE_AI_FIRST } from '@canvas/design';
import { useGridState, type Cell, type GridController, type GridHandle } from '@sheet-canvas/grid';
import { plain } from './Said';
import type { ReviewSource, ReviewState, SuggestedCell, Thread } from './source';
import { CellWords } from './SuggestionItem';
import { commentAt, suggestedAt } from './overlays';
import { many } from './words';

/** What the grid tells the card, past the page, which need not draw again for it. */
export interface Pointer {
  /** The cell the pointer is over. */
  hover?: (cell: Cell | null) => void;
  /** The grid has scrolled. */
  view?: () => void;
}

const WAIT = 120;
const GAP = 6;

interface Found {
  cell: Cell;
  changes: SuggestedCell[];
  comment: Thread | null;
}

/**
 * What a suggestion would put in the cell under the pointer, or in the selected one: old and new, and
 * why. Otherwise the comment on it, with the way there. It lets clicks through, and is beside the cell
 * so that it never hides it.
 */
export function HoverCard(props: {
  state: ReviewState;
  review: ReviewSource;
  grid: GridController;
  sheet: string;
  handle: RefObject<GridHandle | null>;
  pointer: RefObject<Pointer>;
  /** Whether another card is for this cell, which a comment then leaves the place to. */
  hasOther: (row: number, col: number) => boolean;
  /** Shows a comment among the others. Left out while they are in sight already. */
  onOpen?: ((thread: string) => void) | undefined;
}) {
  const { state, review, grid, sheet, handle, pointer, hasOther, onOpen } = props;
  const [hovered, setHovered] = useState<Cell | null>(null);
  const { selection, edit } = useGridState(grid);
  const { active } = selection;
  const cell = hovered ?? active;
  // The last one the person went to counts, with the keyboard as well.
  useEffect(() => setHovered(null), [active.row, active.col]);
  const [found, setFound] = useState<Found | null>(null);
  const { row, col } = cell;
  const commented = !!onOpen;
  useEffect(() => {
    const suggested = suggestedAt(state, sheet, row, col);
    const comment = !commented || hasOther(row, col) ? null : commentAt(state, sheet, row, col);
    if (!suggested && !comment) return setFound(null);
    const timer = setTimeout(() => {
      const changes = suggested ? review.at(sheet, { row, col }) : [];
      setFound(changes.length || comment ? { cell: { row, col }, changes, comment } : null);
    }, WAIT);
    return () => clearTimeout(timer);
    // eslint-disable-next-line react-hooks/exhaustive-deps -- another card comes with a change too
  }, [state, review, sheet, row, col, commented]);

  const box = useRef<HTMLDivElement>(null);
  const place = useCallback(() => {
    const el = box.current;
    const parent = el?.offsetParent;
    if (!el || !parent || !found) return;
    const { row, col } = found.cell;
    const at = handle.current?.rectOf({ top: row, left: col, bottom: row, right: col });
    el.style.visibility = at ? 'visible' : 'hidden';
    if (!at) return;
    const right = at.x + at.width + GAP;
    const fits = right + el.offsetWidth <= parent.clientWidth;
    el.style.left = `${fits ? right : Math.max(0, at.x - el.offsetWidth - GAP)}px`;
    el.style.top = `${Math.max(0, Math.min(at.y, parent.clientHeight - el.offsetHeight - GAP))}px`;
  }, [found, handle]);
  useLayoutEffect(place, [place]);
  useEffect(() => {
    const { current } = pointer;
    current.hover = setHovered;
    current.view = place;
    return () => {
      delete current.hover;
      delete current.view;
    };
  }, [pointer, place]);

  if (!found || edit) return null;
  const { comment, changes } = found;
  const [first, ...replies] = comment?.comments ?? [];
  const isActive = found.cell.row === active.row && found.cell.col === active.col;
  if (!changes.length && first)
    return (
      <div ref={box} className="sc-hover" role="status">
        <div data-author={first.author.claude ? 'claude' : 'person'}>
          <p className="sc-hover-who">{first.author.name}</p>
          <p className="sc-hover-body">{first.author.claude ? plain(first.body) : first.body}</p>
          {replies.length > 0 && (
            <p className="sc-hover-more">{many(replies.length, 'reply', 'replies')}</p>
          )}
        </div>
        {isActive && (
          <button type="button" className="sc-link" onClick={() => onOpen?.(comment!.id)}>
            Open the comment
          </button>
        )}
      </div>
    );
  return (
    <div ref={box} className="sc-hover" role="status">
      {changes.map((change) => (
        <div
          key={`${change.id} ${change.key}`}
          data-author={change.author.claude ? 'claude' : 'person'}
        >
          <p className="sc-hover-who">
            {change.author.claude ? THE_AI_FIRST : change.author.name} suggests for {change.at}
          </p>
          <p className="dc-suggestion-change">
            <CellWords cell={change} />
          </p>
          <p>{change.reason}</p>
        </div>
      ))}
    </div>
  );
}
