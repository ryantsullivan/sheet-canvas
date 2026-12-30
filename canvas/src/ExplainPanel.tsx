import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { Button, SidePanel } from '@canvas/design';
import { ChevronRight, ICON_SIZE, Table, TriangleAlert } from '@canvas/design/icons';
import { CitedText } from './CitedText';
import {
  nameOf,
  valueOf,
  type Cited,
  type ErrorFrom,
  type ExplainSource,
  type Explanation,
  type Figures,
  type Spot,
  type Step,
} from './explain';
import type { SheetInfo } from './workbook';

/** How long the panel waits after a change before it reads again: large workbooks take a while. */
const SETTLE = 200;

export interface ExplainPanelProps {
  source: ExplainSource;
  sheets: readonly SheetInfo[];
  /** Where the person is, and how they came there. Never empty. */
  trail: readonly Step[];
  onTrail: (trail: readonly Step[]) => void;
  /** Shows cells on their sheet. False when they cannot be shown now. */
  onShowCells: (range: string) => boolean;
  /** Puts a formula in the place of the one with the error. Left out while nothing can be changed. */
  onFix?: ((error: ErrorFrom) => void) | undefined;
  onClose: () => void;
}

interface Shown {
  heading: string;
  figures?: Figures;
  explanation?: Explanation;
  /** The value as the tile shows it, which can be in a number format of its own. */
  shows?: string | undefined;
  problem?: string;
}

/** Takes a figure back to its formula, the cells it reads and the typed values under it. */
export function ExplainPanel({
  source,
  sheets,
  trail,
  onTrail,
  onShowCells,
  onFix,
  onClose,
}: ExplainPanelProps) {
  const [version, readAgain] = useSettled(source);
  const step = trail[trail.length - 1]!;
  const from = trail[trail.length - 2];
  const shown = useMemo(() => {
    void version;
    return read(source, step, from);
  }, [source, step, from, version]);
  const { heading, figures, explanation, shows, problem } = shown;

  // A tile stays the same place when its table gets another order.
  const place = 'cell' in step ? step : step.request;
  const title = useRef<HTMLHeadingElement>(null);
  const panel = useRef<HTMLDivElement>(null);
  useEffect(() => {
    panel.current?.scrollTo({ top: 0 });
    // A menu that opened the panel first gives the focus back to its button, just after it is gone.
    // It does so in a timer, so the focus is asked for in one that comes after it.
    let clear = 0;
    let after = 0;
    const settle = () => {
      clear = document.querySelector('[role="menu"]') ? 0 : clear + 1;
      if (clear < 3) frame = requestAnimationFrame(settle);
      else after = window.setTimeout(() => title.current?.focus({ preventScroll: true }));
    };
    let frame = requestAnimationFrame(settle);
    return () => {
      cancelAnimationFrame(frame);
      clearTimeout(after);
    };
  }, [place]);

  const showCells = (cells: Cited) => {
    let { address } = cells;
    if (source.version() !== version) {
      readAgain();
      const now = read(source, step, from);
      // The cell that is explained is followed to where it is now.
      if (cells === explanation?.cell) address = now.explanation?.cell.address ?? '';
      else if (!isStill(now, address, nameOf(cells))) return;
    }
    open(address);
  };
  const open = (address: string) => {
    if (!address || !onShowCells(address)) return;
    // Where the panel lies over the sheet, it would cover them.
    if (panel.current && getComputedStyle(panel.current).position === 'absolute') onClose();
  };
  const go = (cell: string, name?: string, called = name) => {
    // Rows may just have moved, and then the address is of another cell than the one that shows.
    if (source.version() !== version) {
      readAgain();
      if (!isStill(read(source, step, from), cell, called)) return;
    }
    onTrail([...trail, name ? { cell, name } : { cell }]);
  };
  const cited = (text: string, formula = false) => (
    <CitedText
      text={text}
      sheets={sheets}
      here={explanation?.spot[0]}
      formula={formula}
      onShowCells={(address) => {
        if (source.version() !== version) {
          readAgain();
          // A text that is the same still means the same cells, since it follows them.
          const now = read(source, step, from).explanation;
          if (![now?.formula, now?.error?.why, ...(now?.notes ?? [])].includes(text)) return;
        }
        open(address);
      }}
    />
  );
  const list = (all: readonly (Cited & { source?: string })[]) => (
    <ul>
      {all.map((one) => {
        const range = one.filled !== undefined;
        return (
          <Row
            key={one.address}
            name={nameOf(one)}
            value={valueOf(one)}
            under={[one.address, one.source && `Source: ${one.source}`]}
            range={range}
            onClick={() => (range ? showCells(one) : go(one.address, undefined, nameOf(one)))}
          />
        );
      })}
    </ul>
  );

  return (
    <SidePanel
      ref={panel}
      mode="panel"
      open
      title="Explanation"
      className="sc-explain"
      onClose={onClose}
    >
      {trail.length > 1 && (
        <button
          type="button"
          className="sc-link sc-back"
          onClick={() => onTrail(trail.slice(0, -1))}
        >
          <ChevronRight size={ICON_SIZE.md} aria-hidden="true" />
          Back
        </button>
      )}
      <h3 ref={title} tabIndex={-1}>
        {heading}
      </h3>
      {problem && <p>{problem}</p>}
      {explanation && (
        <How {...{ explanation, shows, list, go, cited, onShowCells: showCells, onFix }} />
      )}
      {figures?.groups.map((group, at) => (
        <details key={`${at} ${group.name}`} open={!explanation}>
          <summary>
            <ChevronRight size={ICON_SIZE.sm} aria-hidden="true" />
            {group.name}
          </summary>
          <ul>
            {group.figures.map((figure) => (
              <Row
                key={figure.cell}
                name={figure.name}
                value={figure.shows}
                onClick={() => go(figure.cell, `${group.name}, ${figure.name}`)}
              />
            ))}
          </ul>
          {!!group.more && <p>{group.more.toLocaleString()} more are not listed.</p>}
        </details>
      ))}
      {figures && !explanation && !problem && figures.groups.length === 0 && (
        <p>There are no numbers here to explain.</p>
      )}
    </SidePanel>
  );
}

function How({
  explanation,
  shows,
  list,
  go,
  cited,
  onShowCells,
  onFix,
}: {
  explanation: Explanation;
  /** As the tile shows it. */
  shows: string | undefined;
  list: (all: readonly Cited[]) => ReactNode;
  go: (cell: string) => void;
  /** A text with its cells as links. */
  cited: (text: string, formula?: boolean) => ReactNode;
  onShowCells: (cells: Cited) => void;
  onFix: ExplainPanelProps['onFix'];
}) {
  const { cell, kind, formula, withValues, error, reads, inputs, feeds, readBy } = explanation;
  const more = (n: number | undefined) =>
    !!n && <p>{`${n.toLocaleString()} more ${n === 1 ? 'is' : 'are'} not listed.`}</p>;
  return (
    <>
      <p className="sc-explain-value">{shows || valueOf(cell)}</p>
      <button type="button" className="sc-link" onClick={() => onShowCells(cell)}>
        {cell.address}
      </button>
      {explanation.notCalculated && <p>{explanation.notCalculated}</p>}
      {error && (
        <div className="sc-explain-error">
          <TriangleAlert size={ICON_SIZE.lg} aria-hidden="true" />
          <div>
            <p>{cited(error.why)}</p>
            {error.detail && <p>{error.detail}</p>}
            {error.fix && <p>{error.fix.how}</p>}
            {error.fix?.instead && onFix && (
              <Button size="sm" onClick={() => onFix(error)}>
                Change to {error.fix.instead.name}
              </Button>
            )}
            {error.address !== cell.address && (
              <p>
                It began in{' '}
                <button type="button" className="sc-link" onClick={() => go(error.address)}>
                  {error.address}
                </button>
              </p>
            )}
          </div>
        </div>
      )}
      {kind === 'typed' && <p>This value was typed in. No formula stands behind it.</p>}
      {explanation.source && <p>Source: {explanation.source}</p>}
      {kind === 'blank' && <p>This cell is empty.</p>}
      {formula && (
        <Part title="Formula">
          <code>{cited(formula, true)}</code>
        </Part>
      )}
      {withValues && (
        <Part title="With its values">
          <code>{withValues}</code>
        </Part>
      )}
      {explanation.notes?.map((note) => (
        <p key={note}>{cited(note)}</p>
      ))}
      {reads && <Part title="Cells it reads">{list(reads)}</Part>}
      {inputs && (
        <Part title="Typed values it rests on">
          {list(inputs)}
          {more(explanation.moreInputs)}
        </Part>
      )}
      {feeds && (
        <Part title="Results it feeds">
          {list(feeds)}
          {more(explanation.moreFeeds)}
        </Part>
      )}
      {!feeds && readBy > 0 && (
        <p>
          {readBy === 1 ? 'One formula reads it.' : `${readBy.toLocaleString()} formulas read it.`}
        </p>
      )}
    </>
  );
}

const Part = ({ title, children }: { title: string; children: ReactNode }) => (
  <section>
    <h4>{title}</h4>
    {children}
  </section>
);

function Row({
  name,
  value,
  under = [],
  range,
  onClick,
}: {
  name: string;
  value: string;
  under?: readonly (string | undefined)[];
  /** Whether it opens the cells, because there are many of them. */
  range?: boolean;
  onClick: () => void;
}) {
  const Icon = range ? Table : ChevronRight;
  return (
    <li>
      <button type="button" className="sc-explain-row" onClick={onClick}>
        <span className="sc-explain-name">{name}</span>
        <span className="sc-explain-shows">{value}</span>
        <Icon size={ICON_SIZE.md} aria-hidden="true" />
        {under
          .filter((text) => text && text !== name)
          .map((text) => (
            <span className="sc-explain-under" key={text}>
              {text}
            </span>
          ))}
      </button>
    </li>
  );
}

/** Whether an address that was picked is still the one of what was called so, and of nothing else. */
function isStill({ figures, explanation }: Shown, cell: string, called?: string): boolean {
  const { reads = [], inputs = [], feeds = [], error } = explanation ?? {};
  const cited = [...reads, ...inputs, ...feeds, ...(error ? [error] : [])];
  const all = [
    ...cited.map((one) => ({ cell: one.address, name: nameOf(one) })),
    ...(figures?.groups ?? []).flatMap((group) =>
      group.figures.map((one) => ({ cell: one.cell, name: `${group.name}, ${one.name}` })),
    ),
  ];
  const same = all.filter((one) => (called ? one.name === called : one.cell === cell));
  return same.length > 0 && same.every((one) => one.cell === cell);
}

/** What a cell is called and shows on the tile it was picked from, which a filter can change. */
function onTile(source: ExplainSource, from: Step | undefined, cell: Cited) {
  if (!from || 'cell' in from) return;
  try {
    for (const { name, figures } of source.figures(from.sheet, from.tile, from.asked).groups) {
      const figure = figures.find((one) => one.cell === cell.address);
      if (figure) return { heading: `${name}, ${figure.name}`, shows: figure.shows };
    }
  } catch {
    // The tile is gone, and the cell is still there.
  }
  return;
}

/** The cells of the steps, to go on with when rows are inserted above them. */
const SPOTS = new WeakMap<Step, Spot>();

function read(source: ExplainSource, step: Step, from?: Step): Shown {
  let heading = 'cell' in step ? (step.name ?? step.cell) : 'This tile';
  let figures: Figures | undefined;
  try {
    if (!('cell' in step)) {
      figures = source.figures(step.sheet, step.tile, step.asked);
      heading = figures.title ?? heading;
    }
    const cell = 'cell' in step ? step.cell : figures?.main;
    if (!cell) return { heading, ...(figures && { figures }) };
    const explanation = source.explain(cell, SPOTS.get(step));
    // A tile names its cell itself, so only what was picked is followed.
    if ('cell' in step) SPOTS.set(step, explanation.spot);
    const { cell: cited } = explanation;
    if ('cell' in step)
      return { explanation, heading: nameOf(cited), ...onTile(source, from, cited) };
    return { heading, explanation, shows: figures?.shows, ...(figures && { figures }) };
  } catch (why) {
    const problem = why instanceof Error ? why.message : 'Something went wrong.';
    return { heading, problem, ...(figures && { figures }) };
  }
}

/** The version of the source to show, soon after it changed, and a way to have the newest at once. */
function useSettled(source: ExplainSource): [version: number, readAgain: () => void] {
  const [shown, setShown] = useState(() => source.version());
  const readAgain = useCallback(() => setShown(source.version()), [source]);
  useEffect(() => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    const later = () => {
      timer ??= setTimeout(() => {
        timer = undefined;
        readAgain();
      }, SETTLE);
    };
    // It may have changed since it was first read.
    later();
    const stop = source.subscribe(later);
    return () => {
      clearTimeout(timer);
      stop();
    };
  }, [source, readAgain]);
  return [shown, readAgain];
}
