import {
  forwardRef,
  useEffect,
  useImperativeHandle,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent,
  type RefObject,
} from 'react';
import { Button, IconButton } from '@canvas/design';
import {
  CaseSensitive,
  ChevronDown,
  ChevronUp,
  ICON_SIZE,
  Sigma,
  WholeWord,
  X,
} from '@canvas/design/icons';
import {
  findSteps,
  isAmong,
  isOneCell,
  isSelected,
  placeIn,
  replaced,
  useGridState,
  useSheetVersion,
  type Cell,
  type CellInput,
  type FindQuery,
  type GridController,
  type GridOverlay,
  type Selection,
  type SheetSource,
} from '@sheet-canvas/grid';

const WAIT = 150;
/** How long the page may be busy with a search at a time, in milliseconds. */
const SLICE = 10;
const size = { size: ICON_SIZE.lg, 'aria-hidden': true } as const;

/** A sheet to look through. */
export interface FindSheet {
  id: string;
  sheet: SheetSource;
}
export interface Replacing {
  sheet: string;
  cells: CellInput[];
}
export interface FindBarProps {
  grid: GridController;
  /** The sheet that shows. */
  open: string;
  /** The sheets that can show, in order. */
  sheets: readonly FindSheet[];
  readOnly: boolean;
  /** Whether it can replace too. */
  replacing: boolean;
  onReplacing: () => void;
  onClose: () => void;
  /** Opens another sheet at a cell. */
  onGo: (sheet: string, cell: Cell) => void;
  /** Changes cells of several sheets, as one step. False when it cannot be done now. */
  onReplace: (changes: Replacing[]) => boolean;
  /** The cells found on the sheet that shows, to mark there. */
  onFound: (cells: readonly Cell[]) => void;
}
export interface FindBarHandle {
  /** Goes back to the field, with its text selected to type over. */
  focus(): void;
}

type Found = ReadonlyMap<string, readonly Cell[]>;
const NONE: readonly Cell[] = [];

/**
 * What matches on some sheets, looked for in slices short enough that the page never waits for a large
 * one. After an edit the last results stay, as `searching`, until its sheet has been looked through again.
 */
function useFound(
  sheets: readonly FindSheet[],
  query: FindQuery,
  /** Where the person was, so that the first one found after it is the first there is. */
  began: RefObject<Spot>,
) {
  const [state, setState] = useState({
    sheets,
    query,
    found: new Map() as Found,
    searching: false,
  });
  useEffect(() => {
    const found = new Map<string, readonly Cell[]>();
    const show = (searching: boolean, part?: { on: FindSheet; cells: Cell[] } | null) => {
      const so = new Map(found);
      if (part && !so.has(part.on.id)) so.set(part.on.id, [...part.cells]);
      setState({ sheets, query, found: so, searching });
    };
    if (!query.text) return show(false);
    const from = Math.max(0, sheets.findIndex((s) => s.id === began.current.sheet)); // prettier-ignore
    const waiting = new Set([...sheets.slice(from), ...sheets.slice(0, from)]);
    let now: { on: FindSheet; steps: Generator<void>; cells: Cell[] } | null = null;
    let timer = 0;
    let busy = true;
    let told = performance.now();
    const look = () => {
      const until = performance.now() + SLICE;
      while (performance.now() < until) {
        if (!now) {
          const [on] = waiting;
          if (!on) {
            busy = false;
            return show(false);
          }
          waiting.delete(on);
          const cells = on.sheet.find?.(query);
          if (cells) {
            found.set(on.id, cells);
            continue;
          }
          const own: Cell[] = [];
          now = { on, cells: own, steps: findSteps(on.sheet, query, own) };
        }
        if (!now.steps.next().done) continue;
        found.set(now.on.id, now.cells);
        now = null;
      }
      if (until - told > 250) {
        told = until;
        show(true, now);
      }
      timer = window.setTimeout(look);
    };
    const stops = sheets.map((on) =>
      on.sheet.subscribe(() => {
        // An edit does not stop the search of its sheet, or edits that go on would never let it end.
        waiting.add(on);
        if (busy) return;
        busy = true;
        show(true);
        look();
      }),
    );
    look();
    return () => {
      for (const stop of stops) stop();
      clearTimeout(timer);
    };
  }, [sheets, query, began]);
  // Until the first slice of a new search is in, what the last one found says nothing.
  return state.sheets === sheets && state.query === query ? state : NOTHING;
}

interface Told {
  text: string;
  sheets: readonly FindSheet[];
  query: FindQuery;
  /** One of the cells, and what it was changed to. */
  sheet: SheetSource;
  cell: Cell;
  input: string;
}
/** Of dates that a replacement would make something else of, or that do not show all of themselves. */
const keptAsIs = (n: number): string =>
  n === 1
    ? 'One date or time stays as it is'
    : `${n.toLocaleString()} dates or times stay as they are`;
const NOTHING = { found: new Map() as Found, searching: true };

/** A cell of a sheet. */
interface Spot {
  sheet: string;
  cell: Cell;
}
/** How many of the cells found come before a place, going through the sheets in order. */
function before(sheets: readonly FindSheet[], found: Found, { sheet, cell }: Spot): number {
  let n = 0;
  for (const { id } of sheets) {
    const cells = found.get(id) ?? NONE;
    if (id === sheet) return n + placeIn(cells, cell);
    n += cells.length;
  }
  return n;
}
function nth(sheets: readonly FindSheet[], found: Found, n: number): Spot | null {
  for (const { id } of sheets) {
    const cells = found.get(id) ?? NONE;
    if (n < cells.length) return { sheet: id, cell: cells[n]! };
    n -= cells.length;
  }
  return null;
}

/** Finds text on the open sheet or on all of them, and replaces it. It sits under the sheet, so it hides no cell. */
export const FindBar = forwardRef<FindBarHandle, FindBarProps>(function FindBar(
  {
    grid,
    open,
    sheets: every,
    readOnly,
    replacing,
    onReplacing,
    onClose,
    onGo,
    onReplace,
    onFound,
  },
  outer,
) {
  const [text, setText] = useState('');
  const [by, setBy] = useState('');
  const [matchCase, setMatchCase] = useState(false);
  const [whole, setWhole] = useState(false);
  const [inFormulas, setInFormulas] = useState(false);
  const [all, setAll] = useState(false);
  const [everywhere, setEverywhere] = useState(false);
  // What "Replace all" did, for as long as that is still how the sheet is.
  const [told, setTold] = useState<Told | null>(null);
  const [opened, setOpened] = useState(false);
  // Only what was typed can be replaced, never the outcome of a formula.
  const formulas = inFormulas || replacing;

  // A large sheet takes a moment to look through, so the search waits for the typing to rest.
  const [wanted, setWanted] = useState('');
  useEffect(() => {
    const timer = setTimeout(() => setWanted(text), WAIT);
    return () => clearTimeout(timer);
  }, [text]);
  useSheetVersion(grid.sheet);
  const only = all ? null : open;
  const sheets = useMemo(() => every.filter((s) => !only || s.id === only), [every, only]);
  const query = useMemo<FindQuery>(
    () => ({ text: wanted, matchCase, whole, formulas }),
    // Looking on more or fewer sheets is a new search.
    [wanted, matchCase, whole, formulas, all], // eslint-disable-line react-hooks/exhaustive-deps
  );
  const state = useGridState(grid);
  const { selection } = state;
  const { active, ranges } = selection;
  // Several selected cells are where a person wants it, as in Excel, unless they say otherwise.
  const several = !all && !isOneCell(selection, state);
  const within = several && !everywhere;
  const began = useRef<Spot>({ sheet: open, cell: active });
  const { found: matches, searching } = useFound(sheets, query, began);
  const found = useMemo<Found>(() => {
    if (!within) return matches;
    const picked = { ranges } as Selection;
    const cells = (matches.get(open) ?? NONE).filter((c) => isSelected(picked, c.row, c.col));
    return new Map([[open, cells]]);
  }, [matches, within, ranges, open]);
  const here = found.get(open) ?? NONE;
  const total = sheets.reduce((n, s) => n + (found.get(s.id)?.length ?? 0), 0);
  useEffect(() => onFound(here), [here, onFound]);
  useEffect(() => () => onFound([]), [onFound]);

  /** Shows one of the cells found, around from the last to the first. */
  const goTo = (n: number) => {
    const to = nth(sheets, found, (n + total) % total);
    if (!to || !grid.commit({ focus: false })) return;
    if (to.sheet === open && within) grid.goWithin(to.cell);
    else if (to.sheet === open) grid.selectCell(to.cell);
    else onGo(to.sheet, to.cell);
  };

  // A new search shows its first match from where the person was; an edit does not move them.
  const jumped = useRef<Spot | null>(null);
  useEffect(() => {
    const to = jumped.current;
    if (to && to.sheet === open && to.cell.row === active.row && to.cell.col === active.col) return;
    jumped.current = null;
    began.current = { sheet: open, cell: active };
  }, [open, active]);
  const shown = useRef<FindQuery | null>(null);
  useEffect(() => {
    if (shown.current === query) return;
    const n = before(sheets, found, began.current);
    // Until the end is reached, one further on may still come.
    if (searching && n === total) return;
    shown.current = query;
    // It moves nobody away from a cell they are typing in.
    if (!total || grid.state.edit) return;
    jumped.current = nth(sheets, found, n % total);
    goTo(n);
  }); // prettier-ignore
  const on = isAmong(here, active.row, active.col);
  const at = before(sheets, found, { sheet: open, cell: active });
  const count =
    !wanted || text !== wanted
      ? ''
      : searching
        ? 'Searching'
        : !total
          ? 'Nothing found'
          : on
            ? `${(at + 1).toLocaleString()} of ${total.toLocaleString()}`
            : `${total.toLocaleString()} found`;

  const field = useRef<HTMLInputElement>(null);
  const focus = () => {
    field.current?.focus();
    field.current?.select();
  };
  useImperativeHandle(outer, () => ({ focus }));
  useEffect(focus, []);

  /** Whether what was found is for the text as it is now. If not, the search starts at once. */
  const settled = () => {
    if (text !== wanted) setWanted(text);
    return text === wanted;
  };
  const go = (way: 1 | -1) => {
    setTold(null);
    // A new search goes to its first match by itself.
    if (!settled()) return;
    if (total) goTo(way > 0 ? at + (on ? 1 : 0) : at - 1);
  };
  const replaceOne = () => {
    setTold(null);
    if (!settled() || !total) return;
    // What was replaced is still among the cells found, so the next one is one further.
    const { kept } = replaced(grid.sheet, on ? [active] : [], query, by);
    if (on) grid.replace([active], query, by);
    goTo(at + (on ? 1 : 0));
    const input = grid.sheet.input(active.row, active.col);
    if (kept) setTold({ text: keptAsIs(1), sheets, query, sheet: grid.sheet, cell: active, input });
  };
  const replaceAll = () => {
    if (!settled() || searching || !grid.commit({ focus: false })) return;
    let kept = 0;
    const changes = sheets.flatMap(({ id, sheet }) => {
      const { changes: cells, kept: left } = replaced(sheet, found.get(id) ?? NONE, query, by);
      kept += left;
      return cells.length ? [{ sheet: id, cells }] : [];
    });
    const [first] = changes;
    const { sheet } = sheets.find((s) => s.id === first?.sheet) ?? {};
    if (!first || !sheet) {
      if (!kept) return;
      const cell = here[0] ?? active;
      const input = grid.sheet.input(cell.row, cell.col);
      return setTold({ text: keptAsIs(kept), sheets, query, sheet: grid.sheet, cell, input });
    }
    const [cell] = first.cells;
    const was = sheet.input(cell!.row, cell!.col);
    if (!onReplace(changes)) return;
    const input = sheet.input(cell!.row, cell!.col);
    // The engine refused it, and the page says why.
    if (input === was) return;
    const n = changes.reduce((n, c) => n + c.cells.length, 0);
    const cells = n === 1 ? '1 cell' : `${n.toLocaleString()} cells`;
    const text = `Replaced in ${cells}${changes.length > 1 ? ` on ${changes.length} sheets` : ''}${kept ? `. ${keptAsIs(kept)}` : ''}`;
    setTold({ text, sheets, query, sheet, cell: cell!, input });
  };
  const holds =
    told?.sheets === sheets &&
    told.query === query &&
    told.input === told.sheet.input(told.cell.row, told.cell.col);
  const onKeyDown = (e: KeyboardEvent) => {
    if (e.nativeEvent.isComposing || e.key !== 'Escape') return;
    e.preventDefault();
    onClose();
  };
  const onEnter = (act: (e: KeyboardEvent) => void) => (e: KeyboardEvent) => {
    if (e.nativeEvent.isComposing || e.key !== 'Enter') return;
    e.preventDefault();
    act(e);
  };

  return (
    <div role="search" aria-label="Find" className="sc-find" onKeyDown={onKeyDown}>
      <input
        ref={field}
        className="sc-find-field"
        aria-label="Find"
        placeholder={all ? 'Find on all sheets' : within ? 'Find in the selection' : 'Find on this sheet'}
        spellCheck={false}
        autoComplete="off"
        value={text}
        onChange={(e) => {
          setText(e.currentTarget.value);
          setTold(null);
        }}
        onFocus={() => (began.current = { sheet: open, cell: grid.state.selection.active })}
        onKeyDown={onEnter((e) => go(e.shiftKey ? -1 : 1))}
      />
      <span role="status" className="sc-find-count">
        {holds ? told.text : count}
      </span>
      <IconButton label="Previous match" shortcut="Shift-Enter" size="sm" onClick={() => go(-1)}>
        <ChevronUp {...size} />
      </IconButton>
      <IconButton label="Next match" shortcut="Enter" size="sm" onClick={() => go(1)}>
        <ChevronDown {...size} />
      </IconButton>
      <IconButton label="Match case" size="sm" pressed={matchCase} onClick={() => setMatchCase(!matchCase)}>
        <CaseSensitive {...size} />
      </IconButton>
      <IconButton label="Match the whole cell" size="sm" pressed={whole} onClick={() => setWhole(!whole)}>
        <WholeWord {...size} />
      </IconButton>
      {!replacing && (
        <IconButton label="Look in formulas" size="sm" pressed={inFormulas} onClick={() => setInFormulas(!inFormulas)}>
          <Sigma {...size} />
        </IconButton>
      )}
      {several && (
        <label className="dc-check sc-find-all">
          <input type="checkbox" checked={within} onChange={(e) => setEverywhere(!e.target.checked)} />
          Selected cells only
        </label>
      )}
      {every.length > 1 && (
        <label className="dc-check sc-find-all">
          <input type="checkbox" checked={all} onChange={(e) => setAll(e.target.checked)} />
          All sheets
        </label>
      )}
      {replacing ? (
        <div className="sc-find-by">
          <input
            className="sc-find-field"
            aria-label="Replace with"
            // The button that opened it is gone, and the keyboard goes on here.
            autoFocus={opened}
            placeholder="Replace with"
            spellCheck={false}
            autoComplete="off"
            value={by}
            onChange={(e) => setBy(e.currentTarget.value)}
            onKeyDown={onEnter(replaceOne)}
          />
          <Button size="sm" disabled={readOnly || !text} onClick={replaceOne}>
            Replace
          </Button>
          <Button size="sm" disabled={readOnly || !text || searching} onClick={replaceAll}>
            Replace all
          </Button>
        </div>
      ) : (
        <Button size="sm" variant="ghost" onClick={() => { setOpened(true); onReplacing(); }}>
          Replace
        </Button>
      )}
      <IconButton label="Close" shortcut="Esc" size="sm" className="sc-find-close" onClick={onClose}>
        <X {...size} />
      </IconButton>
    </div>
  ); // prettier-ignore
});

/** The cells found, marked on the sheet, and in words for screen readers. */
export function foundOverlay(cells: readonly Cell[], grid: GridController): GridOverlay | null {
  if (!cells.length) return null;
  return {
    id: 'found',
    draw(frame) {
      const { ctx, view } = frame;
      const color = frame.color('var(--color-warning)');
      const { merges } = grid.state;
      for (const pane of view.panes) {
        if (!pane.cells) continue;
        const { top, bottom, left, right } = pane.cells;
        // A merged cell can begin outside of what shows, and is marked all over.
        const areas = merges
          .touching(pane.cells)
          .ranges.filter((m) => isAmong(cells, m.top, m.left));
        for (let i = placeIn(cells, { row: top, col: 1 }); i < cells.length; i++) {
          const { row, col } = cells[i]!;
          if (row > bottom) break;
          if (col < left || col > right || merges.at({ row, col })) continue;
          areas.push({ top: row, left: col, bottom: row, right: col });
        }
        ctx.save();
        ctx.beginPath();
        ctx.rect(pane.x, pane.y, pane.width, pane.height);
        ctx.clip();
        ctx.fillStyle = color;
        ctx.globalAlpha = 0.22;
        for (const area of areas) {
          const r = view.rectIn(pane, area);
          ctx.fillRect(r.x, r.y, r.width - 1, r.height - 1);
        }
        ctx.restore();
      }
    },
    describe(row, col) {
      const first = grid.state.merges.first({ row, col });
      return isAmong(cells, first.row, first.col) ? 'found' : null;
    },
  };
}
