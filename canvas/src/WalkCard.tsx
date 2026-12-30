import {
  Fragment,
  useCallback,
  useEffect,
  useImperativeHandle,
  useLayoutEffect,
  useRef,
  useState,
  type KeyboardEvent,
  type Ref,
  type RefObject,
} from 'react';
import { Button, IconButton } from '@canvas/design';
import { ICON_SIZE, Sparkles, X } from '@canvas/design/icons';
import type { GridController, GridHandle } from '@sheet-canvas/grid';
import { CitedText } from './CitedText';
import { litWords, placeCard, type Box, type Lit, type Walk, type WalkStop } from './walk';
import type { SheetInfo } from './workbook';

export interface WalkHandle {
  /** What is lit has moved on the screen. */
  place(): void;
}

/**
 * One stop of a walkthrough: what it is about stands out from the rest of the sheet, and a card beside it
 * says a few words. The cells can still be used while it is there.
 */
export function WalkCard(props: {
  ref: Ref<WalkHandle>;
  walk: Walk;
  at: number;
  sheets: readonly SheetInfo[];
  /** The cells on screen, or null while tiles are. */
  grid: GridController | null;
  handle: RefObject<GridHandle | null>;
  /** The id of the element with the cells or the tiles. */
  panel: string;
  /** Whether what the stop is about is on the sheet that shows. */
  isHere: boolean;
  /** Counts the times that the person asked to see a stop. */
  asked: number;
  /** Whether the person started it, so that its button takes the keys. */
  takes: boolean;
  onStep: (at: number) => void;
  /** Goes to what is lit again. */
  onShow: () => void;
  onShowCells: (address: string) => void;
  onAsk?: (() => void) | undefined;
  onClose: () => void;
}) {
  const { ref, walk, at, sheets, grid, handle, panel, isHere, asked, takes } = props;
  const { onStep, onShow, onShowCells, onAsk, onClose } = props;
  const stop = walk.stops[at]!;
  const layer = useRef<HTMLDivElement>(null);
  const card = useRef<HTMLElement>(null);
  const next = useRef<HTMLButtonElement>(null);
  const [lit, setLit] = useState<{ boxes: Box[]; area: Box; isHidden: boolean } | null>(null);

  const place = useCallback(() => {
    const [on, own] = [layer.current, card.current];
    const shown = document.getElementById(panel);
    if (!on || !own || !shown) return;
    const from = on.getBoundingClientRect();
    const boxOf = (el: Element): Box => {
      const { left, top, width, height } = el.getBoundingClientRect();
      return { x: left - from.left, y: top - from.top, width, height };
    };
    const area = boxOf(shown);
    const boxes = isHere ? stop.lit.flatMap((one) => inSight(boxFor(one), area)) : [];
    function boxFor(one: Lit): Box | null {
      if ('range' in one) {
        const rect = handle.current?.rectOf(grid?.state.merges.grow(one.range) ?? one.range);
        return rect ? { ...rect, x: rect.x + area.x, y: rect.y + area.y } : null;
      }
      const [kind, id] = 'tile' in one ? ['tile', one.tile] : ['float', one.chart];
      const el = shown!.querySelector(`[data-${kind}="${CSS.escape(id)}"]`);
      return el && boxOf(el);
    }
    setLit((was) => {
      const now = { boxes, area, isHidden: isHere && !!grid && isAllHidden(stop, grid) };
      return JSON.stringify(was) === JSON.stringify(now) ? was : now;
    });
    const to = placeCard(boxes, area, { width: own.offsetWidth, height: own.offsetHeight });
    own.style.transform = `translate(${Math.round(to.x)}px, ${Math.round(to.y)}px)`;
  }, [grid, handle, isHere, panel, stop]);
  useImperativeHandle(ref, () => ({ place }), [place]);

  // Into sight, once the grid has done its own scrolling to the cell that was selected.
  useEffect(() => {
    if (!isHere) return;
    const frame = requestAnimationFrame(() => {
      const scroll = handle.current?.scrollTo;
      for (const one of [...stop.lit].reverse()) {
        if ('range' in one) {
          // The end first, so that the start is in sight where both have no room.
          scroll?.({ row: one.range.bottom, col: one.range.right });
          scroll?.({ row: one.range.top, col: one.range.left });
        } else if ('chart' in one) {
          const float = grid?.sheet.floats?.().find(({ id }) => id === one.chart);
          if (!grid || !float) continue;
          const { rows, cols } = grid.state;
          const { row, col } = float.cell;
          scroll?.({
            row: rows.indexAt(rows.start(row) + float.height),
            col: cols.indexAt(cols.start(col) + float.width),
          });
          scroll?.(float.cell);
        } else {
          const tile = document.querySelector(`#${panel} [data-tile="${CSS.escape(one.tile)}"]`);
          tile?.scrollIntoView({ block: 'center' });
        }
      }
      place();
    });
    return () => cancelAnimationFrame(frame);
    // eslint-disable-next-line react-hooks/exhaustive-deps -- only a step or the person moves the sheet
  }, [walk.id, at, isHere, asked]);

  useLayoutEffect(place);
  useEffect(() => {
    const watch = new ResizeObserver(place);
    for (const el of [layer.current, card.current, document.getElementById(panel)])
      if (el) watch.observe(el);
    // Tiles scroll with the page of the dashboard, and move when one of them changes its height.
    document.addEventListener('scroll', place, true);
    return () => {
      watch.disconnect();
      document.removeEventListener('scroll', place, true);
    };
  }, [place, panel]);

  useEffect(() => {
    if (takes) next.current?.focus({ preventScroll: true });
  }, [takes, walk.id]);

  // The button that was pressed can go with its stop, and the keys stay on the card.
  const hadKeys = useRef(false);
  const step = (to: number) => {
    hadKeys.current = !!card.current?.contains(document.activeElement);
    onStep(to);
  };
  useLayoutEffect(() => {
    if (hadKeys.current && document.activeElement === document.body)
      next.current?.focus({ preventScroll: true });
    hadKeys.current = false;
  }, [at]);

  const last = at === walk.stops.length - 1;
  const onKeyDown = (e: KeyboardEvent) => {
    if (e.ctrlKey || e.metaKey || e.altKey || e.shiftKey) return;
    if (e.key === 'Escape') onClose();
    else if (e.key === 'ArrowRight' && !last) step(at + 1);
    else if (e.key === 'ArrowLeft' && at > 0) step(at - 1);
    else return;
    e.preventDefault();
    e.stopPropagation();
  };
  const area = lit?.area;
  const title = `Walkthrough, ${at + 1} of ${walk.stops.length}`;
  return (
    <div ref={layer} className="sc-walk-layer">
      {!!lit?.boxes.length && area && (
        <svg className="sc-walk-lights" aria-hidden="true">
          <path
            className="sc-walk-veil"
            fillRule="evenodd"
            d={[area, ...lit.boxes].map((b) => `M${b.x} ${b.y}h${b.width}v${b.height}h${-b.width}Z`).join('')} // prettier-ignore
          />
          {lit.boxes.map((box, i) => (
            <rect key={i} className="sc-walk-ring" {...box} rx={2} />
          ))}
        </svg>
      )}
      <section ref={card} className="sc-walk" aria-label={title} onKeyDown={onKeyDown}>
        <header>
          <span className="sc-walk-count">
            {at + 1} of {walk.stops.length}
          </span>
          {walk.name && <span className="sc-walk-name">{walk.name}</span>}
          <IconButton size="sm" label="Close the walkthrough" onClick={onClose}>
            <X size={ICON_SIZE.md} aria-hidden="true" />
          </IconButton>
        </header>
        <p className="sc-walk-say">
          {stop.say.map((piece, i) =>
            typeof piece === 'string' ? (
              <CitedText key={i} text={piece} sheets={sheets} onShowCells={onShowCells} />
            ) : (
              <Fragment key={i}>
                {piece.value && `${piece.words} `}
                <button
                  type="button"
                  className={piece.value ? 'sc-walk-chip' : 'sc-link'}
                  aria-label={`${piece.value || piece.words}, ${piece.address}`}
                  onClick={() => onShowCells(piece.address)}
                >
                  {piece.value || piece.words}
                </button>
              </Fragment>
            ),
          )}
        </p>
        {stop.gone ? (
          <p className="sc-walk-gone">{stop.gone}</p>
        ) : (
          <button type="button" className="sc-link sc-walk-where" onClick={onShow}>
            {litWords(stop)}
          </button>
        )}
        {lit?.isHidden && <p className="sc-walk-gone">These cells are hidden on this sheet now.</p>}
        <footer>
          {onAsk && (
            <Button size="sm" variant="ghost" onClick={onAsk}>
              <Sparkles size={ICON_SIZE.md} aria-hidden="true" />
              Ask about this
            </Button>
          )}
          <span className="sc-walk-steps">
            {at > 0 && (
              <Button size="sm" variant="ghost" onClick={() => step(at - 1)}>
                Back
              </Button>
            )}
            <Button
              ref={next}
              size="sm"
              variant="primary"
              onClick={() => (last ? onClose() : step(at + 1))}
            >
              {last ? 'Done' : 'Next'}
            </Button>
          </span>
        </footer>
      </section>
    </div>
  );
}

/** Whether a filter, a closed group or a person hides all the cells of a stop. */
function isAllHidden({ lit }: WalkStop, { state }: GridController): boolean {
  const isNone = (axis: GridController['state']['rows'], from: number, to: number) =>
    (axis.visible(from, 1) ?? Infinity) > to;
  return (
    lit.length > 0 &&
    lit.every(
      (one) =>
        'range' in one &&
        (isNone(state.rows, one.range.top, one.range.bottom) ||
          isNone(state.cols, one.range.left, one.range.right)),
    )
  );
}

/** The part of a box that shows in an area, if any does. */
function inSight(box: Box | null, area: Box): Box[] {
  if (!box) return [];
  const x = Math.max(box.x, area.x);
  const y = Math.max(box.y, area.y);
  const width = Math.min(box.x + box.width, area.x + area.width) - x;
  const height = Math.min(box.y + box.height, area.y + area.height) - y;
  return width > 0 && height > 0 ? [{ x, y, width, height }] : [];
}
