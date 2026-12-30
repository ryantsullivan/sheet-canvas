import type { ReactNode } from 'react';
import { BarInsert, CommandDropdown, MenuPictures, offer } from '@canvas/design';
import { ICON_SIZE, Table } from '@canvas/design/icons';
import { useGridState, type ChartKind, type GridController } from '@sheet-canvas/grid';

const bars = (...tops: number[]) =>
  tops.map((y, i) => <rect key={i} x={5 + i * 8} y={y} width={5} height={25 - y} />);
/** The kinds that a selection is made into, each as it looks. Others are Claude's to ask for. */
export const CHARTS: { kind: ChartKind; name: string; picture: ReactNode }[] = [
  { kind: 'column', name: 'Column', picture: <g>{bars(15, 9, 12, 4)}</g> },
  {
    kind: 'column-stacked',
    name: 'Stacked',
    picture: (
      <>
        <g>{bars(17, 14, 15, 11)}</g>
        <g data-second="">
          {[11, 7, 9, 3].map((y, i) => (
            <rect key={i} x={5 + i * 8} y={y} width={5} height={[5, 6, 5, 7][i]} />
          ))}
        </g>
      </>
    ),
  },
  {
    kind: 'bar',
    name: 'Bar',
    picture: [26, 18, 12].map((width, i) => (
      <rect key={i} x={5} y={4 + i * 7.5} width={width} height={5} />
    )),
  },
  { kind: 'line', name: 'Line', picture: <path data-line="" d="M5 20 13 12 21 16 35 5" /> },
  {
    kind: 'area',
    name: 'Area',
    picture: (
      <>
        <path data-second="" d="M5 20 13 12 21 16 35 5V25H5Z" />
        <path data-line="" d="M5 20 13 12 21 16 35 5" />
      </>
    ),
  },
  {
    kind: 'pie',
    name: 'Pie',
    picture: (
      <>
        <circle data-second="" cx={20} cy={14} r={11} />
        <path d="M20 14V3A11 11 0 0 1 29.5 19.5Z" />
      </>
    ),
  },
  {
    kind: 'scatter',
    name: 'Scatter',
    picture: [
      [8, 20],
      [14, 15],
      [18, 18],
      [23, 10],
      [28, 12],
      [33, 5],
    ].map(([x, y]) => <circle key={x} cx={x} cy={y} r={2} />),
  },
  {
    kind: 'combo',
    name: 'Combo',
    picture: (
      <>
        <g data-second="">{bars(17, 12, 15, 9)}</g>
        <path data-line="" d="M6 12 15 6 23 9 32 3" />
      </>
    ),
  },
  {
    kind: 'waterfall',
    name: 'Waterfall',
    picture: (
      <>
        <path d="M5 13H10V25H5ZM29 9H34V25H29Z" />
        <path data-second="" d="M13 6H18V13H13ZM21 6H26V9H21Z" />
      </>
    ),
  },
];

export type SparkKind = 'line' | 'column' | 'winloss';
/** The small charts that fit in a cell. */
export const SPARKS: { kind: SparkKind; name: string; picture: ReactNode }[] = [
  { kind: 'line', name: 'Line sparklines', picture: <path d="M2 11 5.5 6.5 9 9 14 3.5" /> },
  {
    kind: 'column',
    name: 'Column sparklines',
    picture: <path d="M3 13V9M6.5 13V6M10 13V8M13.5 13V3" strokeWidth={2} />,
  },
  {
    kind: 'winloss',
    name: 'Win or loss sparklines',
    picture: <path d="M3 7.5V3.5M6.5 7.5V3.5M10 8.5V12.5M13.5 7.5V3.5" strokeWidth={2} />,
  },
];

/** What a kind of chart looks like. */
export const ChartPicture = ({ picture }: { picture: ReactNode }) => (
  <svg className="sc-chart-kind" viewBox="0 0 40 28" aria-hidden="true">
    {picture}
  </svg>
);

/** What is added is filled in, and what is there already is an outline. */
const icon = (added: string, there: string) => (
  <svg
    width={ICON_SIZE.md}
    height={ICON_SIZE.md}
    viewBox="0 0 16 16"
    fill="none"
    stroke="currentColor"
    strokeWidth={1.3}
    strokeLinejoin="round"
    aria-hidden="true"
  >
    <path d={added} fill="currentColor" />
    <path d={there} />
  </svg>
);
const ROW = icon('M2 2.5H14V5.5H2Z', 'M2 8.5H14V13.5H2ZM2 11H14');
const COLUMN = icon('M2.5 2H5.5V14H2.5Z', 'M8.5 2H13.5V14H8.5ZM11 2V14');
const CHECKBOX = icon('', 'M3 3H13V13H3ZM5.5 8L7.3 9.8L10.7 6.2');
const SHEET = icon('M2 11.5H8V14H2Z', 'M2 11.5V2H14V11.5H8');

export interface InsertMenuProps {
  /** The open sheet's cells, or null while its dashboard shows. */
  grid: GridController | null;
  readOnly: boolean;
  onChart: (kind: ChartKind) => void;
  onSparks: (kind: SparkKind) => void;
  /** Left out where tables cannot be made. */
  onTable?: (() => void) | undefined;
  onSheet: () => void;
  /** Gives the keyboard to a chart that was made. */
  onCharted: () => void;
  /** Gives it to the cells. */
  onDone: () => void;
}

/** What can be put into the workbook, with charts to choose by what they look like. */
export function InsertMenu(props: InsertMenuProps) {
  return props.grid ? <OnCells {...props} grid={props.grid} /> : <Insert {...props} />;
}

/** Not every selection has room for new rows and columns, so the menu follows it. */
function OnCells(props: InsertMenuProps & { grid: GridController }) {
  useGridState(props.grid);
  return <Insert {...props} />;
}

function Insert({
  grid,
  readOnly,
  onChart,
  onSparks,
  onTable,
  onSheet,
  onCharted,
  onDone,
}: InsertMenuProps) {
  // The page shows what was added a moment later, and only then can it have the keyboard.
  const then = (act: () => void, next: () => void) => () => {
    act();
    setTimeout(next);
  };
  const line = (axis: 'row' | 'col', icon: ReactNode, name: string) =>
    grid &&
    offer(
      axis,
      name,
      then(() => grid.insertLines(axis), onDone),
      {
        icon,
        enabled: grid.canInsertLines(axis),
      },
    );
  const others = [
    grid &&
      onTable && {
        ...offer('table', 'Table', onTable, {
          icon: <Table size={ICON_SIZE.md} aria-hidden="true" />,
        }),
        keys: 'Mod-Alt-T',
      },
    grid && offer('checkbox', 'Checkboxes', then(() => grid.insertChecks(), onDone), { icon: CHECKBOX }), // prettier-ignore
    line('row', ROW, 'Row above'),
    line('col', COLUMN, 'Column to the left'),
    offer('sheet', 'Sheet', then(onSheet, onDone), { icon: SHEET }),
  ];
  const charts = CHARTS.map(({ kind, name, picture }) =>
    offer(
      kind,
      name,
      then(() => onChart(kind), onCharted),
      {
        icon: <ChartPicture picture={picture} />,
      },
    ),
  );
  const sparks = SPARKS.map(({ kind, name, picture }) =>
    offer(
      kind,
      name,
      then(() => onSparks(kind), onDone),
      {
        icon: (
          <svg
            width={ICON_SIZE.md}
            height={ICON_SIZE.md}
            viewBox="0 0 16 16"
            fill="none"
            stroke="currentColor"
            strokeWidth={1.5}
            strokeLinejoin="round"
            aria-hidden="true"
          >
            {picture}
          </svg>
        ),
      },
    ),
  );
  return (
    <CommandDropdown
      label="Insert"
      disabled={readOnly}
      trigger={<BarInsert disabled={readOnly} />}
      before={
        grid
          ? (choose) => (
              <MenuPictures
                label="Chart of the selected cells"
                commands={charts}
                choose={choose}
                across={3}
                named
              />
            )
          : undefined
      }
      groups={[
        ...(grid ? [sparks] : []),
        others.filter((one) => one !== null && one !== undefined),
      ]}
    />
  );
}
