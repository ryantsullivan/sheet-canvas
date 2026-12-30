import {
  useDeferredValue,
  useId,
  useMemo,
  useRef,
  useState,
  type FormEvent,
  useCallback,
} from 'react';
import { Popover } from 'radix-ui';
import { Button } from '@canvas/design';
import {
  headerAt,
  height,
  type Cell,
  type ColumnValues,
  type FilterValue,
  type GridController,
  type Header,
  type RuleOp,
  type SheetEdit,
  type TableFilter,
} from '@sheet-canvas/grid';
import { busy } from './busy';
import { useCells } from './cellsPanel';
import { Choose } from './Choose';
import { readNumber } from './numbers';

type Kind = ColumnValues['kind'];
type Props = { grid: GridController; cell: Cell; say: (text: string) => void };

export const ORDER: Record<Kind, [up: string, down: string]> = {
  number: ['smallest to largest', 'largest to smallest'],
  date: ['oldest to newest', 'newest to oldest'],
  text: ['A to Z', 'Z to A'],
};
const OPS: Record<'number' | 'date', [RuleOp, string][]> = {
  number: [
    ['greater', 'More than'],
    ['greaterOrEqual', 'At least'],
    ['less', 'Less than'],
    ['lessOrEqual', 'At most'],
    ['between', 'Between'],
    ['notBetween', 'Not between'],
  ],
  date: [
    ['greater', 'After'],
    ['greaterOrEqual', 'On or after'],
    ['less', 'Before'],
    ['lessOrEqual', 'On or before'],
    ['between', 'Between'],
    ['notBetween', 'Not between'],
  ],
};
const isTwo = (op: RuleOp) => op === 'between' || op === 'notBetween';
/** Whether a filter names the values themselves, which the list has ticks for. */
const isChosen = (filter: TableFilter) => filter.op === 'equal' || filter.op === 'notEqual';

const typed = (value: TableFilter['value'] | undefined): string => {
  if (value === undefined || Array.isArray(value)) return '';
  return typeof value === 'object' ? value.date : String(value);
};
function read(text: string, kind: 'number' | 'date'): FilterValue | null {
  const plain = text.trim();
  if (!plain) return null;
  if (kind === 'date') return { date: plain };
  const number = readNumber(plain);
  return Number.isFinite(number) ? number : null;
}

type Listed = ColumnValues['values'][number];
type Ticked = { one: Listed; on: boolean };
const keyOf = (value: FilterValue) => JSON.stringify(value);
type Found = Pick<ColumnValues, 'values' | 'more' | 'moreOn'>;
const NOTHING: Found = { values: [], more: false, moreOn: 0 };

/** The menu of a table's header: puts the rows in order, and chooses which of them show. */
export function HeaderMenu(props: Props) {
  const { grid, cell } = props;
  const { sheet } = grid;
  // As it was when the menu opened, so that nothing moves under the pointer.
  const [open] = useState(() => {
    const header = headerAt(sheet, cell);
    const values = header && sheet.column!(header.table.id, header.column);
    return values && { header, values };
  });
  return (
    <Popover.Root
      open
      onOpenChange={(open) => {
        // A press on another header's button has opened that one's menu already.
        const { header } = grid.state;
        if (!open && header?.row === cell.row && header.col === cell.col) grid.closeHeader();
      }}
    >
      <Popover.Anchor style={{ height: '100%' }} />
      <Popover.Portal>
        <Popover.Content
          className="dc-menu sc-header-menu"
          align="start"
          collisionPadding={8}
          // The sheet can scroll under it.
          updatePositionStrategy="always"
          aria-label={open ? `Sort and filter by ${open.header.column}` : 'Sort and filter'}
          onCloseAutoFocus={(e) => {
            e.preventDefault();
            // The menu of another header, which this one made way for, takes the focus itself.
            if (document.activeElement === document.body && !grid.state.header) grid.takeFocus();
          }}
        >
          {open ? <Menu {...props} {...open} /> : <p>This column is not in a table any more.</p>}
        </Popover.Content>
      </Popover.Portal>
    </Popover.Root>
  );
}

function Menu({ grid, say, header, values }: Props & { header: Header; values: ColumnValues }) {
  const { table, column } = header;
  const { act } = useCells({ grid, say });
  const id = useId();
  const { filter } = values;
  const kind = values.kind === 'text' ? null : values.kind;
  const condition = filter && !isChosen(filter) ? filter : null;
  const [op, setOp] = useState<RuleOp | 'values' | 'same'>(
    !condition ? 'values' : kind ? condition.op : 'same',
  );
  const [ends, setEnds] = useState([typed(condition?.value), typed(condition?.to)]);
  const [query, setQuery] = useState('');
  const [tried, setTried] = useState(false);
  const form = useRef<HTMLFormElement>(null);
  /** What the box for all values was set to. Until then they are as the filter has them. */
  const [every, setEvery] = useState<boolean | null>(null);
  /** The values whose tick the person changed since. */
  const [changed, setChanged] = useState<ReadonlyMap<string, Ticked>>(new Map());
  const was = (one: Listed) => every ?? (one.on || !!condition);
  const isOn = (one: Listed) => changed.get(keyOf(one.value))?.on ?? was(one);
  /** What becomes of the values that a long list leaves out. */
  const rest = every ?? filter?.op !== 'equal';

  const typedWords = query.trim().toLowerCase();
  const words = useDeferredValue(typedWords);
  const { sheet } = grid;
  // A long list has only its first values here, and the sheet looks through all of them.
  const search = useCallback(
    (words: string): Found => {
      if (!words) return values;
      if (values.more) return sheet.column?.(table.id, column, words) ?? NOTHING;
      const has = values.values.filter(({ text }) => text.toLowerCase().includes(words));
      return { ...NOTHING, values: has };
    },
    [values, sheet, table.id, column],
  );
  const now = useMemo(() => search(words), [search, words]);
  const { values: found, more } = now;
  /** What the box for all that a search found was last set to. */
  const [whole, setWhole] = useState<{ words: string; on: boolean } | null>(null);
  const ticked = found.filter(isOn);
  const past = new Set(values.values.map(({ value }) => keyOf(value)));
  /** Whether a long list has some past its first values that are off, or that are on while the others are not. */
  const beyond = (on: boolean) =>
    values.more &&
    ((every === null && filter?.op === (on ? 'equal' : 'notEqual') && !!values.unlisted.length) ||
      [...changed].some(([key, own]) => own.on === on && !past.has(key)));
  const [offPast, onPast] = [beyond(false), beyond(true)];
  const all = ticked.length === found.length && (!!words || !values.more || (rest && !offPast));
  const toggle = (which: readonly Listed[], on: boolean) => {
    const next = new Map(changed);
    for (const one of which) {
      if (was(one) === on) next.delete(keyOf(one.value));
      else next.set(keyOf(one.value), { one, on });
    }
    setChanged(next);
  };

  // Thousands of them can be there, which typing in the search does not have to draw again.
  const rows = useMemo(
    () =>
      found.map((one) => (
        <label key={keyOf(one.value)} className="dc-check sc-value">
          <input
            type="checkbox"
            checked={isOn(one)}
            onChange={(e) => toggle([one], e.target.checked)}
          />
          <span className={one.value === '' ? 'sc-value-blank' : undefined}>
            {one.value === '' ? 'Empty cells' : one.text}
          </span>
        </label>
      )),
    [found, changed, every], // eslint-disable-line react-hooks/exhaustive-deps
  );

  const shown = () => {
    const now = headerAt(grid.sheet, { row: table.range.top, col: table.range.left })?.table;
    if (!now) return 'Filter changed.';
    const { range, totals } = now;
    const { rows } = grid.state;
    let [n, of] = [0, 0];
    for (let row = range.top + 1; row <= range.bottom - +totals; row++, of++)
      if (rows.sizeOf(row)) n++;
    return `${n.toLocaleString()} of ${of.toLocaleString()} rows show.`;
  };
  const done = (edit: SheetEdit, words: () => string) => {
    if (!act([edit], '')) return;
    say(words());
    grid.closeHeader();
  };
  const sort = (descending: boolean) =>
    busy(height(table.range), 'Sorting', () => done({ type: 'sort', table: table.id, column, descending }, () => `Sorted by ${column}, ${ORDER[values.kind][+descending]}.`)); // prettier-ignore
  const set = (filter?: Omit<TableFilter, 'column'>) =>
    done({ type: 'filter', table: table.id, column, ...(filter && { filter }) }, shown);

  const [first, last] = ends.map((end) => (kind ? read(end, kind) : null)) as [FilterValue | null, FilterValue | null]; // prettier-ignore
  const missing = op !== 'values' && op !== 'same' && [first === null, isTwo(op) && last === null];

  /** The filter that the ticks make: null for none, or what is wrong with them. */
  const chosen = (words: string, { values: found, more, moreOn }: Found) => {
    const ticked = found.filter(isOn);
    // With a search, what it finds is what is meant, as in Excel.
    if (words) {
      if (!ticked.length) return 'none';
      // Those that the list leaves out would be meant too, and their names are not here.
      const here = new Set(found.map(({ value }) => keyOf(value)));
      const unseen = [...changed].flatMap(([key, own]) =>
        !here.has(key) && own.one.text.toLowerCase().includes(words) ? [own] : [],
      );
      const gone = unseen.filter(({ one, on }) => one.on && !on).length;
      const isMeant = () =>
        (every ?? (!!condition || moreOn > gone)) || unseen.some(({ on }) => on);
      if (more && (whole?.words === words ? whole.on : isMeant())) return 'many';
      return { op: 'equal' as const, value: ticked.map(({ value }) => value) };
    }
    if (!values.more && !ticked.length) return 'none';
    // What the filter names outside the list stays as it is, unless all were set. So does what was
    // changed in a search and is not among the first values.
    const listed = new Set(found.map(({ value }) => keyOf(value)));
    const others = (op: 'equal' | 'notEqual') => [
      ...(every === null && filter?.op === op ? values.unlisted : []).filter(
        (value) => !changed.has(keyOf(value)),
      ),
      ...[...changed].flatMap(([key, { one, on }]) =>
        on === (op === 'equal') && !listed.has(key) ? [one.value] : [],
      ),
    ];
    if (values.more && rest) {
      const off = found.filter((one) => !isOn(one)).map(({ value }) => value);
      const value = [...off, ...others('notEqual')];
      return value.length ? { op: 'notEqual' as const, value } : null;
    }
    if (!values.more && ticked.length === found.length) return null;
    const value = [...ticked.map(({ value }) => value), ...others('equal')];
    return value.length ? { op: 'equal' as const, value } : 'none';
  };
  const wrong = tried && op === 'values' ? chosen(words, now) : null;

  const submit = (e: FormEvent) => {
    e.preventDefault();
    const picked =
      op === 'values' ? chosen(typedWords, typedWords === words ? now : search(typedWords)) : null;
    if (typeof picked === 'string' || (missing && missing.includes(true))) {
      setTried(true);
      setTimeout(() => form.current?.querySelector<HTMLElement>('[aria-invalid="true"]')?.focus());
      return;
    }
    if (op === 'same') return grid.closeHeader();
    if (op !== 'values') return set({ op, value: first!, ...(isTwo(op) && { to: last! }) });
    // Unchanged, the filter stays, with the values that other filters keep out of the list.
    if (!typedWords && !condition && !changed.size && every === null) return grid.closeHeader();
    if (picked) set(picked);
    else if (filter) set();
    else grid.closeHeader();
  };

  const end = (i: 0 | 1, label: string) => {
    const wrong = tried && missing && missing[i];
    return (
      <div>
        <label htmlFor={`${id}-${i}`}>{label}</label>
        <input
          id={`${id}-${i}`}
          className="sc-rule-field"
          type={kind === 'date' ? 'date' : 'text'}
          inputMode={kind === 'date' ? undefined : 'decimal'}
          autoComplete="off"
          value={ends[i]}
          aria-invalid={wrong || undefined}
          aria-describedby={wrong ? `${id}-${i}-problem` : undefined}
          onChange={(e) => setEnds(ends.map((was, n) => (n === i ? e.target.value : was)))}
        />
        {wrong && (
          <p id={`${id}-${i}-problem`} className="sc-rule-problem">
            {kind === 'date' ? 'Choose a date.' : 'Type a number.'}
          </p>
        )}
      </div>
    );
  };

  return (
    <>
      <div>
        {[false, true].map((descending) => (
          <button
            key={+descending}
            type="button"
            className="dc-menu-item"
            onClick={() => sort(descending)}
          >
            Sort {ORDER[values.kind][+descending]}
          </button>
        ))}
      </div>
      <hr />
      <form ref={form} className="sc-rule-form" onSubmit={submit} noValidate>
        {(kind || condition) && (
          <div>
            <label htmlFor={`${id}-op`}>Rows to show</label>
            <Choose
              id={`${id}-op`}
              value={op}
              onChange={(e) => {
                setOp(e.target.value as RuleOp | 'values' | 'same');
                setTried(false);
              }}
            >
              <option value="values">With the ticked values</option>
              {kind
                ? OPS[kind].map(([op, name]) => (
                    <option key={op} value={op}>
                      {name}
                    </option>
                  ))
                : condition && <option value="same">As the filter has it now</option>}
            </Choose>
          </div>
        )}
        {op === 'values' && (
          <>
            <input
              type="search"
              className="sc-rule-field"
              aria-label="Search the values"
              placeholder="Search"
              autoComplete="off"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
            />
            <div className="sc-values" role="group" aria-label="Values">
              {found.length > 0 && (
                <label className="dc-check sc-value">
                  <input
                    type="checkbox"
                    checked={all}
                    ref={(el) => {
                      if (el) el.indeterminate = !all && (ticked.length > 0 || (!words && values.more && (rest || onPast))); // prettier-ignore
                    }}
                    aria-invalid={typeof wrong === 'string' || undefined}
                    onChange={() => {
                      if (words) {
                        toggle(found, !all);
                        setWhole({ words, on: !all });
                        return;
                      }
                      setEvery(!all);
                      setChanged(new Map());
                    }}
                  />
                  <span>{words ? 'All that were found' : 'All'}</span>
                </label>
              )}
              {rows}
            </div>
            {!found.length && <p role="status">No value has this in it.</p>}
            {more && (
              <p>
                {words
                  ? `These are the first ${found.length.toLocaleString()} that have this in them. Type more to find another.`
                  : `These are the first ${found.length.toLocaleString()} values. The search finds the others.`}
              </p>
            )}
            {typeof wrong === 'string' && found.length > 0 && (
              <p className="sc-rule-problem">
                {wrong === 'none'
                  ? 'Tick one value at least.'
                  : 'Too many values have this in them for one filter. Type more of it.'}
              </p>
            )}
          </>
        )}
        {op !== 'values' && op !== 'same' && (
          <>
            {end(0, isTwo(op) ? 'From' : kind === 'date' ? 'Date' : 'Number')}
            {isTwo(op) && end(1, 'To')}
          </>
        )}
        <div className="sc-rule-actions">
          <Button type="submit" size="sm" variant="primary">
            Apply
          </Button>
          {filter && (
            <Button size="sm" onClick={() => set()}>
              Clear filter
            </Button>
          )}
        </div>
      </form>
    </>
  );
}
