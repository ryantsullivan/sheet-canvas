import { useId, useState, type ReactNode } from 'react';
import { Checkbox, ColorField, Select, SidePanel, type Swatch } from '@canvas/design';
import { useTheme, type ChartSource } from '@sheet-canvas/dashboard';
import {
  shade,
  rangeName,
  type ChartChange,
  type ChartKind,
  type SeriesKind,
  type Float,
  type SheetLook,
} from '@sheet-canvas/grid';
import { useCells, useFocusIn, useShown, type CellsPanelProps } from './cellsPanel';
import { CHART_COLORS, MORE } from './colors';
import { CHARTS, ChartPicture } from './InsertMenu';
import { readNumber } from './numbers';

/** The kinds that differ only in how their parts lie, under the one that stands for them. */
const WAYS: { label: string; kinds: [ChartKind, string][] }[] = [
  {
    label: 'Columns',
    kinds: [
      ['column', 'Side by side'],
      ['column-stacked', 'Stacked'],
      ['column-stacked-100', 'Stacked to 100%'],
    ],
  },
  {
    label: 'Bars',
    kinds: [
      ['bar', 'Side by side'],
      ['bar-stacked', 'Stacked'],
      ['bar-stacked-100', 'Stacked to 100%'],
    ],
  },
  {
    label: 'Areas',
    kinds: [
      ['area', 'Behind each other'],
      ['area-stacked', 'Stacked'],
    ],
  },
  {
    label: 'Shape',
    kinds: [
      ['pie', 'Pie'],
      ['doughnut', 'Doughnut'],
    ],
  },
];
const waysOf = (kind: ChartKind) => WAYS.find(({ kinds }) => kinds.some(([one]) => one === kind));
/** Those to choose from by what they look like: one of each. */
const FAMILIES = CHARTS.filter(({ kind }) => (waysOf(kind)?.kinds[0]![0] ?? kind) === kind);
const familyOf = (kind: ChartKind) => waysOf(kind)?.kinds[0]![0] ?? kind;
const AUTOMATIC = 'automatic';
const LEGENDS: [string, string][] = [
  [AUTOMATIC, 'Automatic'],
  ['top', 'Above'],
  ['right', 'On the right'],
  ['bottom', 'Below'],
  ['none', 'No legend'],
];
const DRAWN: [string, string][] = [
  ['column', 'Columns'],
  ['line', 'A line'],
  ['area', 'An area'],
];
/** Of a waterfall: which way its steps have to go to be green. */
const GOOD: [string, string][] = [
  ['up', 'Up, as for income'],
  ['down', 'Down, as for costs'],
];
/** For columns and bars, whose values stand on either side of zero. */
const SIDES: [string, string][] = [
  ['none', 'One color'],
  ['up', 'Green above zero, red below'],
  ['down', 'Red above zero, green below'],
];
/** The kinds whose series can be measured on two scales. */
const TWO_SCALES: readonly ChartKind[] = ['combo', 'column', 'line', 'area'];
/** A pie of more has no use for a color each. */
const MOST_SLICES = 24;

/** `NaN` for what is no number. On an axis of percentages, 50 means the same as 50%. */
const numberOf = (text: string, isPercent: boolean) => {
  const number = readNumber(text.trim().replace(/%$/, ''));
  return isPercent || text.trim().endsWith('%') ? Number((number / 100).toPrecision(15)) : number;
};
const shownEnd = (end: number | null | undefined, isPercent: boolean) =>
  end === null || end === undefined ? '' : isPercent ? `${Number((end * 100).toPrecision(15))}%` : String(end); // prettier-ignore

/** A field whose words count once it is left or Enter is pressed. Escape brings back what was there. */
function Typed({
  label,
  first,
  none,
  value,
  onTake,
}: {
  label: string;
  first?: boolean;
  /** What stands in it while it is empty. */
  none: string;
  value: string;
  onTake: (text: string) => void;
}): ReactNode {
  const id = useId();
  const [typed, setTyped] = useState<string | null>(null);
  const take = () => {
    const now = typed?.trim();
    setTyped(null);
    if (now !== undefined && now !== value) onTake(now);
  };
  return (
    <>
      <label htmlFor={id}>{label}</label>
      <input
        id={id}
        data-first={first || undefined}
        className="sc-rule-field"
        autoComplete="off"
        placeholder={none}
        value={typed ?? value}
        onChange={(e) => setTyped(e.target.value)}
        onBlur={take}
        onKeyDown={(e) => {
          if (e.nativeEvent.isComposing) return;
          if (e.key === 'Enter') {
            e.preventDefault();
            take();
          } else if (e.key === 'Escape' && typed !== null) {
            e.preventDefault();
            setTyped(null);
          }
        }}
      />
    </>
  );
}

export interface ChartPanelProps extends CellsPanelProps {
  float: Float;
  look: SheetLook;
  charts: ChartSource;
  /** The sheet that it is on. */
  sheet: string;
  /** Tells why something was not done. */
  onRefused: (why: string) => void;
}

/** The colors that a chart is drawn with now. None while it cannot be drawn, which its picture tells. */
function entriesOf(charts: ChartSource, { id, width, height }: Float, theme: 'light' | 'dark') {
  try {
    return charts.chart(id, theme, width, height).entries;
  } catch {
    return [];
  }
}

/** What a chart on the sheet looks like, and which cells it draws. Each choice counts at once. */
export function ChartPanel(props: ChartPanelProps) {
  const { grid, readOnly, asked, hidden, float, look, charts, onClose, onShow, say } = props;
  const { act, rangesOf } = useCells({ grid, say });
  const { panel } = useFocusIn(asked);
  const theme = useTheme();
  const name = useId();
  const chart = float.chart!;
  const { rows, cols } = grid.state;
  // The cells may be on another sheet, where they cannot be outlined.
  const { reads } = chart;
  const here = reads?.sheet === props.sheet ? reads.range : null;
  const drawn = here && (reads!.parts ?? [here]);
  useShown(drawn, onShow);

  const change = (to: ChartChange, done: string) =>
    act([{ type: 'rechart', float: float.id, to }], done);
  const turn = (kind: ChartKind) => {
    const to = waysOf(kind)?.kinds;
    // Stacked columns become stacked bars.
    const way = chart.kind.replace(/^(column|bar|area)/, kind);
    const same = to?.find(([one]) => one === way)?.[0];
    change({ kind: same ?? kind }, 'The chart is changed.');
  };
  const redraw = () => {
    const { ranges } = grid.state.selection;
    change({ range: ranges[0]!, more: ranges.slice(1) }, 'The chart draws the selected cells.');
  };

  const ways = waysOf(chart.kind);
  const isPie = ways?.label === 'Shape';
  const isWaterfall = chart.kind === 'waterfall';
  // It draws the first series and keeps the others for when it is turned back, as a pie does.
  const colored = isWaterfall ? chart.series.slice(0, 1) : chart.series;
  const hasSides = ['column', 'bar'].includes(chart.kind) && chart.series.length === 1;
  const canSplit = TWO_SCALES.includes(chart.kind) && chart.series.length > 1;
  const entries = entriesOf(charts, float, theme);
  // Bars lie on their side.
  const isBar = familyOf(chart.kind) === 'bar';
  const [across, up] = isBar
    ? ['Title of the vertical axis', 'Title of the horizontal axis']
    : ['Title of the horizontal axis', 'Title of the vertical axis'];
  const colors: Swatch[] = [
    { value: AUTOMATIC, name: 'Automatic' },
    ...CHART_COLORS.map(([value, name]) => ({ value, name, color: shade(value, look) })),
    ...MORE.map(({ value, name }) => ({ value, name, color: value })),
  ];

  return (
    <SidePanel
      ref={panel}
      mode="panel"
      open={!hidden}
      title="Chart"
      className="sc-rules"
      tabIndex={-1}
      onClose={onClose}
      onKeyDown={(e) => {
        if (e.key !== 'Escape' || e.defaultPrevented) return;
        e.preventDefault();
        onClose();
      }}
    >
      <fieldset className="sc-rule-form" disabled={readOnly}>
        <div>
          <Typed
            label="Title"
            first
            none="No title"
            value={chart.title ?? ''}
            onTake={(title) => void change({ title }, 'Title changed.')}
          />
        </div>
        <fieldset>
          <legend>Type</legend>
          <div className="sc-chart-kinds">
            {FAMILIES.map(({ kind, name: words, picture }) => (
              <label key={kind}>
                <input
                  type="radio"
                  name={`${name}-kind`}
                  checked={familyOf(chart.kind) === kind}
                  onChange={() => turn(kind)}
                />
                <ChartPicture picture={picture} />
                {words}
              </label>
            ))}
          </div>
        </fieldset>
        {ways && (isPie || chart.series.length > 1) && (
          <div>
            <span className="sc-chart-label" aria-hidden="true">
              {ways.label}
            </span>
            <Select
              label={ways.label}
              value={chart.kind}
              options={ways.kinds}
              onChange={(kind) => change({ kind: kind as ChartKind }, 'The chart is changed.')}
            />
          </div>
        )}
        <Checkbox
          checked={chart.labels}
          mixed={!chart.labels && !!chart.someLabels}
          onChange={(labels) =>
            change({ labels }, labels ? 'The values show.' : 'The values are hidden.')
          }
        >
          Show the values
        </Checkbox>
        {isWaterfall && (
          <div>
            <span className="sc-chart-label" aria-hidden="true">
              Good is
            </span>
            <Select
              label="Good is"
              value={chart.good ?? 'up'}
              options={GOOD}
              onChange={(good) =>
                change({ good: good as 'up' | 'down' }, 'The colors are changed.')
              }
            />
          </div>
        )}
        {hasSides && (
          <div>
            <span className="sc-chart-label" aria-hidden="true">
              Colors around zero
            </span>
            <Select
              label="Colors around zero"
              value={chart.good ?? 'none'}
              options={SIDES}
              onChange={(good) =>
                change({ good: good as ChartChange['good'] }, 'The colors are changed.')
              }
            />
          </div>
        )}
        {isWaterfall && !!chart.steps?.length && (
          <fieldset>
            <legend>Totals</legend>
            {chart.steps.map(({ name: step, total }, at) => (
              <Checkbox
                key={at}
                checked={total}
                onChange={(on) => {
                  const words = step || `Bar ${at + 1}`;
                  change({ total: { at, on } }, `${words} is a ${on ? 'total' : 'step'}.`);
                }}
              >
                {step || `Bar ${at + 1}`}
              </Checkbox>
            ))}
          </fieldset>
        )}
        {(isPie || isWaterfall || chart.series.length > 1) && (
          <div>
            <span className="sc-chart-label" aria-hidden="true">
              Legend
            </span>
            <Select
              label="Legend"
              value={chart.legend ?? AUTOMATIC}
              options={LEGENDS}
              onChange={(legend) =>
                change({ legend: legend as ChartChange['legend'] }, 'The legend is changed.')
              }
            />
          </div>
        )}
        {!isPie && (
          <>
            {(
              [
                ['category', across],
                ['value', up],
                ...(chart.series.some(({ right }) => right) ? [['right', 'Title of the right axis'] as const] : []), // prettier-ignore
              ] as const
            ).map(([which, label]) => (
              <div key={which}>
                <Typed
                  label={label}
                  none="No title"
                  value={chart[which]?.title ?? ''}
                  onTake={(title) =>
                    void change({ axis: { which, title } }, 'The axis is changed.')
                  }
                />
              </div>
            ))}
            <div className="sc-chart-ends">
              {(
                [
                  ['min', 'Lowest value'],
                  ['max', 'Highest value'],
                ] as const
              ).map(([end, label]) => (
                <div key={end}>
                  <Typed
                    label={label}
                    none="Automatic"
                    value={shownEnd(chart.value?.[end], !!chart.percent)}
                    onTake={(text) => {
                      const to = text ? numberOf(text, !!chart.percent) : null;
                      if (Number.isNaN(to)) return props.onRefused(`An axis starts and ends at a number, such as 0 or ${chart.percent ? '80%' : '2,500'}.`); // prettier-ignore
                      change({ axis: { which: 'value', [end]: to } }, 'The axis is changed.');
                    }}
                  />
                </div>
              ))}
            </div>
          </>
        )}
        {isPie && entries.length > 0 && (
          <div>
            <span className="sc-chart-label" aria-hidden="true">
              Colors
            </span>
            <ul className="sc-chart-colors">
              {entries.slice(0, MOST_SLICES).map(({ name: slice, color: now }, at) => {
                const words = slice || `Slice ${at + 1}`;
                return (
                  <li key={at}>
                    <span title={words}>{words}</span>
                    <ColorField
                      label={`Color of ${words}`}
                      value={chart.slices?.[at + 1] ?? AUTOMATIC}
                      options={colors}
                      now={now}
                      disabled={readOnly}
                      onChange={(to) =>
                        change(
                          { slice: { at, color: to === AUTOMATIC ? null : to } },
                          `The color of ${words} is changed.`,
                        )
                      }
                    />
                  </li>
                );
              })}
            </ul>
          </div>
        )}
        {canSplit && (
          <div>
            <span className="sc-chart-label" aria-hidden="true">
              Series
            </span>
            <ul className="sc-chart-series">
              {chart.series.map(({ name, as, right }, at) => {
                const words = name || `Series ${at + 1}`;
                return (
                  <li key={at}>
                    <span title={words}>{words}</span>
                    {as && (
                      <Select
                        label={`${words} is drawn as`}
                        value={as}
                        options={DRAWN}
                        onChange={(to) =>
                          change({ series: { at, as: to as SeriesKind } }, `${words} is changed.`)
                        }
                      />
                    )}
                    <Checkbox
                      checked={!!right}
                      onChange={(right) =>
                        change(
                          { series: { at, right } },
                          right
                            ? `${words} has its own scale on the right.`
                            : `${words} is on the scale of the others.`,
                        )
                      }
                    >
                      Own scale on the right
                    </Checkbox>
                  </li>
                );
              })}
            </ul>
          </div>
        )}
        {!isPie && !(hasSides && chart.good) && (
          <div>
            <span className="sc-chart-label" aria-hidden="true">
              {colored.length > 1 ? 'Colors' : 'Color'}
            </span>
            <ul className="sc-chart-colors">
              {colored.map(({ name, color }, i) => {
                const words = isWaterfall ? 'Totals' : name || `Series ${i + 1}`;
                return (
                  <li key={i}>
                    <span title={words}>{words}</span>
                    <ColorField
                      label={`Color of ${words}`}
                      value={color ?? AUTOMATIC}
                      options={colors}
                      {...(entries[i] && { now: entries[i].color })}
                      disabled={readOnly}
                      onChange={(to) =>
                        change(
                          { color: { series: i, color: to === AUTOMATIC ? null : to } },
                          `The color of ${words} is changed.`,
                        )
                      }
                    />
                  </li>
                );
              })}
            </ul>
          </div>
        )}
        <div>
          <Typed
            label="Cells"
            none={reads ? 'Cells of another sheet' : 'The cells are gone'}
            value={drawn?.map((one) => rangeName(one, rows.count, cols.count)).join(', ') ?? ''}
            onTake={(text) => {
              const ranges = text ? rangesOf(text) : null;
              if (!ranges?.length) return props.onRefused('Type cells of this sheet, such as A1:C12, or A1:A12, C1:C12 for two blocks.'); // prettier-ignore
              change({ range: ranges[0]!, more: ranges.slice(1) }, 'The chart draws these cells.');
            }}
          />
          <button type="button" className="sc-link" onClick={redraw}>
            Use the selected cells
          </button>
          {!isPie && chart.kind !== 'scatter' && reads && (
            <button
              type="button"
              className="sc-link"
              onClick={() => change({ flip: true }, 'Rows and columns are switched.')}
            >
              Switch rows and columns
            </button>
          )}
        </div>
      </fieldset>
    </SidePanel>
  );
}
