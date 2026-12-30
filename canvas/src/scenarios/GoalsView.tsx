import { useEffect, useId, useState } from 'react';
import { Button } from '@canvas/design';
import { cellName, useGridState, useSheetVersion } from '@sheet-canvas/grid';
import type { CitedCell, GoalFound, Key, Ranked, ScenarioTable, TableRow } from './source';
import { freeName, nameOf, RowName, Troubles } from './ScenariosView';
import { useJob } from './useJob';
import type { WhatIfProps } from './WhatIfPanel';
import { Choose } from '../Choose';

/** How long the workbook has to rest before the inputs are ranked again. */
const REST = 200;
const SHARES = [0.05, 0.1, 0.2, 0.5];
/** Room for a scenario's name, which is a column's header. */
const LONGEST_NAME = 80;
/** The other results that an answer tells of. */
const MOST_MOVED = 5;
const percent = (share: number) => `${Math.round(share * 100)}%`;

/** For one result: which inputs move it most, and what one of them has to be for it to reach a goal. */
export function GoalsView(props: WhatIfProps & { onKept: () => void }) {
  const { source, grid, sheet, readOnly, showing, picking, onShowCells, onRefused, say } = props;
  const id = useId();
  const version = useSheetVersion(grid.sheet);
  const { selection } = useGridState(grid);
  const [table, setTable] = useState<ScenarioTable | null>(() => source.table([]));
  // Results that the person selected, beside those that the workbook watches.
  const [own, setOwn] = useState<readonly TableRow[]>([]);
  const [chosen, setChosen] = useState<Key | null>(null);
  const [by, setBy] = useState(0.1);
  const [target, setTarget] = useState('');
  const [through, setThrough] = useState<Key | null>(null);
  const { start: rank, stop: stopRank, ...ranked } = useJob(source, 'rank');
  const { start: seek, stop: stopSeek, ...sought } = useJob(source, 'goal');

  const watched = table?.outputs ?? [];
  const results = [...watched, ...own.filter((row) => !watched.some((w) => w.key === row.key))];
  const output = results.find((row) => row.key === chosen)?.key ?? results[0]?.key ?? null;

  // Old numbers never look like new ones, so both are told to be old at once.
  useEffect(() => {
    stopRank();
    stopSeek('The workbook changed before there was an answer. Find it again.');
  }, [source, version, stopRank, stopSeek]);
  useEffect(() => {
    if (!showing) return;
    const timer = setTimeout(() => setTable((was) => source.table([]) ?? was), REST);
    return () => clearTimeout(timer);
  }, [source, version, showing]);
  useEffect(() => {
    if (!output || !showing) return;
    const timer = setTimeout(() => rank({ output, by }), REST);
    return () => clearTimeout(timer);
  }, [output, by, version, showing, rank]);

  const known = ranked.answer?.output.key === output ? ranked.answer : null;
  const inputs: CitedCell[] = known
    ? [...known.drivers, ...(known.skipped ?? []), ...(known.unmoved ?? [])]
    : [];
  const input = inputs.find((row) => row.key === through)?.key ?? inputs[0]?.key ?? null;

  const select = () => {
    const found = source.figure(sheet, selection.ranges[0]!);
    if ('why' in found) return onRefused(found.why);
    setOwn((was) => [...was.filter((row) => row.key !== found.row.key), found.row]);
    setChosen(found.row.key);
  };
  const find = () => {
    if (!output || !input || !target.trim()) return;
    seek({ output, target, input }, (found) => say(inWords(found)));
  };
  const keep = (found: GoalFound, text: string) => {
    if (readOnly) return onRefused('Scenarios cannot be changed right now, so this was not saved.');
    const names = source.table([])?.scenarios.map((s) => s.name.toLowerCase()) ?? [];
    // A label can run over several lines, and a name cannot.
    const base = `${named(found.output)} ${found.target}`.replace(/[\s\p{Cc}]+/gu, ' ');
    const name = freeName(base.slice(0, LONGEST_NAME - 4).trim(), names);
    if (!source.edit({ type: 'add', name, at: found.input.key, text })) return;
    say(`${name} is added to the scenarios.`);
    props.onKept();
  };

  if (!table) return null;
  return (
    <>
      <div className="sc-goal-field">
        <label htmlFor={`${id}-output`}>Result</label>
        {output && (
          <Choose
            id={`${id}-output`}
            value={output}
            onChange={(e) => {
              setChosen(e.target.value);
              stopSeek();
            }}
          >
            {results.map((row) => (
              <option key={row.key} value={row.key}>
                {nameOf(row, results)} ({row.at ?? row.cell})
              </option>
            ))}
          </Choose>
        )}
        {picking && (
          <Button size="sm" variant="ghost" onClick={select}>
            Use {cellName(selection.active)}
          </Button>
        )}
      </div>
      {!output && (
        <p className="sc-scenarios-empty">
          No result is watched yet. {picking ? 'Select' : 'Show the cells and select'} a cell with a
          formula to see what moves it.
        </p>
      )}
      {output && (
        <section className="sc-goal" aria-labelledby={`${id}-goal`}>
          <h3 id={`${id}-goal`}>Reach a goal</h3>
          <form
            onSubmit={(e) => {
              e.preventDefault();
              find();
            }}
          >
            <div className="sc-goal-field">
              <label htmlFor={`${id}-target`}>It should be</label>
              <input
                id={`${id}-target`}
                autoComplete="off"
                spellCheck={false}
                placeholder={known?.output.now}
                value={target}
                onChange={(e) => setTarget(e.target.value)}
              />
            </div>
            <div className="sc-goal-field">
              <label htmlFor={`${id}-input`}>By changing</label>
              <Choose
                id={`${id}-input`}
                disabled={!input}
                value={input ?? ''}
                onChange={(e) => setThrough(e.target.value)}
              >
                {inputs.map((row) => (
                  <option key={row.key} value={row.key}>
                    {nameOf(row, inputs)} ({row.at ?? row.cell})
                  </option>
                ))}
              </Choose>
              <Button size="sm" type="submit" disabled={!input || !target.trim()}>
                Find
              </Button>
            </div>
          </form>
          {sought.why && <p className="sc-scenario-problem">{sought.why}</p>}
          {sought.running && <p className="sc-scenarios-empty">Trying values…</p>}
          {!sought.running && sought.answer?.output.key === output && (
            <Goal
              found={sought.answer}
              old={sought.old}
              readOnly={readOnly}
              onKeep={(text) => keep(sought.answer!, text)}
              onShowCells={onShowCells}
            />
          )}
        </section>
      )}
      {output && (
        <section className="sc-goal" aria-labelledby={`${id}-drivers`}>
          <div className="sc-goal-field">
            <h3 id={`${id}-drivers`}>What moves it most</h3>
            <label htmlFor={`${id}-by`}>With each input changed by</label>
            <Choose id={`${id}-by`} value={by} onChange={(e) => setBy(Number(e.target.value))}>
              {SHARES.map((share) => (
                <option key={share} value={share}>
                  {percent(share)}
                </option>
              ))}
            </Choose>
          </div>
          {ranked.why && <p className="sc-scenario-problem">{ranked.why}</p>}
          {!known && !ranked.why && <p className="sc-scenarios-empty">Trying each input…</p>}
          {known && <Drivers ranked={known} old={ranked.old} onShowCells={onShowCells} />}
        </section>
      )}
    </>
  );
}

const named = (cell: CitedCell) => cell.label ?? cell.cell;

const inFull = ({ shows, exact }: { shows: string; exact?: string }) =>
  exact ? `${shows} (${exact} in full)` : shows;

function inWords(found: GoalFound): string {
  const { answer, closest, input, output, target, why } = found;
  if (answer) {
    if (isNow(found)) return `${named(output)} is ${target} already.`;
    return `${named(output)} is ${answer.output} when ${named(input)} is ${inFull(answer)} instead of ${input.now}.`;
  }
  const near = closest
    ? ` The closest is ${closest.output}, when ${named(input)} is ${inFull(closest)}.`
    : '';
  return `${why ?? ''}${near}`;
}

const isNow = ({ answer, input }: GoalFound) => answer?.shows === input.now && !answer.exact;

function Goal(props: {
  found: GoalFound;
  old: boolean;
  readOnly: boolean;
  onKeep: (text: string) => void;
  onShowCells: (address: string) => void;
}) {
  const { found, old, readOnly, onKeep, onShowCells } = props;
  const { answer, nearestWhole = [], alsoMoved = [] } = found;
  return (
    <div className="sc-goal-found" data-old={old || undefined}>
      <p>{inWords(found)}</p>
      {nearestWhole.map((near) => (
        <p key={near.typed}>
          At {near.shows}, it is {near.output}.
        </p>
      ))}
      {alsoMoved.length > 0 && (
        <ul>
          {alsoMoved.slice(0, MOST_MOVED).map((moved) => (
            <li key={moved.key}>
              {nameOf(moved, alsoMoved)} goes from {moved.from} to {moved.to}.
            </li>
          ))}
          {alsoMoved.length > MOST_MOVED && (
            <li>{alsoMoved.length - MOST_MOVED} more results move as well.</li>
          )}
        </ul>
      )}
      <Troubles of={found} onShowCells={onShowCells} />
      {old ? (
        <p>Something changed since. Find it again for the present numbers.</p>
      ) : (
        answer &&
        !isNow(found) && (
          <Button size="sm" disabled={readOnly} onClick={() => onKeep(answer.typed)}>
            Keep as a scenario
          </Button>
        )
      )}
    </div>
  );
}

/** Each input with what the result comes to at either end, the strongest first. */
function Drivers(props: { ranked: Ranked; old: boolean; onShowCells: (address: string) => void }) {
  const { ranked, old, onShowCells } = props;
  const { drivers, unmoved = [], skipped = [], notes = [], output } = ranked;
  const ends = drivers.flatMap(({ less, more }) => [less.value, more.value]);
  const all = [output.value, ...ends].filter((n) => n !== null);
  const [low, high] = [Math.min(...all), Math.max(...all)];
  const place = (n: number) => (high > low ? ((n - low) / (high - low)) * 100 : 0);
  const bar = (end: number | null) => {
    if (end === null || output.value === null) return null;
    const [a, b] = [place(output.value), place(end)].sort((a, b) => a - b) as [number, number];
    return { left: `${a}%`, width: `${b - a}%` };
  };
  return (
    <>
      {drivers.length > 0 && (
        <div
          className="sc-scenarios-scroll"
          role="group"
          aria-label="What moves it most"
          tabIndex={0}
        >
          <table data-old={old || undefined} aria-busy={old || undefined}>
            <thead>
              <tr>
                <td />
                <th scope="col">
                  <i className="sc-driver-key" data-end="less" />
                  {percent(ranked.by)} less
                </th>
                <th scope="col">
                  <i className="sc-driver-key" data-end="more" />
                  {percent(ranked.by)} more
                </th>
              </tr>
            </thead>
            <tbody>
              {drivers.map((row) => (
                <tr key={row.key}>
                  <RowName row={row} rows={drivers} onShowCells={onShowCells} />
                  {(['less', 'more'] as const).map((end) => (
                    <td key={end}>
                      {row[end].output}
                      <small>at {row[end].input}</small>
                      {end === 'more' && (
                        <span className="sc-driver-bar" aria-hidden="true">
                          {(['less', 'more'] as const).map((end) => {
                            const at = bar(row[end].value);
                            return at && <i key={end} data-end={end} style={at} />;
                          })}
                        </span>
                      )}
                    </td>
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      {unmoved.length > 0 && (
        <p className="sc-scenarios-empty">
          These do not move it: {unmoved.map((row) => nameOf(row, unmoved)).join(', ')}.
        </p>
      )}
      {skipped.map((row) => (
        <p key={row.key} className="sc-scenarios-empty">
          {nameOf(row, skipped)} was not tried. {row.why}
        </p>
      ))}
      {notes.map((note) => (
        <p key={note} className="sc-scenarios-empty">
          {note}
        </p>
      ))}
    </>
  );
}
