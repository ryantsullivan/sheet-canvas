import {
  useEffect,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent,
  type PointerEvent,
} from 'react';
import type { ChartSource, Drawing, Spot, Theme } from './model';
import { useSize } from './useSize';

export interface ChartViewProps {
  source: ChartSource;
  /** Drawn again whenever this changes. */
  version: number;
  chart: string;
  /** What is known to be wrong with it, said when it cannot be drawn. */
  problem?: string | null;
  theme: Theme;
  /** What a screen reader calls it. Without it, the chart's own words. */
  label?: string;
  /** Shows the values as a table instead. */
  asTable?: boolean;
  /** Shows the chart's title as well. */
  titled?: boolean;
  /** What a click on a mark of this category does, if anything, as a short sentence. */
  pickHint?: (category: number) => string | null;
  onPick?: (category: number) => void;
  /** Whether a filter picks this category now. The others step back. */
  isPicked?: (category: number) => boolean;
  /** Changes when the chart must be measured at once, as for printing. */
  measure?: unknown;
}

/** A chart of the workbook, with its legend and what the pointer or the arrow keys rest on. */
export function ChartView(props: ChartViewProps) {
  const { source, version, chart, problem, theme, label, asTable, titled, measure, isPicked } =
    props;
  const plot = useRef<HTMLDivElement>(null);
  const size = useSize(plot, measure);
  const drawn = useMemo((): Drawing | string | null => {
    void version;
    if (!size || size.width < 1) return null;
    try {
      // Without room for a picture there are still its words, which must not come and go with it.
      return source.chart(chart, theme, size.width, Math.max(size.height, 1));
    } catch (why) {
      return problem || (why instanceof Error ? why.message : 'This chart cannot be drawn.');
    }
  }, [source, version, chart, theme, size, problem]);
  const drawing = drawn && typeof drawn === 'object' ? drawn : null;
  const [pinned, setPinned] = useState<number | null>(null);
  const [pointed, setPointed] = useState<number | null>(null);
  const alone = pointed ?? pinned;
  // A slice is a series of its own. Categories along an axis are covered where they stand.
  const slice = drawing?.nearest ? null : drawing?.spots.find((spot) => isPicked?.(spot.index));
  const first = alone ?? slice?.values[0]?.entry ?? null;
  const only = first !== null && first < (drawing?.entries.length ?? 0) ? first : null;

  // One series comes forward and the others step back, in the picture that is there.
  useLayoutEffect(() => {
    for (const mark of plot.current?.querySelectorAll<SVGGElement>('[data-entry]') ?? [])
      mark.classList.toggle('sd-back', only !== null && mark.dataset.entry !== String(only));
  }, [only, drawing]);

  const side = drawing?.legend ?? 'none';
  return (
    <div
      className="sd-chart"
      data-legend={asTable ? 'none' : side}
      data-right={(!asTable && !drawing?.title && isScaled(drawing)) || undefined}
    >
      {titled && drawing?.title && <h2 className="sd-title">{drawing.title}</h2>}
      {drawing?.subtitle && <p className="sd-subtitle">{drawing.subtitle}</p>}
      {drawing && side !== 'none' && !asTable && (
        <ul className="sd-legend" aria-label="Legend" data-own-pointer>
          {drawing.entries.map((entry, at) => (
            <li key={at}>
              <button
                type="button"
                aria-pressed={pinned === at}
                onClick={() => setPinned(pinned === at ? null : at)}
                onPointerEnter={(e) => e.pointerType === 'mouse' && setPointed(at)}
                onPointerLeave={() => setPointed(null)}
              >
                <Swatch color={entry.color} mark={entry.mark} />
                {entry.name}
              </button>
            </li>
          ))}
        </ul>
      )}
      <div className="sd-plot" ref={plot} hidden={asTable && drawing !== null}>
        {typeof drawn === 'string' && <p className="sd-state">{drawn}</p>}
        {drawing && <Picture {...props} drawing={drawing} label={label ?? drawing.alt} />}
      </div>
      {asTable && drawing && <Values drawing={drawing} label={label ?? drawing.alt} />}
      {drawing && drawing.notes.length > 0 && <p className="sd-notes">{drawing.notes.join(' ')}</p>}
      {drawing?.source && <p className="sd-source">{drawing.source}</p>}
    </div>
  );
}

/** Whether something stands to the right of the plot, such as the numbers of a second scale. */
const isScaled = (drawing: Drawing | null) =>
  !!drawing?.nearest &&
  drawing.width - Math.max(...drawing.spots.map((spot) => spot.x + spot.width)) > 24;

function Swatch({ color, mark }: { color: string; mark: string }) {
  return <span className="sd-swatch" data-mark={mark} style={{ background: color }} aria-hidden />;
}

function Picture({
  drawing,
  label,
  pickHint,
  onPick,
  isPicked,
}: ChartViewProps & { drawing: Drawing; label: string }) {
  const [rest, setRest] = useState<{ at: number; by: 'pointer' | 'keys' } | null>(null);
  const help = useId();
  // A finger has no way to rest on a mark first, so its first tap only shows the values.
  const seen = useRef(true);
  const { spots, entries } = drawing;
  const at = rest && rest.at < spots.length ? rest.at : null;
  const spot = at === null ? null : spots[at]!;
  const byKeys = rest?.by === 'keys';
  const hint = spot && pickHint?.(spot.index);
  // Categories stand side by side, or lie over each other. The points of a scatter chart do neither.
  const [one] = spots;
  const stands = spots.every((s) => s.y === one!.y && s.height === one!.height);
  const lies = !stands && spots.every((s) => s.x === one!.x && s.width === one!.width);
  const picked = drawing.nearest && spots.some((spot) => isPicked?.(spot.index));

  const picture = useRef<HTMLDivElement>(null);
  // A touch elsewhere puts the words away, as a mouse does by leaving.
  useEffect(() => {
    if (at === null) return;
    const away = (e: Event) => {
      if (!picture.current?.contains(e.target as Node)) setRest(null);
    };
    document.addEventListener('pointerdown', away);
    return () => document.removeEventListener('pointerdown', away);
  }, [at]);

  const point = (e: PointerEvent<HTMLDivElement>): number | null => {
    const box = e.currentTarget.getBoundingClientRect();
    // A slice is whatever the pointer is on, however it is bent.
    const on = e.target instanceof Element && e.target.closest<SVGGElement>('[data-entry]');
    const slice = on && !drawing.nearest && entries[0]?.mark === 'box';
    const found = slice
      ? Number(on.dataset.entry)
      : nearest(drawing, e.clientX - box.left, e.clientY - box.top);
    setRest(found === null ? null : { at: found, by: 'pointer' });
    return found;
  };
  const keys = (e: KeyboardEvent) => {
    const last = spots.length - 1;
    if (last < 0 || e.ctrlKey || e.metaKey || e.altKey) return;
    const to = {
      ArrowRight: at === null ? 0 : Math.min(at + 1, last),
      ArrowDown: at === null ? 0 : Math.min(at + 1, last),
      ArrowLeft: at === null ? last : Math.max(at - 1, 0),
      ArrowUp: at === null ? last : Math.max(at - 1, 0),
      Home: 0,
      End: last,
    }[e.key];
    if (to !== undefined) setRest({ at: to, by: 'keys' });
    else if (e.key === 'Escape' && spot) setRest(null);
    else if ((e.key === 'Enter' || e.key === ' ') && spot && hint) onPick?.(spot.index);
    else return;
    e.preventDefault();
    e.stopPropagation();
  };
  return (
    <div
      ref={picture}
      className="sd-picture"
      role="group"
      aria-roledescription="chart"
      aria-label={label}
      aria-describedby={help}
      tabIndex={0}
      data-pick={hint ? '' : undefined}
      // What a menu that opens here is about.
      data-spot={spot?.index}
      data-said={spot ? spoken(drawing, spot) : undefined}
      onPointerMove={point}
      onPointerDown={(e) => {
        const was = at;
        const now = point(e);
        seen.current = e.pointerType === 'mouse' || was === now;
      }}
      onPointerLeave={(e) => e.pointerType === 'mouse' && setRest(null)}
      onClick={() => spot && hint && seen.current && onPick?.(spot.index)}
      onKeyDown={keys}
      onBlur={() => setRest(null)}
    >
      {/* Our own drawing: the text in it is escaped where it is made. */}
      <div className="sd-svg" aria-hidden dangerouslySetInnerHTML={{ __html: drawing.svg }} />
      {picked && (stands || lies) && (
        <svg className="sd-veil" width={drawing.width} height={drawing.height} aria-hidden>
          {spots
            .filter((spot) => !isPicked!(spot.index))
            .map(({ index, x, y, width, height }) => (
              // The values of bars that lie down can stand past the plot.
              <rect
                key={index}
                x={x}
                y={y}
                width={lies ? drawing.width - x : width}
                height={height}
              />
            ))}
        </svg>
      )}
      {picked && !stands && !lies && (
        <svg className="sd-rings" width={drawing.width} height={drawing.height} aria-hidden>
          {spots
            .filter((spot) => isPicked!(spot.index) && spot.values[0]?.at)
            .map(({ index, values }) => (
              <circle key={index} cx={values[0]!.at![0]} cy={values[0]!.at![1]} r={8} />
            ))}
        </svg>
      )}
      <span id={help} className="dc-sr-only">
        {drawing.alt !== label && `${drawing.alt.replace(/[.\s]*$/, '')}. `}
        Use the arrow keys to read its values.
      </span>
      {spot && <Rest drawing={drawing} spot={spot} hint={hint ?? null} />}
      <span className="dc-sr-only" role="status">
        {spot &&
          byKeys &&
          [spoken(drawing, spot), hint && `${hint} with Enter.`].filter(Boolean).join('. ')}
      </span>
    </div>
  );
}

function spoken({ entries }: Drawing, spot: Spot): string {
  const values = spot.values.map((value) => {
    const name = entries[value.entry]?.name;
    const text = value.share ? `${value.text}, ${value.share}` : value.text;
    return name && name !== spot.label ? `${name} ${text}` : text;
  });
  return [spot.label, ...values].filter(Boolean).join(', ');
}

/** The spot under a point, or the closest one when the chart takes a pointer anywhere. */
export function nearest(drawing: Pick<Drawing, 'spots' | 'nearest'>, x: number, y: number) {
  let found: number | null = null;
  let best = Infinity;
  drawing.spots.forEach((spot, at) => {
    const gap = (from: number, size: number, to: number) =>
      Math.max(from - to, 0, to - from - size);
    const away = Math.hypot(gap(spot.x, spot.width, x), gap(spot.y, spot.height, y));
    if (away > 0 && !drawing.nearest) return;
    // Where areas lie over each other, the one whose middle is closest.
    const middle = Math.hypot(spot.x + spot.width / 2 - x, spot.y + spot.height / 2 - y);
    const score = away * 1e4 + middle;
    if (score < best) [best, found] = [score, at];
  });
  return found as number | null;
}

/** The line and dots on the picture, and the words beside them. */
function Rest({ drawing, spot, hint }: { drawing: Drawing; spot: Spot; hint: string | null }) {
  const box = useRef<HTMLDivElement>(null);
  const marks = spot.values.filter((value) => value.at);
  const line =
    drawing.nearest && marks.some((value) => drawing.entries[value.entry]?.mark === 'line');
  const x = marks[0]?.at?.[0] ?? spot.x + spot.width / 2;
  useLayoutEffect(() => {
    const words = box.current!;
    const { offsetWidth: width, offsetHeight: height } = words;
    // Beside the marks, on the side with room, and never past the edges.
    const right = x + 12 + width <= drawing.width;
    const left = right ? x + 12 : Math.max(x - 12 - width, 0);
    const ys = marks.map((value) => value.at![1]);
    const middle = ys.length ? (Math.min(...ys) + Math.max(...ys)) / 2 : spot.y + spot.height / 2;
    const top = Math.max(0, Math.min(middle - height / 2, drawing.height - height));
    words.style.transform = `translate(${Math.round(left)}px, ${Math.round(top)}px)`;
  });
  return (
    <>
      <svg className="sd-over" width={drawing.width} height={drawing.height} aria-hidden>
        {line && <line x1={x} x2={x} y1={spot.y} y2={spot.y + spot.height} />}
        {marks
          .filter((value) => drawing.entries[value.entry]?.mark !== 'box')
          .map((value, i) => (
            <circle
              key={i}
              cx={value.at![0]}
              cy={value.at![1]}
              r={4.5}
              fill={drawing.entries[value.entry]!.color}
            />
          ))}
      </svg>
      <div className="sd-tip" ref={box} aria-hidden>
        <strong>{spot.label}</strong>
        <table>
          <tbody>
            {spot.values.map((value, i) => {
              const entry = drawing.entries[value.entry];
              return (
                <tr key={i}>
                  <td>
                    {entry && <Swatch color={value.color ?? entry.color} mark={entry.mark} />}
                  </td>
                  <td>{entry?.name !== spot.label && entry?.name}</td>
                  <td>{value.text}</td>
                  {value.share && <td>{value.share}</td>}
                </tr>
              );
            })}
          </tbody>
        </table>
        {hint && <em>{hint}</em>}
      </div>
    </>
  );
}

/** The values as a table, for whoever would rather read them. */
function Values({ drawing, label }: { drawing: Drawing; label: string }) {
  const { entries, spots } = drawing;
  // A pie has one value at each spot, and its names are the labels already.
  const slices = spots.every(
    (s) => s.values.length === 1 && entries[s.values[0]!.entry]?.name === s.label,
  );
  const columns = slices ? ['Value'] : entries.map((entry) => entry.name);
  const shares = slices && spots.some((s) => s.values[0]!.share);
  return (
    <div
      className="sd-scroll"
      tabIndex={0}
      role="group"
      aria-label={`${label}, values`}
      // So that whatever moves the chart leaves these to be scrolled and selected.
      data-own-pointer
    >
      <table className="sd-table">
        <thead>
          <tr>
            <td />
            {columns.map((name, i) => (
              <th key={i} scope="col" data-number="">
                {name}
              </th>
            ))}
            {shares && (
              <th scope="col" data-number="">
                Share
              </th>
            )}
          </tr>
        </thead>
        <tbody>
          {spots.map((spot, i) => (
            <tr key={i}>
              <th scope="row">{spot.label}</th>
              {columns.map((_, at) => {
                const value = slices ? spot.values[0] : spot.values.find((v) => v.entry === at);
                return (
                  <td key={at} data-number="">
                    {value?.text}
                  </td>
                );
              })}
              {shares && <td data-number="">{spot.values[0]!.share}</td>}
            </tr>
          ))}
        </tbody>
      </table>
      {drawing.skipped > 0 && (
        <p className="sd-state">
          {drawing.skipped.toLocaleString()} more are in between. The cells have all of them.
        </p>
      )}
    </div>
  );
}
