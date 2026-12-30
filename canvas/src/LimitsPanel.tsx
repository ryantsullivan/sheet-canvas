import { useId, useRef, useState, type FormEvent } from 'react';
import { Button, IconButton, SidePanel } from '@canvas/design';
import { ICON_SIZE, Plus, Trash2 } from '@canvas/design/icons';
import {
  HUES,
  contains,
  pillStyle,
  type Hue,
  type Limit,
  type RuleOp,
  type SheetEdit,
  type SheetLimit,
} from '@sheet-canvas/grid';
import { useCells, useFocusIn, useShown, useTaking, type CellsPanelProps } from './cellsPanel';
import {
  FRESH,
  KINDS,
  carriedOver,
  coloredChoices,
  isCompared,
  opsOf,
  problemOf,
  read,
  rebased,
  takesTwo,
  write,
  type Choice,
  type Kind,
} from './limits';
import { placeOf } from './rules';
import { Choose } from './Choose';

interface Open {
  /** The one being changed, as it is now; null for a new one. */
  was: SheetLimit | null;
  /** The list it is in. */
  list: readonly SheetLimit[];
  /** Its cells, as they were put in the field. */
  named: string;
  /** Someone took it away meanwhile. */
  gone: boolean;
  choice: Choice;
  /** The cells as typed. */
  where: string;
}

const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);
const capital = (words: string) => words.charAt(0).toUpperCase() + words.slice(1);

/** What the sheet's cells accept: to add, change and delete it. */
export function LimitsPanel({
  grid,
  readOnly,
  asked,
  hidden,
  onClose,
  onShow,
  say,
}: CellsPanelProps) {
  const { sheet } = grid;
  const { nameOf, selected, rangesOf, act } = useCells({ grid, say });
  const limits = sheet.limits?.() ?? [];
  const changing = (was: SheetLimit): Open => ({
    was,
    list: limits,
    named: nameOf(was.range),
    gone: false,
    choice: read(was.limit),
    where: nameOf(was.range),
  });
  const fresh = (): Open => ({
    was: null,
    list: limits,
    named: '',
    gone: false,
    choice: FRESH,
    where: selected(),
  });
  const ofCell = (): Open | null => {
    // The one of the cell that the person is on, as a person who asks about a cell expects.
    const { row, col } = grid.state.selection.active;
    const own = limits.find(({ range }) => contains(range, row, col));
    return own ? changing(own) : limits.length ? null : fresh();
  };
  const [opened, setOpen] = useState(ofCell);
  let open = opened;
  if (open?.was && !same(open.list, limits)) {
    // Others change the list too, and rows come and go. What nobody typed over follows.
    const { was, list, named, where, choice } = open;
    const now = placeOf(was, list, limits);
    open = now
      ? {
          ...open,
          was: now,
          list: limits,
          named: nameOf(now.range),
          choice: carriedOver(choice, was.limit, now.limit),
          where: where === named ? nameOf(now.range) : where,
        }
      : { ...open, was: null, gone: true };
    setOpen(open);
  }

  const { panel, focus } = useFocusIn(asked, () => {
    // What was typed stays, and is not swapped for what another cell has.
    const typed =
      open &&
      (!same(
        write(open.choice, open.was?.limit),
        write(open.was ? read(open.was.limit) : FRESH, open.was?.limit),
      ) ||
        (open.was && open.where !== open.named));
    if (!typed) setOpen(ofCell());
  });
  const back = (at?: number) => {
    setOpen(null);
    focus.current = [at === undefined ? '[data-first]' : `[data-limit="${at}"]`, '[data-first]'];
  };
  const ranges = open && rangesOf(open.where);
  useShown(ranges, onShow);

  const save = ({ was, choice }: Open): boolean => {
    const [first] = ranges ?? [];
    if (!ranges || !first) return false;
    let moved: Limit | undefined;
    if (was) {
      if (
        ranges.length === 1 &&
        same([write(choice, was.limit), first], [write(read(was.limit), was.limit), was.range])
      )
        return true;
      moved = rebased(was.limit, was.range, first);
      choice = carriedOver(choice, was.limit, moved);
    }
    const edit: SheetEdit = {
      type: 'limit',
      ranges: [...ranges],
      limit: write(choice, moved),
      ...(was && { at: was.at }),
    };
    if (!act([edit], was ? 'Validation changed.' : 'Validation added.')) return false;
    const now = sheet.limits?.().find(({ range }) => contains(range, first.top, first.left));
    // More than one now, so there is a list to choose from.
    if (!was || !now || ranges.length > 1) back(now?.at);
    // What belongs to another kind stays in the form, for whoever only looks at this one.
    else setOpen({ ...changing(now), list: sheet.limits?.() ?? [], choice });
    return true;
  };
  const remove = (limit: SheetLimit, i: number) => {
    const edit: SheetEdit = { type: 'limit', at: limit.at, ranges: [], limit: null };
    if (!act([edit], 'Validation deleted. Undo brings it back.')) return;
    const next = sheet.limits?.()[Math.min(i, limits.length - 2)];
    focus.current = [next ? `[data-limit="${next.at}"]` : '[data-first]'];
  };

  return (
    <SidePanel
      ref={panel}
      mode="panel"
      open={!hidden}
      title="Data validation"
      className="sc-rules"
      tabIndex={-1}
      onClose={onClose}
      onKeyDown={(e) => {
        if (e.key !== 'Escape' || e.defaultPrevented) return;
        e.preventDefault();
        if (open && limits.length) back(open.was?.at);
        else onClose();
      }}
    >
      {open ? (
        <LimitForm
          open={open}
          readOnly={readOnly}
          named={!!ranges}
          onChange={setOpen}
          onSelected={() => setOpen({ ...open, where: selected() })}
          onSave={() => save(open)}
          onCancel={() => (limits.length ? back(open.was?.at) : onClose())}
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
              New validation
            </Button>
          </div>
          {limits.length === 0 && <p>The cells of this sheet take anything.</p>}
          <ul>
            {limits.map((limit, i) => (
              <li key={limit.at} className="sc-rule">
                <button
                  type="button"
                  className="sc-rule-open"
                  data-limit={limit.at}
                  onClick={() => {
                    focus.current = ['[data-first]'];
                    setOpen(changing(limit));
                  }}
                >
                  <span className="sc-rule-words">
                    <span title={capital(limit.words)}>{capital(limit.words)}</span>
                    <span>{nameOf(limit.range)}</span>
                  </span>
                </button>
                <IconButton
                  size="sm"
                  label={`Delete: ${limit.words}, ${nameOf(limit.range)}`}
                  disabled={readOnly}
                  onClick={() => remove(limit, i)}
                >
                  <Trash2 size={ICON_SIZE.md} aria-hidden="true" />
                </IconButton>
              </li>
            ))}
          </ul>
        </>
      )}
    </SidePanel>
  );
}

function LimitForm({
  open,
  readOnly,
  named,
  onChange,
  onSelected,
  onSave,
  onCancel,
}: {
  open: Open;
  readOnly: boolean;
  /** Whether the cells as typed are cells. */
  named: boolean;
  onChange: (open: Open) => void;
  onSelected: () => void;
  /** False when the workbook refused, which the page tells. */
  onSave: () => boolean;
  onCancel: () => void;
}) {
  const { choice } = open;
  const { kind, op } = choice;
  const id = useId();
  // Nothing is wrong yet while the person is still choosing.
  const [tried, setTried] = useState(false);
  const form = useRef<HTMLFormElement>(null);
  const problem = problemOf(choice);
  const where = named ? undefined : 'Type cells, such as B2:B20.';
  const set = (change: Partial<Choice>) => onChange({ ...open, choice: { ...choice, ...change } });

  const right = !where && !Object.keys(problem).length;
  const onBlur = useTaking(!!open.was && !readOnly, [choice, open.where], () => {
    if (right) onSave();
    // A kind that was just chosen still waits for what belongs to it.
    else if (form.current?.contains(document.activeElement) !== true) setTried(true);
  });

  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (readOnly) return onCancel();
    if (right) {
      if (onSave() && open.was) onCancel();
      return;
    }
    setTried(true);
    // Once the field is marked.
    setTimeout(() => form.current?.querySelector<HTMLElement>('[aria-invalid="true"]')?.focus());
  };
  const field = (
    key: 'values' | 'source' | 'a' | 'b' | 'formula' | 'message' | 'where',
    label: string,
    { value, onValue, wrong, hint }: { value: string; onValue: (to: string) => void; wrong?: string | undefined; hint?: string }, // prettier-ignore
  ) => {
    const props = {
      id: `${id}-${key}`,
      className: 'sc-rule-field',
      autoComplete: 'off',
      spellCheck: key === 'message',
      placeholder: hint,
      value,
      'aria-invalid': (tried && !!wrong) || undefined,
      'aria-describedby': tried && wrong ? `${id}-${key}-problem` : undefined,
      onChange: (e: { target: { value: string } }) => onValue(e.target.value),
    };
    return (
      <div>
        <label htmlFor={props.id}>{label}</label>
        {key === 'values' || key === 'message' ? (
          <textarea {...props} rows={key === 'values' ? 5 : 2} />
        ) : (
          <input {...props} />
        )}
        {tried && wrong && (
          <p id={`${id}-${key}-problem`} className="sc-rule-problem">
            {wrong}
          </p>
        )}
      </div>
    );
  };
  const own = (key: 'values' | 'source' | 'a' | 'b' | 'formula' | 'message', hint?: string) => ({
    value: choice[key],
    onValue: (to: string) => set({ [key]: to }),
    wrong: problem[key],
    ...(hint && { hint }),
  });
  const unit = kind === 'textLength' ? 'characters' : kind === 'date' ? 'date' : 'number';

  return (
    <form ref={form} className="sc-rule-form" onSubmit={submit} onBlur={onBlur} noValidate>
      {open.gone && (
        <p role="status">This validation was deleted meanwhile. You can add it again.</p>
      )}
      <fieldset className="sc-rule-form" disabled={readOnly}>
        <div>
          <label htmlFor={`${id}-kind`}>The cells take</label>
          <Choose
            id={`${id}-kind`}
            data-first
            value={kind}
            onChange={(e) => {
              set({ kind: e.target.value as Kind });
              setTried(false);
            }}
          >
            {KINDS.map(([kind, name]) => (
              <option key={kind} value={kind}>
                {name}
              </option>
            ))}
          </Choose>
        </div>
        {kind === 'values' && field('values', 'Choices, one on each line', own('values'))}
        {kind === 'values' && (
          <label className="dc-check sc-rule-check">
            <input
              type="checkbox"
              checked={!!choice.colors}
              onChange={(e) => set({ colors: e.target.checked ? {} : null })}
            />
            Show the choices in color
          </label>
        )}
        {kind === 'values' && choice.colors && (
          <ul className="sc-choice-colors">
            {coloredChoices(choice).map(([text, hue]) => (
              <li key={text}>
                <span className="sg-pill" style={hue === 'none' ? undefined : pillStyle(hue)}>
                  {text}
                </span>
                <Choose
                  aria-label={`Color of ${text}`}
                  value={hue}
                  onChange={(e) => {
                    // The others keep the colors that they show now.
                    const shown = Object.fromEntries(coloredChoices(choice));
                    set({ colors: { ...shown, [text]: e.target.value as Hue | 'none' } });
                  }}
                >
                  {[...(Object.keys(HUES) as Hue[]), 'none' as const].map((one) => (
                    <option key={one} value={one}>
                      {one === 'none' ? 'No color' : capital(one)}
                    </option>
                  ))}
                </Choose>
              </li>
            ))}
          </ul>
        )}
        {kind === 'checkbox' && (
          <p>A cell holds TRUE when its box is ticked. Space ticks it too.</p>
        )}
        {kind === 'source' && field('source', 'Cells with the choices', own('source', 'F2:F9'))}
        {isCompared(kind) && (
          <>
            <div>
              <label htmlFor={`${id}-op`}>
                {kind === 'textLength' ? 'How many characters' : `Which ${unit}s`}
              </label>
              <Choose
                id={`${id}-op`}
                value={op}
                onChange={(e) => set({ op: e.target.value as RuleOp })}
              >
                {opsOf(kind).map(([op, name]) => (
                  <option key={op} value={op}>
                    {name}
                  </option>
                ))}
              </Choose>
            </div>
            {field(
              'a',
              takesTwo(op) ? (kind === 'date' ? 'First' : 'Lowest') : capital(unit),
              own('a'),
            )}
            {takesTwo(op) && field('b', kind === 'date' ? 'Last' : 'Highest', own('b'))}
          </>
        )}
        {kind === 'formula' && (
          <>
            {field('formula', 'Formula', own('formula', '=LEN(B2)=5'))}
            <p>Write it for the first cell. The others follow.</p>
          </>
        )}
        {field('where', 'Cells', {
          value: open.where,
          onValue: (where) => onChange({ ...open, where }),
          wrong: where,
        })}
        <div>
          <button type="button" className="sc-link" onClick={onSelected}>
            Use the selected cells
          </button>
        </div>
        {kind !== 'checkbox' &&
          field(
            'message',
            'What to say about anything else',
            own('message', 'Says what the cells take'),
          )}
        {kind !== 'checkbox' && (
          <label className="dc-check sc-rule-check">
            <input
              type="checkbox"
              checked={choice.blank}
              onChange={(e) => set({ blank: e.target.checked })}
            />
            The cells may be empty
          </label>
        )}
      </fieldset>
      <div className="sc-rule-actions">
        {open.was ? (
          <Button type="submit" size="sm">
            Done
          </Button>
        ) : (
          <>
            <Button type="submit" size="sm" variant="primary" disabled={readOnly}>
              Add
            </Button>
            <Button size="sm" onClick={onCancel}>
              Cancel
            </Button>
          </>
        )}
      </div>
    </form>
  );
}
