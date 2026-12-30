import { useId, useRef, useState, type FormEvent } from 'react';
import { Button, SidePanel } from '@canvas/design';
import { ICON_SIZE, Plus } from '@canvas/design/icons';
import { useCells, useFocusIn, type CellsPanelProps } from './cellsPanel';
import type { BookName, SheetsEdit } from './workbook';

interface Fields {
  name: string;
  /** The cells or the formula, as typed. */
  to: string;
}
interface Open {
  /** The name being changed; null for a new one. */
  was: BookName | null;
  now: Fields;
}

/** The names of the workbook: to make one, go to its cells, change it, and take it away. */
const scoped = ({ scope }: BookName) => scope !== null && { scope };

export function NamesPanel({
  grid,
  readOnly,
  asked,
  hidden,
  onClose,
  say,
  names,
  sheetName,
  onEdit,
  onGo,
}: CellsPanelProps & {
  names: readonly BookName[];
  /** What the open sheet is called in a reference, such as `'Two words'!`. */
  sheetName: string;
  /** False when the workbook refused, which the page tells. */
  onEdit: (edit: SheetsEdit) => boolean;
  /** Goes to the cells that a name is for. */
  onGo: (name: BookName) => void;
}) {
  const { nameOf } = useCells({ grid, say });
  const selected = () => sheetName + nameOf(grid.state.selection.ranges.at(-1)!);
  const fresh = (): Open => ({ was: null, now: { name: '', to: selected() } });
  const [opened, setOpen] = useState<Open | null>(() => (names.length ? null : fresh()));
  // Another person, or undo, can take a name away while it is open here.
  const open = opened?.was && !names.some((n) => n.name === opened.was!.name) ? null : opened;
  const { panel, focus } = useFocusIn(asked);
  const back = (name?: string) => {
    setOpen(null);
    focus.current = [...(name ? [`[data-name="${CSS.escape(name)}"]`] : []), '[data-first]'];
  };
  const save = ({ was, now }: Open): boolean => {
    const [name, to] = [now.name.trim(), now.to.trim()];
    const edit: SheetsEdit = was
      ? { type: 'name', was: was.name, ...scoped(was), name, ...(to !== was.refersTo && { to }) }
      : { type: 'name', name, to };
    if (was && name === was.name && to === was.refersTo) return (back(name), true);
    if (!onEdit(edit)) return false;
    say(was ? `${name} changed.` : `${name} is a name now.`);
    back(name);
    return true;
  };
  const remove = (name: BookName) => {
    if (!onEdit({ type: 'name', was: name.name, ...scoped(name) })) return;
    say(`${name.name} is deleted. Formulas that used it read ${name.refersTo} now.`);
    back();
  };

  return (
    <SidePanel
      ref={panel}
      mode="panel"
      open={!hidden}
      title="Names"
      className="sc-rules"
      tabIndex={-1}
      onClose={onClose}
      onKeyDown={(e) => {
        if (e.key !== 'Escape' || e.defaultPrevented) return;
        e.preventDefault();
        if (open && names.length) back(open.was?.name);
        else onClose();
      }}
    >
      {open ? (
        <NameForm
          key={open.was?.name ?? ''}
          open={open}
          readOnly={readOnly}
          onChange={(change) => setOpen({ ...open, now: { ...open.now, ...change } })}
          onSelected={() => setOpen({ ...open, now: { ...open.now, to: selected() } })}
          onSave={() => save(open)}
          onCancel={() => (names.length ? back(open.was?.name) : onClose())}
          onRemove={() => open.was && remove(open.was)}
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
              New name
            </Button>
          </div>
          {names.length === 0 && (
            <p>
              No cell has a name yet. A name makes a formula easier to read, such as =Price*TaxRate.
            </p>
          )}
          <ul>
            {names.map((name) => (
              <li key={`${name.only ?? ''} ${name.name}`} className="sc-rule sc-name">
                <button
                  type="button"
                  className="sc-rule-open"
                  data-name={name.name}
                  onClick={() => {
                    focus.current = ['[data-first]'];
                    setOpen({ was: name, now: { name: name.name, to: name.refersTo } });
                  }}
                >
                  <span className="sc-rule-words">
                    <span title={name.name}>{name.name}</span>
                    <span title={name.refersTo}>
                      {name.refersTo}
                      {name.only && `, only on ${name.only}`}
                    </span>
                    {name.note && <span title={name.note}>{name.note}</span>}
                  </span>
                </button>
                {name.sheet && (
                  <button
                    type="button"
                    className="sc-link"
                    aria-label={`Go to ${name.name}`}
                    onClick={() => onGo(name)}
                  >
                    Go to
                  </button>
                )}
              </li>
            ))}
          </ul>
        </>
      )}
    </SidePanel>
  );
}

function NameForm({
  open: { was, now },
  readOnly,
  onChange,
  onSelected,
  onSave,
  onCancel,
  onRemove,
}: {
  open: Open;
  readOnly: boolean;
  onChange: (change: Partial<Fields>) => void;
  onSelected: () => void;
  onSave: () => boolean;
  onCancel: () => void;
  onRemove: () => void;
}) {
  const id = useId();
  const [tried, setTried] = useState(false);
  const fields = { name: useRef<HTMLInputElement>(null), to: useRef<HTMLInputElement>(null) };
  const problems = {
    name: now.name.trim() ? null : 'Type a name, such as TaxRate.',
    to: now.to.trim() ? null : 'Type cells, such as Inputs!B2.',
  };
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (readOnly) return onCancel();
    setTried(true);
    const wrong = problems.name ? 'name' : problems.to ? 'to' : null;
    if (wrong) fields[wrong].current?.focus();
    else onSave();
  };
  const field = (which: keyof Fields, label: string) => {
    const wrong = tried && problems[which];
    return (
      <div>
        <label htmlFor={`${id}-${which}`}>{label}</label>
        <input
          ref={fields[which]}
          id={`${id}-${which}`}
          data-first={which === 'name' ? '' : undefined}
          className="sc-rule-field"
          autoComplete="off"
          spellCheck={false}
          value={now[which]}
          aria-invalid={!!wrong || undefined}
          aria-describedby={wrong ? `${id}-${which}-problem` : undefined}
          onChange={(e) => onChange({ [which]: e.target.value })}
        />
        {wrong && (
          <p id={`${id}-${which}-problem`} className="sc-rule-problem">
            {wrong}
          </p>
        )}
      </div>
    );
  };
  return (
    <form className="sc-rule-form" onSubmit={submit} noValidate>
      <fieldset className="sc-rule-form" disabled={readOnly}>
        {field('name', 'Name')}
        {field('to', 'Cells or formula')}
        <div>
          <button type="button" className="sc-link" onClick={onSelected}>
            Use the selected cells
          </button>
        </div>
      </fieldset>
      <div className="sc-rule-actions">
        <Button type="submit" size="sm" variant="primary" disabled={readOnly}>
          {was ? 'Save' : 'Make name'}
        </Button>
        <Button size="sm" onClick={onCancel}>
          Cancel
        </Button>
      </div>
      {was && (
        <div>
          <button type="button" className="sc-link" disabled={readOnly} onClick={onRemove}>
            Delete the name
          </button>
        </div>
      )}
    </form>
  );
}
