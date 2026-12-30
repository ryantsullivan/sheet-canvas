import {
  memo,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type CSSProperties,
  type ReactNode,
} from 'react';
import clsx from 'clsx';
import { IconButton, CommandDropdown, AI_COMMANDS } from '@canvas/design';
import {
  ArrowDown,
  ArrowUp,
  ChartColumn,
  Download,
  Info,
  Lightbulb,
  Link,
  MessageSquare,
  MoreHorizontal,
  Sparkles,
  Table,
} from '@canvas/design/icons';
import { sparkShapes, type CellSpark } from '@sheet-canvas/grid/marks';
import { ChartView } from './ChartView';
import type { DashboardSource, Order, Said, Theme, TileView } from './model';
import { entriesOf, type Choice, type Choices } from './PointMenu';
import { useSize } from './useSize';

type Of<T extends TileView['type']> = Extract<TileView, { type: T }>;

/** A printed page is at least this high, turned on its side. */
const PAGE = 700;

/** What can be done with a tile, whichever way it is asked for. */
export interface TileActs {
  onAsTable: (tile: string, on: boolean) => void;
  onCsv?: (tile: TileView) => void;
  onLink?: (tile: string) => void;
  onShowCells?: (range: string) => void;
  onExplain?: (tile: string) => void;
  /** Starts a comment on a tile, or a question to Claude. */
  onComment?: (toClaude: boolean, tile: TileView) => void;
}

export interface TileProps extends TileActs {
  tile: TileView;
  source: DashboardSource;
  version: number;
  theme: Theme;
  measure?: unknown;
  /** Whether a chart shows its values instead. */
  asTable: boolean;
  /** What a click on an option of the filter with this cell does. */
  pickHint?: (cell: string, option: string) => string | null;
  /** Sets the filter with this cell from a value of a table, or takes it back. */
  onFilter?: (cell: string, value: string) => void;
  /** Whether the filter with this cell is set to this option. */
  isPicked?: (cell: string, option: string) => boolean;
  onSort: (tile: string, order: Order) => void;
  onAll: (tile: string) => void;
}

const KINDS = { kpi: 'Number', chart: 'Chart', table: 'Table', note: 'Note', unknown: 'Tile' };

/** What a tile is called. */
export const nameOf = ({ title, type }: TileView): string =>
  (title && (title.problem ?? title.text)) || KINDS[type];

/** The choices to talk about something. */
export const askChoices = (ask: ((toClaude: boolean) => void) | undefined): Choice[] =>
  ask
    ? [
        {
          label: 'Comment',
          icon: <MessageSquare size={16} />,
          keys: 'Alt-M',
          act: () => ask(false),
        },
        {
          label: AI_COMMANDS.ask,
          icon: <Sparkles size={16} />,
          keys: 'Alt-A',
          act: () => ask(true),
        },
      ]
    : [];

/** The choices of a tile's menu. */
export function tileChoices(tile: TileView, asTable: boolean, acts: TileActs): Choices {
  const cell = tile.cells[0];
  return [
    [
      tile.type === 'chart' && {
        label: asTable ? 'Show the chart' : 'Show the values',
        icon: asTable ? <ChartColumn size={16} /> : <Table size={16} />,
        act: () => acts.onAsTable(tile.id, !asTable),
      },
      !!cell &&
        acts.onExplain && {
          label: 'Explain this',
          icon: <Lightbulb size={16} />,
          act: () => acts.onExplain!(tile.id),
        },
      !!cell &&
        acts.onShowCells && {
          label: 'Show its cells',
          icon: <Info size={16} />,
          act: () => acts.onShowCells!(cell),
        },
      tile.type !== 'note' &&
        acts.onCsv && {
          label: 'Download as CSV',
          icon: <Download size={16} />,
          act: () => acts.onCsv!(tile),
        },
    ],
    askChoices(acts.onComment && ((toClaude) => acts.onComment!(toClaude, tile))),
    [
      acts.onLink && {
        label: 'Copy link to this',
        icon: <Link size={16} />,
        act: () => acts.onLink!(tile.id),
      },
    ],
  ];
}

export const Tile = memo(function Tile(props: TileProps) {
  const { tile, asTable } = props;
  const title = tile.title && (tile.title.problem ?? tile.title.text);
  const name = nameOf(tile);
  return (
    <section
      className={clsx('sd-tile', `sd-${tile.type}`)}
      aria-label={name}
      aria-busy={tile.waiting || undefined}
      data-tile={tile.id}
      tabIndex={-1}
    >
      <header className="sd-head">
        {title && <h2>{title}</h2>}
        {tile.waiting && <span className="sd-waiting">Calculating</span>}
        {tile.type !== 'unknown' && (
          <CommandDropdown
            label={`${name} options`}
            trigger={
              <IconButton label={`Options for ${name}`} size="sm" className="sd-options-button">
                <MoreHorizontal size={16} />
              </IconButton>
            }
            groups={entriesOf(tileChoices(tile, asTable, props))}
          />
        )}
      </header>
      <Body {...props} name={name} />
    </section>
  );
});

function State({ children }: { children: ReactNode }) {
  return <p className="sd-state">{children}</p>;
}

function Body(props: TileProps & { name: string }) {
  const { tile, pickHint, onFilter } = props;
  const problem = tile.problem && <State>{tile.problem}</State>;
  switch (tile.type) {
    case 'kpi':
      return tile.value === null ? problem : <Kpi {...props} tile={tile} value={tile.value} />;
    case 'chart': {
      const { filter, picks } = tile;
      return (
        <ChartView
          source={props.source}
          version={props.version}
          chart={tile.chart}
          problem={tile.problem}
          theme={props.theme}
          label={props.name}
          asTable={props.asTable}
          pickHint={(at) => (filter && picks?.[at] && pickHint?.(filter, picks[at])) || null}
          isPicked={(at) => !!filter && !!picks?.[at] && !!props.isPicked?.(filter, picks[at])}
          onPick={(at) => filter && picks?.[at] && onFilter?.(filter, picks[at])}
          measure={props.measure}
        />
      );
    }
    case 'table':
      if (tile.columns.length === 0) return problem;
      return <Rows {...props} tile={tile} />;
    case 'note':
      return problem || <Prose said={tile.text} />;
    case 'unknown':
      return problem;
  }
}

function Prose({ said }: { said: Said }) {
  return (
    <div className="sd-prose">
      {said.text.split(/\n{2,}/).map((paragraph, i) => (
        <p key={i}>{paragraph}</p>
      ))}
    </div>
  );
}

function Kpi(props: TileProps & { tile: Of<'kpi'>; value: string }) {
  const { tile, value } = props;
  const { compare, trend } = tile;
  // Beside the other value itself there is no change to point at.
  const change = compare && compare.text !== compare.other;
  const Arrow = compare?.way === 'up' ? ArrowUp : ArrowDown;
  return (
    <div className="sd-kpi-body">
      <p className="sd-value">{value}</p>
      {compare && (
        <p className="sd-compare">
          {change ? (
            <>
              <span data-good={compare.good ?? undefined}>
                {compare.way !== 'same' && <Arrow size={13} strokeWidth={2.5} aria-hidden />}
                {compare.text}
              </span>{' '}
              {compare.label || `against ${compare.other}`}
            </>
          ) : (
            `${compare.label || 'against'} ${compare.other}`
          )}
          {compare.good !== null && (
            <span className="dc-sr-only">, which is {compare.good ? 'good' : 'not good'}</span>
          )}
        </p>
      )}
      {tile.problem && <p className="sd-compare">{tile.problem}</p>}
      {trend.length > 1 && <Trend {...props} trend={trend} />}
    </div>
  );
}

function Trend({
  trend,
  source,
  version,
  theme,
  measure,
}: TileProps & { trend: readonly unknown[] }) {
  const space = useRef<HTMLDivElement>(null);
  const size = useSize(space, measure);
  const line = useMemo(() => {
    void version;
    try {
      return size && source.spark(trend, theme, size.width, size.height);
    } catch {
      // The number says enough without it.
      return null;
    }
  }, [source, version, trend, theme, size]);
  return (
    <div className="sd-spark" ref={space}>
      {line && <div dangerouslySetInnerHTML={{ __html: line }} />}
    </div>
  );
}

/** The size of a small chart in a table, with the room that its cell has around it. */
const SMALL = { width: 105, height: 24 };

function SmallChart(props: { spark: CellSpark; colors?: Readonly<Record<string, string>> }) {
  const { spark, colors } = props;
  const paint = (color: string) => colors?.[color] ?? color;
  return (
    <svg className="sd-small" {...SMALL} role="img" aria-label={spark.words}>
      {sparkShapes(spark, SMALL.width, SMALL.height).map(({ d, color, line, opacity }, i) => (
        <path
          key={i}
          d={d}
          opacity={opacity}
          strokeWidth={line}
          style={line ? { fill: 'none', stroke: paint(color) } : { fill: paint(color) }}
        />
      ))}
    </svg>
  );
}

function Rows(props: TileProps & { tile: Of<'table'> }) {
  const { tile, onSort, onAll, onFilter } = props;
  const { columns, rows, total, sort } = tile;
  const name = tile.title?.text || 'Table';
  const space = useRef<HTMLDivElement>(null);
  const scroll = useRef<HTMLDivElement>(null);
  const table = useRef<HTMLTableElement>(null);
  const paper = !!props.measure;
  const size = useSize(space, paper);
  const [most, setMost] = useState<number>();
  const [more, setMore] = useState(false);
  // On paper, the room for the headings that are repeated on each page.
  const [repeats, setRepeats] = useState(0);
  // Only whole rows show, and a shade over the last says that there are more.
  useLayoutEffect(() => {
    const high = (part: Element | null | undefined) => part?.getBoundingClientRect().height ?? 0;
    const head = high(table.current?.tHead);
    const row = high(table.current?.tBodies[0]?.rows[0]);
    const room = size?.height ?? 0;
    // On paper it is as high as its rows.
    const cut = !paper && row > 0 && high(table.current) > room + 1 && room > head + row;
    const whole = cut ? head + Math.floor((room - head) / row) * row : undefined;
    setMost(whole);
    const body = paper ? [...(table.current?.tBodies[0]?.rows ?? [])].map(high) : [];
    // A row that does not fit goes to the next page as a whole.
    const fits = Math.max(PAGE - head - Math.max(0, ...body), PAGE / 4);
    setRepeats(Math.ceil(body.reduce((sum, one) => sum + one, 0) / fits) * head);
    setMore(!!whole && scroll.current!.scrollTop + whole < high(table.current) - 1);
  }, [size, rows, paper]);
  return (
    <>
      <div
        className="sd-rows"
        ref={space}
        data-more={more || undefined}
        style={
          {
            '--sd-spare': `${most && size ? size.height - most : 0}px`,
            '--sd-repeats': `${repeats}px`,
          } as CSSProperties
        }
      >
        <div
          className="sd-scroll"
          ref={scroll}
          style={{ maxHeight: most }}
          tabIndex={0}
          role="group"
          aria-label={`${name}, rows`}
          onScroll={({ currentTarget: el }) =>
            setMore(el.scrollTop + el.clientHeight < el.scrollHeight - 1)
          }
        >
          <table className="sd-table" ref={table}>
            <thead>
              <tr>
                {columns.map((column, i) => {
                  const by = sort?.column.toLowerCase() === column.name.toLowerCase();
                  const down = by && !!sort?.descending;
                  const Arrow = down ? ArrowDown : ArrowUp;
                  return (
                    <th
                      key={i}
                      scope="col"
                      data-number={column.number ? '' : undefined}
                      aria-sort={by ? (down ? 'descending' : 'ascending') : undefined}
                    >
                      <button
                        type="button"
                        // Numbers are first asked for from the top.
                        onClick={() =>
                          onSort(tile.id, {
                            column: column.name,
                            descending: by ? !down : column.number,
                          })
                        }
                      >
                        <span>{column.name}</span>
                        <Arrow size={12} aria-hidden data-by={by || undefined} />
                      </button>
                    </th>
                  );
                })}
              </tr>
            </thead>
            <tbody>
              {rows.map((row, r) => (
                <tr key={r}>
                  {row.map((text, c) => {
                    const column = columns[c]!;
                    const pick = column.picks?.[r];
                    const spark = column.sparks?.[r];
                    if (spark)
                      return (
                        <td key={c}>
                          <SmallChart spark={spark} colors={tile.colors} />
                        </td>
                      );
                    return (
                      <td key={c} data-number={column.number ? '' : undefined}>
                        {column.filter && pick && onFilter && text ? (
                          // The filter above does the same from the keyboard, without a stop at each row.
                          <button
                            type="button"
                            tabIndex={-1}
                            className="sd-pick"
                            onClick={() => onFilter(column.filter!, pick)}
                          >
                            {text}
                          </button>
                        ) : (
                          text
                        )}
                      </td>
                    );
                  })}
                </tr>
              ))}
            </tbody>
          </table>
          {rows.length === 0 && tile.problem && <State>{tile.problem}</State>}
        </div>
      </div>
      {rows.length > 0 && (rows.length < total || tile.problem) && (
        <footer className="sd-foot">
          {rows.length < total && (
            <>
              {rows.length.toLocaleString()} of {total.toLocaleString()} rows{' '}
              {rows.length < 2000 && (
                <button type="button" onClick={() => onAll(tile.id)}>
                  Show {total > 2000 ? 'more' : 'all'}
                </button>
              )}
            </>
          )}
          {tile.problem && <span>{tile.problem}</span>}
        </footer>
      )}
    </>
  );
}
