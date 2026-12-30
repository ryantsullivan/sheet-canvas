import { useEffect, useRef, useState, type ReactNode } from 'react';
import { Button, IconButton, Menu, MenuItem, THE_AI, sendsWords } from '@canvas/design';
import { ICON_SIZE, MoreHorizontal, Plus, X } from '@canvas/design/icons';
import { cellName, useGridState, useSheetVersion } from '@sheet-canvas/grid';
import { Field } from './Field';
import type { Cells, CitedCell, Key, Outcome, Scenario, ScenarioEdit } from './source';
import { useScenarios, type Known } from './useScenarios';
import type { WhatIfProps } from './WhatIfPanel';

/** The column of a scenario that has no value yet, and so is not in the workbook. */
const NEW = '+';

/** The workbook as it stands and its scenarios as columns: the inputs they change, and what follows. */
export function ScenariosView(
  props: WhatIfProps & {
    id: string;
    focusPanel: () => void;
    wide: boolean;
    onWide: (wide: boolean) => void;
  },
) {
  const { id, source, grid, sheet, readOnly, showing, picking, onShowCells, onRefused, say } =
    props;
  const { focusPanel, wide, onWide } = props;
  const [also, setAlso] = useState<readonly Key[]>([]);
  // The name of a new scenario, until its first value is typed.
  const [draft, setDraft] = useState<string | null>(null);
  const [noting, setNoting] = useState<string | null>(null);
  // Any change to the workbook is one to each of its sheets.
  const version = useSheetVersion(grid.sheet);
  const { table, known, refresh } = useScenarios(source, version, also, showing);
  const { selection } = useGridState(grid);
  const goal = useRef<string | null>(null);
  // While a new scenario is given up: what is typed in it goes too.
  const givenUp = useRef(false);
  const field = (column: string, row: string) => `${id}:${column}:${row}`;
  /** Goes to a field, or remembers it until its row or column is drawn. */
  const goTo = (to: string) => {
    const next = document.getElementById(to);
    goal.current = next ? null : to;
    next?.focus();
    next?.scrollIntoView({ block: 'nearest', inline: 'nearest' });
  };
  useEffect(() => {
    if (goal.current) goTo(goal.current);
  });

  /** What was being typed when the connection went stays in its field, and is not taken for saved. */
  const write = (change: ScenarioEdit): boolean => {
    if (!readOnly) return source.edit(change);
    onRefused('Scenarios cannot be changed right now, so this was not saved.');
    return false;
  };
  const edit = (change: ScenarioEdit): boolean => {
    if (!write(change)) return false;
    refresh();
    return true;
  };
  const names = table?.scenarios.map((s) => s.name.toLowerCase()) ?? [];
  const free = (name: string) => freeName(name, names);
  const pick = () => source.inputsIn(sheet, selection.ranges);
  const addRows = (keys: Key[]) => setAlso((was) => [...new Set([...was, ...keys])]);
  const addSelected = () => {
    const picked = pick();
    if ('why' in picked) return onRefused(picked.why);
    addRows(picked.keys);
    const column = draft !== null ? NEW : table?.scenarios[0]?.id;
    if (column && picked.keys[0]) goTo(field(column, picked.keys[0]));
  };
  const addOutput = () => {
    const { row, col } = selection.active;
    const found = source.figure(sheet, { top: row, left: col, bottom: row, right: col });
    if ('why' in found) return onRefused(found.why);
    const { key, cell } = found.row;
    if (edit({ type: 'follow', at: key, on: true })) say(`${cell} is an output now.`);
  };
  const start = () => {
    if (draft === null) setDraft(free('New scenario'));
    // The cells that are selected are most likely what it is about.
    const picked = picking ? pick() : null;
    if (picked && 'keys' in picked) addRows(picked.keys);
    goTo(field(NEW, 'name'));
  };
  const set = (id: string, at: Key) => (text: string) => edit({ type: 'set', id, at, text });
  const add = (at: Key) => (text: string, to: Element | null) => {
    if (!text.trim() || givenUp.current) return true;
    const name = draft!;
    if (!write({ type: 'add', name, at, text })) return false;
    const made = refresh()?.scenarios.find((s) => s.name === name);
    // The person goes on in the same row of its own column. Whoever went elsewhere is not called back.
    const [column, row] = [field(NEW, ''), to?.id ?? ''];
    if (made && row.startsWith(column)) goTo(field(made.id, row.slice(column.length)));
    say(`${name} is added.`);
    setDraft(null);
    return true;
  };
  const down = (column: string, row: number) => () => {
    const next = table?.inputs[row + 1];
    if (next) document.getElementById(field(column, next.key))?.focus();
  };

  const scenarios = table?.scenarios ?? [];
  const columns = scenarios.length + (draft === null ? 0 : 1);
  const picked = selection.ranges.length === 1 && isOne(selection.ranges[0]!);
  return (
    <>
      <div className="sc-what-if-bar">
        <Button size="sm" disabled={readOnly || !table} onClick={start}>
          <Plus size={ICON_SIZE.md} aria-hidden="true" />
          New scenario
        </Button>
        {columns > 1 && (
          <Button size="sm" variant="ghost" aria-pressed={wide} onClick={() => onWide(!wide)}>
            {wide ? 'Narrower panel' : 'Wider panel'}
          </Button>
        )}
      </div>
      {table && columns === 0 && (
        <p className="sc-scenarios-empty">
          A scenario is a set of other values for some inputs, such as a slow year. The sheets keep
          their own values. Select the inputs it changes, then add a scenario, or ask {THE_AI} for
          one.
        </p>
      )}
      {table && columns > 0 && (
        <div className="sc-scenarios-scroll" role="group" aria-label="Side by side" tabIndex={0}>
          <table>
            <thead>
              <tr>
                <td />
                <th scope="col">Base</th>
                {scenarios.map((scenario) => (
                  <th scope="col" key={scenario.id} aria-label={scenario.name}>
                    <span className="sc-scenario-name">
                      <Field
                        id={field(scenario.id, 'name')}
                        aria-label={`Name of ${scenario.name}`}
                        title={scenario.name}
                        shown={scenario.name}
                        typed={scenario.name}
                        readOnly={readOnly}
                        onCommit={(name) =>
                          !name.trim() || edit({ type: 'rename', id: scenario.id, name })
                        }
                      />
                      <Menu
                        label={`Options for ${scenario.name}`}
                        trigger={
                          <IconButton
                            size="sm"
                            label={`Options for ${scenario.name}`}
                            disabled={readOnly}
                          >
                            <MoreHorizontal size={ICON_SIZE.md} aria-hidden="true" />
                          </IconButton>
                        }
                      >
                        <MenuItem
                          onSelect={() => {
                            const name = free(`${scenario.name} copy`);
                            if (edit({ type: 'copy', id: scenario.id, name }))
                              say(`${name} is added.`);
                          }}
                        >
                          Duplicate
                        </MenuItem>
                        <MenuItem onSelect={() => setNoting(scenario.id)}>
                          {scenario.note ? 'Edit the note' : 'Add a note'}
                        </MenuItem>
                        <MenuItem
                          onSelect={() => {
                            if (edit({ type: 'remove', id: scenario.id }))
                              say(`${scenario.name} is deleted. Undo brings it back.`);
                            focusPanel();
                          }}
                        >
                          Delete
                        </MenuItem>
                      </Menu>
                    </span>
                  </th>
                ))}
                {draft !== null && (
                  <th scope="col" aria-label={draft}>
                    <span className="sc-scenario-name">
                      <Field
                        id={field(NEW, 'name')}
                        aria-label="Name of the new scenario"
                        shown={draft}
                        typed={draft}
                        onCommit={(name) => {
                          if (name.trim() && !givenUp.current) setDraft(name.trim());
                          return true;
                        }}
                        onEnter={() => {
                          const [first] = table.inputs;
                          if (first) document.getElementById(field(NEW, first.key))?.focus();
                        }}
                      />
                      <IconButton
                        size="sm"
                        label="Cancel the new scenario"
                        // The field keeps the focus, or leaving it would add what is typed there.
                        onMouseDown={(e) => e.preventDefault()}
                        onClick={() => {
                          givenUp.current = true;
                          setDraft(null);
                          focusPanel();
                          givenUp.current = false;
                        }}
                      >
                        <X size={ICON_SIZE.md} aria-hidden="true" />
                      </IconButton>
                    </span>
                  </th>
                )}
              </tr>
            </thead>
            <tbody>
              <Group name="Inputs" columns={columns} />
              {table.inputs.map((row, n) => (
                <tr key={row.key}>
                  <RowName row={row} rows={table.inputs} onShowCells={onShowCells} />
                  <td>{row.base}</td>
                  {scenarios.map((scenario) => (
                    <td key={scenario.id}>
                      <Field
                        id={field(scenario.id, row.key)}
                        aria-label={`${nameOf(row, table.inputs)} in ${scenario.name}`}
                        placeholder={row.base}
                        shown={scenario.values[n]?.text ?? ''}
                        typed={scenario.values[n]?.typed ?? ''}
                        readOnly={readOnly}
                        onCommit={set(scenario.id, row.key)}
                        onEnter={down(scenario.id, n)}
                      />
                    </td>
                  ))}
                  {draft !== null && (
                    <td>
                      <Field
                        id={field(NEW, row.key)}
                        aria-label={`${nameOf(row, table.inputs)} in ${draft}`}
                        placeholder={row.base}
                        shown=""
                        typed=""
                        readOnly={readOnly}
                        onCommit={add(row.key)}
                      />
                    </td>
                  )}
                </tr>
              ))}
              <tr>
                <td colSpan={columns + 2} className="sc-scenarios-add">
                  <div className="sc-scenarios-stay">
                    {picking ? (
                      <Button size="sm" variant="ghost" disabled={readOnly} onClick={addSelected}>
                        <Plus size={ICON_SIZE.md} aria-hidden="true" />
                        {picked
                          ? `Add ${cellName(selection.active)} as an input`
                          : 'Add the selected cells as inputs'}
                      </Button>
                    ) : (
                      'To add an input, show the cells and select it.'
                    )}
                  </div>
                </td>
              </tr>
            </tbody>
            <tbody>
              <Group name="Outputs" columns={columns} />
              {table.outputs.map((row) => (
                <tr key={row.key}>
                  <RowName row={row} rows={table.outputs} onShowCells={onShowCells}>
                    {row.watched && (
                      <IconButton
                        size="sm"
                        label={`Take ${row.at ?? row.cell} off the outputs`}
                        disabled={readOnly}
                        onClick={() => {
                          if (!edit({ type: 'follow', at: row.key, on: false })) return;
                          say(`${row.cell} is no output any more. Undo brings it back.`);
                          focusPanel();
                        }}
                      >
                        <X size={ICON_SIZE.md} aria-hidden="true" />
                      </IconButton>
                    )}
                  </RowName>
                  <td>{row.base}</td>
                  {scenarios.map((scenario) => (
                    <Result
                      key={scenario.id}
                      known={known.get(scenario.id)}
                      output={row.key}
                      broken={scenario.problems.length > 0}
                    />
                  ))}
                  {draft !== null && <td />}
                </tr>
              ))}
              <tr>
                <td colSpan={columns + 2} className="sc-scenarios-add">
                  <div className="sc-scenarios-stay">
                    {picking ? (
                      <Button size="sm" variant="ghost" disabled={readOnly} onClick={addOutput}>
                        <Plus size={ICON_SIZE.md} aria-hidden="true" />
                        {`Add ${cellName(selection.active)} as an output`}
                      </Button>
                    ) : (
                      'To add an output, show the cells and select it.'
                    )}
                  </div>
                </td>
              </tr>
            </tbody>
          </table>
          {!table.chosen && (
            <p className="sc-scenarios-empty">
              {table.outputs.length
                ? 'Nobody has chosen outputs yet, so these are the last totals. Add the ones that matter to you, and they take their place.'
                : 'An output is a number that a formula gives. Add the ones that matter to you.'}
            </p>
          )}
          {table.more && (
            <p className="sc-scenarios-empty">
              More outputs are watched than fit here. These are the first {table.outputs.length}.
            </p>
          )}
        </div>
      )}
      {table?.problem && (
        <p className="sc-scenarios-empty">The workbook cannot be calculated: {table.problem}</p>
      )}
      {scenarios.map((scenario) => (
        <About
          key={scenario.id}
          scenario={scenario}
          outcome={known.get(scenario.id)?.outcome ?? null}
          readOnly={readOnly}
          noting={noting === scenario.id}
          onNote={(note) => {
            const other = note !== null && note.trim() !== (scenario.note ?? '');
            if (other && !edit({ type: 'note', id: scenario.id, note })) return;
            setNoting(null);
            focusPanel();
          }}
          onClean={() => edit({ type: 'clean', id: scenario.id })}
          onShowCells={onShowCells}
        />
      ))}
    </>
  );
}

/** A name that no scenario has yet. `names` are in lower case. */
export const freeName = (name: string, names: readonly string[]) => {
  let free = name;
  for (let n = 2; names.includes(free.toLowerCase()); n++) free = `${name} ${n}`;
  return free;
};
const isOne = (range: { top: number; left: number; bottom: number; right: number }) =>
  range.top === range.bottom && range.left === range.right;
/** The header above a row's cell, when the text beside it does not say which of several it is. */
const columnOf = (row: CitedCell, rows: readonly CitedCell[]) =>
  rows.some((other) => other !== row && other.label === row.label) ? row.column : undefined;
export const nameOf = (row: CitedCell, rows: readonly CitedCell[]) =>
  [row.label ?? row.cell, columnOf(row, rows)].filter(Boolean).join(', ');

function Group({ name, columns }: { name: string; columns: number }) {
  return (
    <tr>
      <th scope="rowgroup" colSpan={columns + 2} className="sc-scenarios-group">
        <span className="sc-scenarios-stay">{name}</span>
      </th>
    </tr>
  );
}

export function RowName(props: {
  row: CitedCell;
  rows: readonly CitedCell[];
  onShowCells: (address: string) => void;
  /** What can be done with it. */
  children?: ReactNode;
}) {
  const { row, rows, onShowCells, children } = props;
  const column = columnOf(row, rows);
  const address = row.at ?? row.cell;
  return (
    <th scope="row">
      <div className="sc-row-name">
        <button type="button" title={`Show ${address}`} onClick={() => onShowCells(address)}>
          {row.label ?? row.cell}
          <small>{column ? `${column}, ${address}` : address}</small>
        </button>
        {children}
      </div>
    </th>
  );
}

/** One output in one scenario, with how far it moved from the base. */
function Result(props: { known: Known | undefined; output: Key; broken: boolean }) {
  const { known, output, broken } = props;
  if (broken) return <td className="sc-scenario-none">Not calculated</td>;
  const value = known?.outcome?.values.find((value) => value.key === output);
  if (!known || !value) return <td className="sc-scenario-none">{known?.now ? '' : '…'}</td>;
  return (
    <td data-old={!known.now || undefined} aria-busy={!known.now || undefined}>
      {value.text}
      {value.change && (
        <small>
          {value.change}
          {value.relative && <span> {value.relative}</span>}
        </small>
      )}
    </td>
  );
}

/** What there is to say about a scenario beside its numbers. */
function About(props: {
  scenario: Scenario;
  outcome: Outcome | null;
  readOnly: boolean;
  noting: boolean;
  /** Null leaves the note as it was. */
  onNote: (note: string | null) => void;
  onClean: () => void;
  onShowCells: (address: string) => void;
}) {
  const { scenario, outcome, readOnly, noting, onNote, onClean, onShowCells } = props;
  const { name, note, problems } = scenario;
  const sound = !problems.length && outcome ? outcome : null;
  const troubled = sound && (sound.problem || sound.checksFailing || sound.errors);
  if (!note && !noting && !problems.length && !troubled) return null;
  return (
    <section className="sc-scenario-about" aria-label={`About ${name}`}>
      <h3>{name}</h3>
      {noting ? (
        <Note note={note ?? ''} label={`Note on ${name}`} onDone={onNote} />
      ) : (
        note && <p>{note}</p>
      )}
      {problems.length > 0 && (
        <div className="sc-scenario-problem">
          <p>It is not calculated, because its numbers would be of another case:</p>
          <ul>
            {problems.map((problem, i) => (
              <li key={i}>{problem}</li>
            ))}
          </ul>
          <Button size="sm" disabled={readOnly} onClick={onClean}>
            Take these inputs out
          </Button>
        </div>
      )}
      {sound?.problem && (
        <p className="sc-scenario-problem">It cannot be calculated: {sound.problem}</p>
      )}
      {sound && <Troubles of={sound} onShowCells={onShowCells} />}
    </section>
  );
}

/** The checks that begin to fail and the cells that begin to show an error. */
export function Troubles(props: {
  of: { checksFailing?: Cells; errors?: Cells };
  onShowCells: (address: string) => void;
}) {
  const { checksFailing, errors } = props.of;
  const list = (words: string, { cells, more = 0 }: Cells) => (
    <p className="sc-scenario-problem">
      {words}{' '}
      {cells.map((address, i) => (
        <span key={address}>
          {i > 0 && ', '}
          <button type="button" className="sc-link" onClick={() => props.onShowCells(address)}>
            {address}
          </button>
        </span>
      ))}
      {more > 0 && ` and ${more} more`}
    </p>
  );
  return (
    <>
      {checksFailing && list('Checks that begin to fail:', checksFailing)}
      {errors && list('Cells that begin to show an error:', errors)}
    </>
  );
}

function Note(props: { note: string; label: string; onDone: (note: string | null) => void }) {
  const [text, setText] = useState(props.note);
  const box = useRef<HTMLTextAreaElement>(null);
  useEffect(() => box.current?.focus(), []);
  return (
    <form
      onSubmit={(e) => {
        e.preventDefault();
        props.onDone(text);
      }}
    >
      <textarea
        ref={box}
        rows={3}
        aria-label={props.label}
        value={text}
        onChange={(e) => setText(e.target.value)}
        onKeyDown={(e) => {
          if (sendsWords(e.nativeEvent)) props.onDone(text);
          else if (e.key === 'Escape') props.onDone(null);
          else return;
          e.preventDefault();
        }}
      />
      <Button size="sm" type="submit">
        Save the note
      </Button>
      <Button size="sm" variant="ghost" onClick={() => props.onDone(null)}>
        Cancel
      </Button>
    </form>
  );
}
