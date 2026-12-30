import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
  type CSSProperties,
} from 'react';
import { flushSync } from 'react-dom';
import { IconButton, THE_AI } from '@canvas/design';
import { Lightbulb } from '@canvas/design/icons';
import { choicesFor, partAt, type Part } from './boardMenu';
import { Controls, type Tried } from './Controls';
import { ALL, Filters } from './Filters';
import { GAP, UNIT, columnsFor, spans, unitsFor } from './layout';
import type {
  Asked,
  Board,
  DashboardSource,
  Explained,
  FilterValue,
  Order,
  TileView,
} from './model';
import { PointMenu, copy } from './PointMenu';
import { Tile } from './Tile';
import { useTheme } from './theme';
import { useSize } from './useSize';

/** A sheet of paper, in pixels between its margins. */
const PAPER = 720;

/** How wide a dashboard is, from which on its controls stand beside the tiles. */
const BESIDE = 1100;

export interface DashboardProps {
  source: DashboardSource;
  /** Filters cannot be set, as while the engine is away. */
  readOnly?: boolean;
  /** The tile to go to, as when a link names one. */
  goTo?: string | null;
  /** Called once it went there, or found no such tile. */
  onArrive?: (found: boolean) => void;
  /** The tile that the person is in now, or null when they are in none. */
  onTile?: (tile: TileView | null) => void;
  /** The address that opens the dashboard at a tile. */
  linkTo?: (tile: string) => string;
  /** Shows a range in the cells behind the dashboard. */
  onShowCells?: (range: string) => void;
  /** Shows all the cells behind the dashboard. */
  onCells?: () => void;
  /** Explains how figures came to be. */
  onExplain?: (what: Explained) => void;
  /** Starts a comment on a tile or, without one, on the dashboard; or a question to Claude. */
  onComment?: (toClaude: boolean, tile: TileView | null) => void;
  /** Called with the order and the length of its tables, at first and whenever they change. */
  onAsked?: (asked: Asked) => void;
}

/** A sheet as a dashboard. It holds no numbers of its own: everything comes from the workbook. */
export function Dashboard(props: DashboardProps) {
  const { source, readOnly, goTo, onArrive, linkTo, onShowCells, onCells, onExplain, onComment } =
    props;
  const version = useSyncExternalStore(source.subscribe, source.version, source.version);
  const [asked, setAsked] = useState<Asked>({});
  const [said, setSaid] = useState('');
  const { onAsked } = props;
  useEffect(() => onAsked?.(asked), [onAsked, asked]);
  const chosenTheme = useTheme();
  const printing = usePrinting();
  const theme = printing ? 'light' : chosenTheme;
  const root = useRef<HTMLDivElement>(null);
  const size = useSize(root, printing);
  const columns = columnsFor(printing ? PAPER : (size?.width ?? 1200));

  const read = useMemo((): Board | string => {
    void version;
    try {
      const board = source.board(asked);
      if (!printing) return board;
      // Paper has no button for the rows that are left out.
      return source.board({ ...asked, all: board.tiles.map((tile) => tile.id) });
    } catch (why) {
      return words(why);
    }
  }, [source, version, asked, printing]);
  const board = typeof read === 'string' ? null : read;

  const choose = useCallback(
    (values: { filter: string; value: FilterValue }[]) => {
      // A panel may have been open since before.
      if (readOnly) return setSaid('The filters cannot be changed right now.');
      try {
        source.choose(values);
        setSaid('');
      } catch (why) {
        setSaid(words(why));
      }
    },
    [source, readOnly],
  );
  const onTry = useCallback(
    (values: Tried, more?: boolean) => {
      if (readOnly) return 'The controls cannot be changed right now.';
      try {
        source.choose(values, more);
        return null;
      } catch (why) {
        return words(why);
      }
    },
    [source, readOnly],
  );
  const filters = board?.filters;
  const onFilter = useCallback(
    (cell: string, value: string) => {
      const filter = filters?.find((filter) => filter.cell === cell);
      if (filter) choose([{ filter: cell, value: same(filter.value, value) ? ALL : value }]);
    },
    [filters, choose],
  );
  /** What picking an option of a filter does, as the rest of a sentence. */
  const pickWords = useCallback(
    (cell: string, option: string) => {
      const filter = filters?.find((filter) => filter.cell === cell);
      if (!filter) return null;
      return same(filter.value, option)
        ? `show every ${filter.label.toLowerCase()}`
        : `show only ${option}`;
    },
    [filters],
  );
  const isPicked = useCallback(
    (cell: string, option: string) =>
      same(filters?.find((filter) => filter.cell === cell)?.value ?? '', option),
    [filters],
  );
  const pickHint = useCallback(
    (cell: string, option: string) => {
      const words = pickWords(cell, option);
      return words && `Click to ${words}`;
    },
    [pickWords],
  );
  // The charts that show their values as a table instead.
  const [tables, setTables] = useState<readonly string[]>([]);
  const onAsTable = useCallback((tile: string, on: boolean) => {
    setTables((tables) => (on ? [...tables, tile] : tables.filter((id) => id !== tile)));
  }, []);
  const onSort = useCallback((tile: string, order: Order) => {
    setAsked((asked) => ({ ...asked, sorts: { ...asked.sorts, [tile]: order } }));
  }, []);
  const onAll = useCallback((tile: string) => {
    setAsked((asked) => ({ ...asked, all: [...(asked.all ?? []), tile] }));
  }, []);
  const onCsv = useCallback(
    (tile: TileView) => {
      try {
        save(`${tile.title?.text || tile.id}.csv`, source.csv!(tile.id, asked));
        setSaid('');
      } catch (why) {
        setSaid(words(why));
      }
    },
    [source, asked],
  );
  const explainTile = useCallback(
    (tile: string) => onExplain?.({ tile, asked }),
    [onExplain, asked],
  );
  const onLink = useCallback(
    async (tile: string) => setSaid((await copy(linkTo!(tile), 'The link')).words),
    [linkTo],
  );

  const ready = board !== null && size !== null;
  const found = useRef<() => void>(undefined);
  useEffect(() => () => found.current?.(), []);
  useEffect(() => {
    if (!goTo || !ready) return;
    const tile = root.current?.querySelector<HTMLElement>(`[data-tile="${CSS.escape(goTo)}"]`);
    if (tile) {
      found.current?.();
      tile.scrollIntoView({ block: 'center' });
      tile.focus({ preventScroll: true });
      tile.classList.add('sd-found');
      const done = setTimeout(() => found.current?.(), 2000);
      // Not when `goTo` changes: whoever gave it can take it back on arrival.
      found.current = () => {
        clearTimeout(done);
        tile.classList.remove('sd-found');
      };
    }
    onArrive?.(!!tile);
  }, [goTo, ready]); // eslint-disable-line react-hooks/exhaustive-deps

  const widths = board ? spans(board.tiles, columns) : [];
  const hasControls = !!board && board.controls.length > 0;
  const beside = hasControls && !printing && (size?.width ?? 1200) >= BESIDE;
  const picks = readOnly ? {} : { pickHint, onFilter };
  const acts = {
    onAsTable,
    onCsv: source.csv && onCsv,
    onLink: linkTo && onLink,
    onShowCells,
    onExplain: onExplain && explainTile,
    onComment,
  };
  const offer = (part: Part) =>
    choicesFor(board, part, {
      ...acts,
      readOnly: !!readOnly,
      tables,
      pickWords,
      onFilter,
      onSort,
      choose,
      onCopy: (text, name) => void copy(text, name).then(({ words }) => setSaid(words)),
      onCells,
      explain: onExplain,
      onAsk: onComment && ((toClaude) => onComment(toClaude, null)),
    });
  const menu = { look: (on: Element) => partAt(board, on), offer };
  if (!board)
    return (
      <PointMenu {...menu}>
        <div className="sd-board" ref={root}>
          <p className="sd-state">{read as string}</p>
        </div>
      </PointMenu>
    );
  return (
    <PointMenu {...menu}>
      <div
        className="sd-board"
        ref={root}
        data-printing={!!printing || undefined}
        style={{ '--sd-paper': `${PAPER}px` } as CSSProperties}
        onFocus={({ target }) => {
          // A menu of a tile lies elsewhere in the page.
          if (!root.current?.contains(target)) return;
          const id = target.closest<HTMLElement>('[data-tile]')?.dataset.tile;
          props.onTile?.(board.tiles.find((tile) => tile.id === id) ?? null);
        }}
      >
        <header className="sd-top">
          <div className="sd-names">
            <h1>{board.title}</h1>
            {board.subtitle && <p>{board.subtitle.problem ?? board.subtitle.text}</p>}
          </div>
          <Filters filters={board.filters} readOnly={readOnly} onChoose={choose} />
        </header>
        <p className="sd-said" role="status">
          {said}
        </p>
        {(board.takeaway?.problem ?? board.takeaway?.text) && (
          <p
            className={board.takeaway.problem ? 'sd-takeaway sd-missing' : 'sd-takeaway'}
            // It says what comes of moving a control.
            aria-live={hasControls ? 'polite' : undefined}
          >
            {board.takeaway.problem ?? board.takeaway.text}
            {board.takeaway.cell && onExplain && (
              <IconButton
                label="Explain this"
                size="sm"
                className="sd-explain"
                onClick={() => onExplain({ cell: board.takeaway!.cell! })}
              >
                <Lightbulb size={16} />
              </IconButton>
            )}
          </p>
        )}
        {[...board.problems, ...(board.title_problem ? [board.title_problem] : [])].map(
          (problem) => (
            <p className="sd-problem" key={problem}>
              {problem}
            </p>
          ),
        )}
        <div className="sd-body" data-beside={beside || undefined}>
          {hasControls && (
            <Controls
              controls={board.controls}
              presets={board.presets}
              readOnly={readOnly}
              canKeep={!source.passing}
              onTry={onTry}
            />
          )}
          <div
            className="sd-grid"
            style={{
              gridTemplateColumns: `repeat(${columns}, minmax(0, 1fr))`,
              gridAutoRows: UNIT,
              columnGap: GAP,
            }}
          >
            {board.tiles.map((tile, i) => (
              <Slot
                key={tile.id}
                tile={tile}
                width={widths[i]!}
                // Paper does not scroll, so a table is as high as its rows there.
                free={
                  tile.height === null ||
                  (printing > 0 && (tile.type === 'table' || tables.includes(tile.id)))
                }
                measure={printing}
              >
                <Tile
                  tile={tile}
                  source={source}
                  version={version}
                  theme={theme}
                  measure={printing}
                  asTable={tables.includes(tile.id)}
                  isPicked={isPicked}
                  pickHint={picks.pickHint}
                  onFilter={picks.onFilter}
                  onSort={onSort}
                  onAll={onAll}
                  {...acts}
                />
              </Slot>
            ))}
            {board.tiles.length === 0 && (
              <p className="sd-state sd-bare">
                This dashboard has no tiles yet. Ask {THE_AI} to add some.
              </p>
            )}
          </div>
        </div>
      </div>
    </PointMenu>
  );
}

/** A tile's place in the grid. One as high as its words is measured. */
function Slot({
  tile,
  width,
  free,
  measure,
  children,
}: {
  tile: TileView;
  width: number;
  /** As high as what is in it. */
  free: boolean;
  measure: unknown;
  children: React.ReactNode;
}) {
  const inner = useRef<HTMLDivElement>(null);
  const size = useSize(inner, measure);
  const units = free ? Math.ceil(((size?.height ?? 40) + GAP) / UNIT) : unitsFor(tile.height ?? 0);
  return (
    <div
      className="sd-slot"
      data-free={free || undefined}
      style={{ gridColumn: `span ${width}`, gridRow: `span ${units}`, paddingBottom: GAP }}
    >
      <div ref={inner}>{children}</div>
    </div>
  );
}

const words = (why: unknown) => (why instanceof Error ? why.message : 'Something went wrong.');
const same = (a: string, b: string) => a.toLowerCase() === b.toLowerCase();

function save(name: string, text: string) {
  // The mark tells spreadsheet programs that the text is UTF-8.
  const url = URL.createObjectURL(new Blob(['\ufeff', text], { type: 'text/csv;charset=utf-8' }));
  const link = document.createElement('a');
  link.href = url;
  link.download = name.replace(/[\\/:*?"<>|]/g, ' ').trim() || 'values.csv';
  link.click();
  setTimeout(() => URL.revokeObjectURL(url), 10_000);
}

/** Above zero while the page is being printed: on paper everything is light and as wide as a page. */
function usePrinting(): number {
  const [printing, setPrinting] = useState(0);
  useEffect(() => {
    const root = document.documentElement;
    let was: string | undefined;
    const before = () => {
      was = root.dataset.theme;
      root.dataset.theme = 'light';
      // The browser takes the page as it is when this returns.
      flushSync(() => setPrinting(1));
      // Tiles are measured again now that what is in them is as high as it will be.
      flushSync(() => setPrinting(2));
    };
    const after = () => {
      if (was === undefined) delete root.dataset.theme;
      else root.dataset.theme = was;
      setPrinting(0);
    };
    addEventListener('beforeprint', before);
    addEventListener('afterprint', after);
    return () => {
      removeEventListener('beforeprint', before);
      removeEventListener('afterprint', after);
    };
  }, []);
  return printing;
}
