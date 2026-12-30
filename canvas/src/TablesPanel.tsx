import { useId, useRef, useState, type FormEvent } from 'react';
import { Button, SidePanel } from '@canvas/design';
import { ICON_SIZE, Plus } from '@canvas/design/icons';
import { contains, isFilled, type SheetEdit, type SheetTable } from '@sheet-canvas/grid';
import { hasHeaders } from './lists';
import { useCells, useFocusIn, useShown, type CellsPanelProps } from './cellsPanel';

interface Fields {
  name: string;
  /** The cells as typed. */
  where: string;
  headers: boolean;
  totals: boolean;
  banded: boolean;
}

interface Open {
  /** The one being changed, as it is now; null for a new one. */
  was: SheetTable | null;
  /** Its fields before the person changed any. */
  first: Fields;
  now: Fields;
  /** Someone took it away meanwhile. */
  gone: boolean;
}

const FRESH = { name: '', headers: true, totals: false, banded: true };

/** The sheet's tables: to make one of cells, change it, and turn it back into cells. */
export function TablesPanel({
  grid,
  readOnly,
  asked,
  hidden,
  onClose,
  onShow,
  say,
}: CellsPanelProps) {
  const { sheet } = grid;
  const { nameOf, rangesOf, act } = useCells({ grid, say });
  const tables = sheet.tables?.() ?? [];
  const fieldsOf = ({ name, range, totals, banded }: SheetTable): Fields => ({
    name,
    where: nameOf(range),
    headers: true,
    totals,
    banded,
  });
  const changing = (was: SheetTable): Open => {
    const first = fieldsOf(was);
    return { was, first, now: first, gone: false };
  };
  const fresh = (): Open => {
    const range = grid.block;
    const first = { ...FRESH, where: nameOf(range), headers: hasHeaders(sheet, range) };
    return { was: null, first, now: first, gone: false };
  };
  const ofCell = (): Open | null => {
    // The one that the person is in, as a person who asks about a table expects.
    const { row, col } = grid.state.selection.active;
    const own = tables.find(({ range }) => contains(range, row, col));
    if (own) return changing(own);
    return tables.length && !isFilled(sheet.cell(row, col)) ? null : fresh();
  };
  const [opened, setOpen] = useState(ofCell);
  let open = opened;
  if (open?.was) {
    // Others change it too, and rows come and go. What nobody typed over follows.
    const { was, first, now } = open;
    const table = tables.find(({ id }) => id === was.id);
    const next = table && fieldsOf(table);
    if (!next) open = { ...open, was: null, gone: true };
    else if (JSON.stringify(next) !== JSON.stringify(first)) {
      const kept = Object.entries(now).filter(
        ([key, value]) => value !== first[key as keyof Fields],
      );
      open = { ...open, was: table, first: next, now: { ...next, ...Object.fromEntries(kept) } };
    }
    if (open !== opened) setOpen(open);
  }

  const { panel, focus } = useFocusIn(asked, () => {
    // What was typed stays, and is not swapped for the table of another cell.
    if (!open || JSON.stringify(open.now) === JSON.stringify(open.first)) setOpen(ofCell());
  });
  const back = (id?: string) => {
    setOpen(null);
    focus.current = [id === undefined ? '[data-first]' : `[data-table="${id}"]`, '[data-first]'];
  };
  const read = open && rangesOf(open.now.where);
  const ranges = read?.length === 1 ? read : null;
  useShown(ranges, onShow);

  /** Makes a new table, or takes what was changed about one, which happens at once. */
  const save = ({ was, first, now }: Open): boolean => {
    const cells = rangesOf(now.where);
    const range = cells?.length === 1 ? cells[0] : undefined;
    if (!range) return false;
    if (!was) {
      const edit: SheetEdit = { type: 'table', range, headers: now.headers };
      if (!act([edit], 'Table made.')) return false;
      const { top, left } = range;
      back(sheet.tables?.().find((table) => contains(table.range, top, left))?.id);
      return true;
    }
    const name = now.name.trim();
    const edit: SheetEdit = {
      type: 'retable',
      table: was.id,
      ...(name !== first.name && { name }),
      ...(nameOf(range) !== first.where && { range }),
      ...(now.totals !== first.totals && { totals: now.totals }),
      ...(now.banded !== first.banded && { banded: now.banded }),
    };
    return Object.keys(edit).length === 2 || act([edit], 'Table changed.');
  };
  const release = (table: SheetTable) => {
    const done = `${table.name} is plain cells now. Undo brings the table back.`;
    if (act([{ type: 'untable', table: table.id }], done)) back();
  };

  return (
    <SidePanel
      ref={panel}
      mode="panel"
      open={!hidden}
      title="Tables"
      className="sc-rules"
      tabIndex={-1}
      onClose={onClose}
      onKeyDown={(e) => {
        if (e.key !== 'Escape' || e.defaultPrevented) return;
        e.preventDefault();
        if (open && tables.length) back(open.was?.id);
        else onClose();
      }}
    >
      {open ? (
        <TableForm
          key={open.was?.id ?? ''}
          open={open}
          readOnly={readOnly}
          problem={
            ranges
              ? undefined
              : read
                ? 'Type one range, such as A1:D20.'
                : 'Type cells, such as A1:D20.'
          }
          onChange={(change, take) => {
            // By itself, so that a name that was refused does not hold it back.
            if (take && open.was && !save({ ...open, now: { ...open.first, ...change } })) return;
            setOpen({ ...open, now: { ...open.now, ...change } });
          }}
          onSelected={() => {
            const range = grid.block;
            const headers = open.was ? true : hasHeaders(sheet, range);
            const next = { ...open, now: { ...open.now, where: nameOf(range), headers } };
            setOpen(next);
            if (next.was) save(next);
          }}
          onSave={() => save(open)}
          onCancel={() => (tables.length ? back(open.was?.id) : onClose())}
          onRelease={() => open.was && release(open.was)}
        />
      ) : (
        <>
          <div>
            <Button
              size="sm"
              data-first
              disabled={readOnly}
              onClick={() => {
                focus.current = ['[data-first]'];
                setOpen(fresh());
              }}
            >
              <Plus size={ICON_SIZE.md} aria-hidden="true" />
              New table
            </Button>
          </div>
          {tables.length === 0 && <p>This sheet has no tables.</p>}
          <ul>
            {tables.map((table) => (
              <li key={table.id} className="sc-rule">
                <button
                  type="button"
                  className="sc-rule-open"
                  data-table={table.id}
                  onClick={() => {
                    focus.current = ['[data-first]'];
                    setOpen(changing(table));
                  }}
                >
                  <span className="sc-rule-words">
                    <span title={table.name}>{table.name}</span>
                    <span>{nameOf(table.range)}</span>
                  </span>
                </button>
              </li>
            ))}
          </ul>
        </>
      )}
    </SidePanel>
  );
}

function TableForm({
  open: { was, now, gone },
  readOnly,
  problem,
  onChange,
  onSelected,
  onSave,
  onCancel,
  onRelease,
}: {
  open: Open;
  readOnly: boolean;
  /** What is wrong with the cells as typed. */
  problem: string | undefined;
  /** With `take`, it is no text that is still being typed. */
  onChange: (change: Partial<Fields>, take?: boolean) => void;
  onSelected: () => void;
  /** False when the workbook refused, which the page tells. */
  onSave: () => boolean;
  onCancel: () => void;
  onRelease: () => void;
}) {
  const id = useId();
  // Nothing is wrong yet while the person is still typing.
  const [tried, setTried] = useState(false);
  const cells = useRef<HTMLInputElement>(null);
  const wrong = tried && problem;

  /** Leaving a field takes it, for a table that is there. */
  const leave = () => {
    if (!was || readOnly) return;
    if (problem) setTried(true);
    else onSave();
  };
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (readOnly) return onCancel();
    if (!problem) {
      if (onSave() && was) onCancel();
      return;
    }
    setTried(true);
    cells.current?.focus();
  };
  const check = (key: 'headers' | 'totals' | 'banded', label: string) => (
    <label className="dc-check sc-rule-check">
      <input
        type="checkbox"
        checked={now[key]}
        onChange={(e) => onChange({ [key]: e.target.checked }, true)}
      />
      {label}
    </label>
  );

  return (
    <form className="sc-rule-form" onSubmit={submit} noValidate>
      {gone && (
        <p role="status">This table was turned into cells meanwhile. You can make it again.</p>
      )}
      <fieldset className="sc-rule-form" disabled={readOnly}>
        {was && (
          <div>
            <label htmlFor={`${id}-name`}>Name</label>
            <input
              id={`${id}-name`}
              data-first
              className="sc-rule-field"
              autoComplete="off"
              spellCheck={false}
              value={now.name}
              onChange={(e) => onChange({ name: e.target.value })}
              onBlur={leave}
            />
          </div>
        )}
        <div>
          <label htmlFor={`${id}-where`}>Cells</label>
          <input
            ref={cells}
            id={`${id}-where`}
            data-first={was ? undefined : ''}
            className="sc-rule-field"
            autoComplete="off"
            spellCheck={false}
            value={now.where}
            aria-invalid={!!wrong || undefined}
            aria-describedby={wrong ? `${id}-problem` : undefined}
            onChange={(e) => onChange({ where: e.target.value })}
            onBlur={leave}
          />
          {wrong && (
            <p id={`${id}-problem`} className="sc-rule-problem">
              {wrong}
            </p>
          )}
        </div>
        <div>
          <button type="button" className="sc-link" onClick={onSelected}>
            Use the selected cells
          </button>
        </div>
        {was ? (
          <>
            {check('totals', 'Total row')}
            {check('banded', 'Shade every other row')}
          </>
        ) : (
          check('headers', 'The first row has the headers')
        )}
      </fieldset>
      <div className="sc-rule-actions">
        {was ? (
          <Button type="submit" size="sm">
            Done
          </Button>
        ) : (
          <>
            <Button type="submit" size="sm" variant="primary" disabled={readOnly}>
              Make table
            </Button>
            <Button size="sm" onClick={onCancel}>
              Cancel
            </Button>
          </>
        )}
      </div>
      {was && (
        <div>
          <button type="button" className="sc-link" disabled={readOnly} onClick={onRelease}>
            Turn into plain cells
          </button>
        </div>
      )}
    </form>
  );
}
