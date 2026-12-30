import {
  forwardRef,
  useCallback,
  useEffect,
  useImperativeHandle,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from 'react';
import { Button, IconButton } from '@canvas/design';
import { ExternalLink, ICON_SIZE, Link, PencilLine, Unlink } from '@canvas/design/icons';
import {
  useGridState,
  linksOf,
  useSheetVersion,
  type Cell,
  type CellView,
  type GridController,
  type GridHandle,
} from '@sheet-canvas/grid';
import { titleOf, type ErrorFrom, type ExplainSource } from './explain';
import { addressOf, linkWords, placeIn } from './links';
import { overAt, type TypedOver } from './typedOver';

export interface CellCardHandle {
  /** The cell under the pointer, or null when it left the cells. */
  hover: (cell: Cell | null) => void;
  /** Puts the card beside its cell again, after the grid scrolled or changed size. */
  place: () => void;
}

export interface CellCardProps {
  grid: GridController;
  /** The grid that the card is inside of. */
  within: { readonly current: GridHandle | null };
  sheet: string;
  source: ExplainSource;
  /** The values of this sheet that stand where a formula was. */
  typedOver: readonly TypedOver[];
  /** Whether another card is for this cell. */
  hasOther: (row: number, col: number) => boolean;
  readOnly: boolean;
  /** Puts a formula in the place of the one in a cell. */
  onFix: (error: ErrorFrom) => void;
  onPutBack: (over: TypedOver) => void;
  onExplain: (address: string) => void;
  onShowCells: (address: string) => void;
  /** Opens where a cell leads. */
  onFollow: (cell: Cell, link: string) => void;
  onEditLink: (cell: Cell) => void;
}

/** How long a cell is pointed at or selected before its card opens, so passing by opens none. */
const OPENS = 300;
/** How long the pointer may be between the cell and the card. */
const CLOSES = 200;
const GAP = 6;

const same = (a: Cell | null, b: Cell | null) => a?.row === b?.row && a?.col === b?.col;

/**
 * Says beside a cell what is wrong with it and how to fix it, while it is selected or pointed at: an
 * error, or a value typed over a formula. Under a cell with a link, it opens the link.
 */
export const CellCard = forwardRef<CellCardHandle, CellCardProps>(function CellCard(
  {
    grid,
    within,
    sheet,
    source,
    typedOver,
    hasOther,
    readOnly,
    onFix,
    onPutBack,
    onExplain,
    onShowCells,
    onFollow,
    onEditLink,
  },
  outer,
) {
  const { selection, edit } = useGridState(grid);
  const version = useSheetVersion(grid.sheet);
  const [pointed, setPointed] = useState<Cell | null>(null);
  const [chosen, setChosen] = useState<Cell | null>(null);
  const [closed, setClosed] = useState<Cell | null>(null);
  const card = useRef<HTMLDivElement>(null);
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);

  const hasCard = useCallback(
    (cell: Cell | null): cell is Cell =>
      !!cell &&
      (grid.sheet.cell(cell.row, cell.col)?.kind === 'error' ||
        placesOf(grid.sheet.cell(cell.row, cell.col)).length > 0 ||
        !!overAt(typedOver, grid.sheet, cell.row, cell.col)),
    [grid, typedOver],
  );
  const point = useCallback(
    (cell: Cell | null) => {
      clearTimeout(timer.current);
      const next = hasCard(cell) ? cell : null;
      timer.current = setTimeout(
        () => {
          setPointed(next);
          setClosed((closed) => (next && !same(next, closed) ? null : closed));
        },
        next ? OPENS : CLOSES,
      );
    },
    [hasCard],
  );
  useEffect(() => () => clearTimeout(timer.current), []);

  const { row, col } = selection.active;
  useEffect(() => {
    // Whoever goes on with the keys has left the pointer where it was, and its card would be in the way.
    clearTimeout(timer.current);
    setPointed(null);
    setChosen(null);
    setClosed(null);
    const wait = setTimeout(() => setChosen({ row, col }), OPENS);
    return () => clearTimeout(wait);
  }, [row, col]);

  const cell =
    [pointed, chosen].find(
      (one) => hasCard(one) && !hasOther(one.row, one.col) && !same(one, closed),
    ) ?? null;
  const at = cell && !edit ? addressOf(sheet, cell) : null;
  const error = useMemo(() => {
    void version;
    if (!at) return null;
    try {
      const { error, cell } = source.explain(at);
      return error
        ? { ...error, code: cell.shows?.[0] ?? '', here: error.address === cell.address }
        : null;
    } catch {
      // The calculation is starting again, and the card comes with the next change.
      return null;
    }
  }, [source, at, version]);

  const over = cell && !edit && !error ? overAt(typedOver, grid.sheet, cell.row, cell.col) : null;

  const shown = cell && !edit && !error && !over ? grid.sheet.cell(cell.row, cell.col) : null;
  const places = placesOf(shown);
  const link = places[0];

  const place = useCallback(() => {
    const box = card.current;
    if (!box || !cell) return;
    const rect = within.current?.rectOf(grid.state.merges.area(cell));
    const room = box.parentElement!;
    box.hidden = !rect;
    if (!rect) return;
    const [width, height] = [box.offsetWidth, box.offsetHeight];
    const right = rect.x + rect.width + GAP;
    const left = rect.x - width - GAP;
    const fits = right + width <= room.clientWidth - GAP;
    // With no room on either side it goes under the cell, or over it at the lower edge.
    // A link goes under too, since what is beside it is often read next.
    const beside = link ? null : fits ? right : left >= GAP ? left : null;
    const under = rect.y + rect.height + GAP;
    const x = beside ?? Math.max(GAP, Math.min(rect.x, room.clientWidth - width - GAP));
    const lowest = room.clientHeight - height - GAP;
    const y =
      beside !== null
        ? Math.max(GAP, Math.min(rect.y, lowest))
        : under <= lowest
          ? under
          : Math.max(GAP, rect.y - height - GAP);
    box.style.translate = `${Math.round(x)}px ${Math.round(y)}px`;
  }, [cell, grid, within, link]);
  useLayoutEffect(place);
  useImperativeHandle(outer, () => ({ hover: point, place }), [point, place]);

  const close = useCallback(() => {
    // Until the pointer comes back to it, or it is selected again.
    clearTimeout(timer.current);
    setPointed(null);
    setClosed(cell);
  }, [cell]);

  // Screen readers hear it once the cell itself was read out.
  const words = error
    ? `${titleOf(error.code)}. ${wordsOf(error)}`
    : over
      ? `Typed over a formula. ${around(over)}`
      : link && `${places.length > 1 ? `Links to ${places.map(linkWords).join(', ')}. Alt+Enter opens the first` : `Link to ${linkWords(link)}. Alt+Enter opens it`}.`; // prettier-ignore
  const said = words && same(cell, chosen) ? words : null;
  useEffect(() => {
    if (said) within.current?.announce(said);
  }, [said, within]);

  useEffect(() => {
    if (!cell || !words) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') close();
    };
    document.addEventListener('keydown', onKey);
    return () => document.removeEventListener('keydown', onKey);
  }, [cell, words, close]);

  if (!cell || !at) return null;
  if (link)
    return (
      <div
        ref={card}
        role="group"
        aria-label={places.length > 1 ? 'Links' : 'Link'}
        className="sc-cell-card"
        data-link={places.length > 1 ? 'some' : ''}
        onPointerEnter={() => clearTimeout(timer.current)}
        onPointerLeave={() => point(null)}
        onMouseDown={(e) => e.preventDefault()}
      >
        {places.slice(0, MOST_LINKS).map((to) => (
          <button
            key={to}
            type="button"
            className="sc-cell-link"
            title={linkWords(to)}
            onClick={() => onFollow(cell, to)}
          >
            {placeIn(to) === null ? (
              <ExternalLink size={ICON_SIZE.sm} aria-hidden="true" />
            ) : (
              <Link size={ICON_SIZE.sm} aria-hidden="true" />
            )}
            <span>{linkWords(to)}</span>
          </button>
        ))}
        {!readOnly && shown?.ownLink && (
          <>
            <IconButton label="Change the link" size="sm" onClick={() => onEditLink(cell)}>
              <PencilLine size={ICON_SIZE.sm} aria-hidden="true" />
            </IconButton>
            <IconButton
              label="Remove the link"
              size="sm"
              onClick={() => {
                const { top, left, bottom, right } = grid.state.merges.area(cell);
                grid.sheet.apply([
                  { type: 'look', ranges: [{ top, left, bottom, right }], link: null },
                ]);
              }}
            >
              <Unlink size={ICON_SIZE.sm} aria-hidden="true" />
            </IconButton>
          </>
        )}
      </div>
    );
  if (!error && !over) return null;
  const instead = error?.here && !readOnly ? error.fix?.instead : undefined;
  return (
    <div
      ref={card}
      role="group"
      aria-label={error ? `Why this cell shows ${error.code}` : 'Typed over a formula'}
      className="sc-cell-card"
      onPointerEnter={() => clearTimeout(timer.current)}
      onPointerLeave={() => point(null)}
      // The grid keeps the focus, so typing goes on in the cell.
      onMouseDown={(e) => e.preventDefault()}
    >
      {error ? (
        <>
          <p className="sc-cell-title">
            <strong>{titleOf(error.code)}</strong>
            <span>{error.code}</span>
          </p>
          {!error.here && (
            <p>
              It began in {error.address}
              {error.label ? ` (${error.label})` : ''}.
            </p>
          )}
          <p>{plain(error.why)}</p>
          {error.detail && <p>{plain(error.detail)}</p>}
          {error.fix && <p>{error.fix.how}</p>}
        </>
      ) : (
        over && (
          <>
            <p className="sc-cell-title">
              <strong>Typed over a formula</strong>
            </p>
            <p>{around(over)}</p>
          </>
        )
      )}
      <div className="sc-cell-actions">
        {error && instead && (
          <Button size="sm" variant="primary" onClick={() => onFix(error)}>
            Change to {instead.name}
          </Button>
        )}
        {error && !error.here && (
          <Button size="sm" onClick={() => onShowCells(error.address)}>
            Go to {error.address}
          </Button>
        )}
        {error && (
          <Button
            size="sm"
            variant="ghost"
            onClick={() => {
              close();
              onExplain(at);
            }}
          >
            Explain this
          </Button>
        )}
        {over && !readOnly && (
          <Button size="sm" onClick={() => onPutBack(over)}>
            Put the formula back
          </Button>
        )}
        {over && (
          <Button size="sm" variant="ghost" onClick={close}>
            Keep the value
          </Button>
        )}
      </div>
    </div>
  );
});

/** Where a cell leads, and after that its words. */
const placesOf = (view: CellView | null): string[] => [
  ...new Set([...(view?.link ? [view.link] : []), ...linksOf(view)]),
];
/** The card has room for these; the words of the others can be pressed in the cell. */
const MOST_LINKS = 6;

const around = ({ from, formula }: TypedOver) =>
  `The cells around it have a formula. Filled from ${from}, this one would be ${formula}.`;

/** Without the marks that set off code. */
const plain = (text: string) => text.replace(/`([^`]+)`/g, '“$1”');

const wordsOf = ({ here, address, why, fix }: ErrorFrom & { here: boolean }) =>
  [!here && `It began in ${address}.`, why, fix?.how].filter(Boolean).join(' ');
