import { useId, useRef, useState, type CSSProperties, type FormEvent, type ReactNode } from 'react';
import { Button, IconButton, SidePanel } from '@canvas/design';
import { ArrowDown, ArrowUp, ICON_SIZE, Plus, Trash2 } from '@canvas/design/icons';
import {
  shade,
  iconShapes,
  type CellStyle,
  type IconSet,
  type RuleStop,
  type SheetEdit,
  type SheetLook,
  type SheetRule,
} from '@sheet-canvas/grid';
import { useCells, useFocusIn, useShown, useTaking, type CellsPanelProps } from './cellsPanel';
import { FILLS, INKS } from './colors';
import {
  FRESH,
  KINDS,
  carried,
  carriedOver,
  describe,
  hasStyle,
  inputs,
  placeOf,
  problemOf,
  read,
  rebased,
  shifted,
  write,
  type Choice,
  type Kind,
} from './rules';
import { Choose } from './Choose';

const LOOKS: [string, CellStyle][] = [
  ['Bad', { color: 'danger', fill: 'delete-soft' }],
  ['Caution', { color: 'warning', fill: 'highlight' }],
  ['Good', { color: 'success', fill: 'insert-soft' }],
  ['Accent', { color: 'accent', fill: 'accent-soft' }],
  ['Bold', { bold: true }],
];
const scale = (...colors: string[]): RuleStop[] =>
  colors.map((color, i) => ({
    at: i === 0 ? 'min' : i === colors.length - 1 ? 'max' : { percentile: 50 },
    color,
  }));
const SCALES: [string, RuleStop[]][] = [
  ['Plain to green', scale('surface', 'success')],
  ['Plain to red', scale('surface', 'danger')],
  ['Plain to the accent color', scale('surface', 'accent')],
  ['Red, plain, green', scale('danger', 'surface', 'success')],
  ['Green, plain, red', scale('success', 'surface', 'danger')],
  ['Green to plain', scale('success', 'surface')],
  ['Red to plain', scale('danger', 'surface')],
  ['The accent color to plain', scale('accent', 'surface')],
];
const BARS: Record<string, string> = {
  accent: 'Accent',
  success: 'Green',
  warning: 'Yellow',
  danger: 'Red',
  'text-muted': 'Gray',
};
const SETS: Record<IconSet, string> = {
  arrows3: 'Three arrows',
  arrows5: 'Five arrows',
  lights3: 'Traffic lights',
  signs3: 'Signs',
  flags3: 'Flags',
  ratings5: 'Ratings',
};
const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);
const coloursOf = (stops: RuleStop[]) => stops.map((stop) => stop.color).join();
const paint = (color: string, look: SheetLook) =>
  color.startsWith('#') ? color : shade(color, look);

/** What a rule makes of cells, in small. */
function Sample({ choice, look }: { choice: Choice; look: SheetLook }) {
  const { kind, style, stops, color, set, reverse } = choice;
  if (kind === 'icons') {
    const icons = { arrows5: [0, 1, 2, 3, 4], ratings5: [0, 2, 4] }[set as string] ?? [0, 1, 2];
    const size = icons.length > 3 ? 8 : 11;
    return (
      <span className="sc-sample" aria-hidden="true">
        {(reverse ? icons.reverse() : icons).map((at) => (
          <svg key={at} width={size} height={size} viewBox="0 0 12 12">
            {iconShapes({ set, at }).map(({ d, color }) => (
              <path key={d} d={d} fill={shade(color, look)} />
            ))}
          </svg>
        ))}
      </span>
    );
  }
  const css: CSSProperties = {};
  if (kind === 'colorScale')
    css.background = `linear-gradient(to right, ${stops.map((s) => paint(s.color, look)).join(', ')})`;
  else if (kind === 'dataBar')
    css.background = `linear-gradient(to right, ${paint(color, look)} 65%, transparent 65%)`;
  else {
    if (style.color) css.color = paint(style.color, look);
    if (style.fill) css.background = paint(style.fill, look);
    if (style.bold) css.fontWeight = 700;
    if (style.italic) css.fontStyle = 'italic';
    if (style.strike) css.textDecoration = 'line-through';
  }
  return (
    <span className="sc-sample" aria-hidden="true" style={css}>
      {hasStyle(kind) && '123'}
    </span>
  );
}

interface Open {
  /** The rule being changed, as it is now; null for a new one. */
  was: SheetRule | null;
  /** The list it is in. */
  list: readonly SheetRule[];
  /** Its cells, as they were put in the field. */
  named: string;
  /** Someone took it away meanwhile. */
  gone: boolean;
  choice: Choice;
  /** The cells as typed. */
  where: string;
}

export interface RulesPanelProps extends CellsPanelProps {
  look: SheetLook;
}

/** The sheet's conditional formats: to add, change, order and delete them. */
export function RulesPanel({
  grid,
  look,
  readOnly,
  asked,
  hidden,
  onClose,
  onShow,
  say,
}: RulesPanelProps) {
  const { sheet } = grid;
  const { nameOf, selected, rangesOf, act } = useCells({ grid, say });
  const rules = sheet.rules?.() ?? [];
  const changing = (was: SheetRule): Open => ({
    was,
    list: rules,
    named: nameOf(was.range),
    gone: false,
    choice: read(was.rule, was.range),
    where: nameOf(was.range),
  });
  const fresh = (): Open => ({
    was: null,
    list: rules,
    named: '',
    gone: false,
    choice: FRESH,
    where: selected(),
  });
  const [opened, setOpen] = useState<Open | null>(() => (rules.length ? null : fresh()));
  let open = opened;
  if (open?.was && !same(open.list, rules)) {
    // Others change the list too, and rows come and go. What nobody typed over follows.
    const { was, list, named, where, choice } = open;
    const now = placeOf(was, list, rules);
    if (now) {
      const follows = where === named;
      open = {
        ...open,
        was: now,
        list: rules,
        named: nameOf(now.range),
        choice: carriedOver(choice, was, now, follows),
        where: follows ? nameOf(now.range) : where,
      };
    } else open = { ...open, was: null, gone: true };
    setOpen(open);
  }

  const { panel, focus } = useFocusIn(asked);
  const back = (at?: number) => {
    setOpen(null);
    focus.current = [at === undefined ? '[data-first]' : `[data-rule="${at}"]`];
  };

  const ranges = open && rangesOf(open.where);
  useShown(ranges, onShow);

  const save = ({ was, choice }: Open): boolean => {
    const [first] = ranges ?? [];
    if (!ranges || !first) return false;
    if (was) {
      const kept = [write(read(was.rule, was.range), was.range), was.range];
      if (ranges.length === 1 && same([write(choice, first), first], kept)) return true;
      choice = rebased(choice, was, first);
    }
    const at = was?.at ?? 0;
    const edits = ranges.map((range, i): SheetEdit => {
      const rule = { range, rule: write(shifted(choice, first, range), range) };
      return { type: 'rule', at: at + i, rule, add: !was || i > 0 };
    });
    if (!act(edits, was ? 'Conditional format changed.' : 'Conditional format added.'))
      return false;
    const now = sheet.rules?.() ?? [];
    const own = was && now.find((rule) => rule.at === at);
    // What belongs to another kind stays in the form, for whoever only looks at this one. When there is
    // more than one now, the list has them.
    if (own && ranges.length === 1) setOpen({ ...changing(own), list: now, choice });
    else back(at);
    return true;
  };

  const remove = (rule: SheetRule, i: number) => {
    const done = 'Conditional format deleted. Undo brings it back.';
    if (!act([{ type: 'rule', at: rule.at, rule: null }], done)) return;
    const next = sheet.rules?.()[Math.min(i, rules.length - 2)];
    focus.current = [next ? `[data-rule="${next.at}"]` : '[data-first]'];
  };
  const move = (rule: SheetRule, to: SheetRule | undefined, way: 'up' | 'down') => {
    if (to && act([{ type: 'rank', from: rule.at, to: to.at }], `Moved ${way}.`))
      focus.current = [`[data-move="${way} ${to.at}"]`, `[data-rule="${to.at}"]`];
  };

  return (
    <SidePanel
      ref={panel}
      mode="panel"
      open={!hidden}
      title="Conditional formats"
      className="sc-rules"
      tabIndex={-1}
      onClose={onClose}
      onKeyDown={(e) => {
        if (e.key !== 'Escape' || e.defaultPrevented) return;
        e.preventDefault();
        if (open && rules.length) back(open.was?.at);
        else onClose();
      }}
    >
      {open ? (
        <RuleForm
          open={open}
          look={look}
          readOnly={readOnly}
          ranges={ranges?.length ?? 0}
          onChange={setOpen}
          onSelected={() => setOpen({ ...open, where: selected() })}
          onSave={() => save(open)}
          onCancel={() => (rules.length ? back(open.was?.at) : onClose())}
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
              New conditional format
            </Button>
          </div>
          {rules.length > 1 && <p>Where two disagree about a cell, the higher one counts.</p>}
          {rules.length === 0 && <p>This sheet has no conditional formats.</p>}
          <ul>
            {rules.map((rule, i) => {
              const choice = read(rule.rule, rule.range);
              const words = `${describe(choice)}, ${nameOf(rule.range)}`;
              return (
                <li key={rule.at} className="sc-rule">
                  <button
                    type="button"
                    className="sc-rule-open"
                    data-rule={rule.at}
                    onClick={() => {
                      focus.current = ['[data-first]'];
                      setOpen(changing(rule));
                    }}
                  >
                    <Sample choice={choice} look={look} />
                    <span className="sc-rule-words">
                      <span>{describe(choice)}</span>
                      <span>{nameOf(rule.range)}</span>
                    </span>
                  </button>
                  {rules.length > 1 && (
                    <>
                      <IconButton
                        size="sm"
                        label={`Move up: ${words}`}
                        data-move={`up ${rule.at}`}
                        disabled={readOnly || i === 0}
                        onClick={() => move(rule, rules[i - 1], 'up')}
                      >
                        <ArrowUp size={ICON_SIZE.md} aria-hidden="true" />
                      </IconButton>
                      <IconButton
                        size="sm"
                        label={`Move down: ${words}`}
                        data-move={`down ${rule.at}`}
                        disabled={readOnly || i === rules.length - 1}
                        onClick={() => move(rule, rules[i + 1], 'down')}
                      >
                        <ArrowDown size={ICON_SIZE.md} aria-hidden="true" />
                      </IconButton>
                    </>
                  )}
                  <IconButton
                    size="sm"
                    label={`Delete: ${words}`}
                    disabled={readOnly}
                    onClick={() => remove(rule, i)}
                  >
                    <Trash2 size={ICON_SIZE.md} aria-hidden="true" />
                  </IconButton>
                </li>
              );
            })}
          </ul>
        </>
      )}
    </SidePanel>
  );
}

/** A small picture to choose, from a group of them. */
function Pictures({
  legend,
  options,
  look,
  problem,
  children,
}: {
  legend: string;
  options: { name: string; shown: Choice; on: boolean; choose: () => void }[];
  look: SheetLook;
  problem?: string | undefined;
  children?: ReactNode;
}) {
  const id = useId();
  return (
    <fieldset aria-describedby={problem && `${id}-problem`}>
      <legend>{legend}</legend>
      <div className="sc-rule-choices">
        {options.map(({ name, shown, on, choose }) => (
          <label key={name} className="sc-rule-choice" title={name}>
            <input type="radio" name={id} checked={on} onChange={choose} />
            <Sample choice={shown} look={look} />
            <span className="dc-sr-only">{name}</span>
          </label>
        ))}
      </div>
      {problem && (
        <p id={`${id}-problem`} className="sc-rule-problem">
          {problem}
        </p>
      )}
      {children}
    </fieldset>
  );
}

function RuleForm({
  open,
  look,
  readOnly,
  ranges,
  onChange,
  onSelected,
  onSave,
  onCancel,
}: {
  open: Open;
  look: SheetLook;
  readOnly: boolean;
  /** How many ranges the cells as typed are, and 0 when they are no cells. */
  ranges: number;
  onChange: (open: Open) => void;
  onSelected: () => void;
  /** False when the workbook refused, which the page tells. */
  onSave: () => boolean;
  onCancel: () => void;
}) {
  const { choice } = open;
  const { kind, style, stops } = choice;
  const id = useId();
  // Nothing is wrong yet while the person is still choosing.
  const [tried, setTried] = useState(false);
  const form = useRef<HTMLFormElement>(null);
  const problem = problemOf(choice);
  const where = !ranges
    ? 'Type cells, such as B2:B20.'
    : ranges > 1 && ['top', 'bottom', 'duplicate'].includes(kind)
      ? 'This format compares cells of one range. Type only one.'
      : undefined;
  const set = (change: Partial<Choice>) => onChange({ ...open, choice: { ...choice, ...change } });
  const dress = (change: { [K in keyof CellStyle]: CellStyle[K] | undefined }) =>
    set({ style: JSON.parse(JSON.stringify({ ...style, ...change })) as CellStyle });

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
    key: 'a' | 'b' | 'where',
    label: string,
    value: string,
    onValue: (to: string) => void,
    wrong: string | undefined,
    hint?: string,
  ) => (
    <div>
      <label htmlFor={`${id}-${key}`}>{label}</label>
      <input
        id={`${id}-${key}`}
        className="sc-rule-field"
        autoComplete="off"
        spellCheck={false}
        placeholder={hint}
        value={value}
        aria-invalid={(tried && !!wrong) || undefined}
        aria-describedby={tried && wrong ? `${id}-${key}-problem` : undefined}
        onChange={(e) => onValue(e.target.value)}
      />
      {tried && wrong && (
        <p id={`${id}-${key}-problem`} className="sc-rule-problem">
          {wrong}
        </p>
      )}
    </div>
  );
  const colour = (what: 'color' | 'fill', label: string, names: Record<string, string>) => {
    const now = style[what];
    return (
      <div>
        <label htmlFor={`${id}-${what}`}>{label}</label>
        <Choose
          id={`${id}-${what}`}
          value={now ?? ''}
          onChange={(e) => dress({ [what]: e.target.value || undefined })}
        >
          <option value="">As it is</option>
          {Object.entries(names).map(([token, name]) => (
            <option key={token} value={token}>
              {name}
            </option>
          ))}
          {now && !names[now] && <option value={now}>{now}</option>}
        </Choose>
      </div>
    );
  };
  const first = inputs(kind) === 2 ? 'Lowest' : { formula: 'Formula', top: 'How many', bottom: 'How many', contains: 'Text' }[kind as string]; // prettier-ignore
  const own = open.was && read(open.was.rule, open.was.range);
  const scales = SCALES.some(([, s]) => coloursOf(s) === coloursOf(own?.stops ?? FRESH.stops))
    ? SCALES
    : [['The colors it had', own!.stops] as const, ...SCALES];
  const bars = [...new Set([...Object.keys(BARS), own?.color ?? FRESH.color])];

  return (
    <form ref={form} className="sc-rule-form" onSubmit={submit} onBlur={onBlur} noValidate>
      {open.gone && (
        <p role="status">This conditional format was deleted meanwhile. You can add it again.</p>
      )}
      <fieldset className="sc-rule-form" disabled={readOnly}>
        <div>
          <label htmlFor={`${id}-kind`}>Format</label>
          <Choose
            id={`${id}-kind`}
            data-first
            value={kind}
            onChange={(e) => {
              const to = e.target.value as Kind;
              set({ kind: to, a: carried(choice, to) });
              setTried(false);
            }}
          >
            {KINDS.map(([group, kinds]) => (
              <optgroup key={group} label={group}>
                {kinds.map(([kind, name]) => (
                  <option key={kind} value={kind}>
                    {name}
                  </option>
                ))}
              </optgroup>
            ))}
          </Choose>
        </div>
        {inputs(kind) > 0 &&
          field(
            'a',
            first ?? 'Value',
            choice.a,
            (a) => set({ a }),
            problem.a,
            kind === 'formula' ? '=B2>$D$1' : undefined,
          )}
        {inputs(kind) > 1 && field('b', 'Highest', choice.b, (b) => set({ b }), problem.b)}
        {kind === 'formula' && <p>Write it for the first cell. The others follow.</p>}
        {hasStyle(kind) && (
          <Pictures
            legend="Style"
            look={look}
            problem={tried ? problem.style : undefined}
            options={LOOKS.map(([name, shown]) => ({
              name,
              shown: { ...FRESH, style: shown },
              on: same(Object.entries(shown).sort(), Object.entries(style).sort()),
              choose: () => set({ style: shown }),
            }))}
          />
        )}
        {hasStyle(kind) && (
          <>
            <div className="sc-rule-pair">
              {colour('color', 'Text', INKS)}
              {colour('fill', 'Fill', FILLS)}
            </div>
            <div className="sc-rule-pair">
              {(['bold', 'italic'] as const).map((what) => (
                <label key={what} className="dc-check sc-rule-check">
                  <input
                    type="checkbox"
                    checked={!!style[what]}
                    onChange={(e) => dress({ [what]: e.target.checked || undefined })}
                  />
                  {what === 'bold' ? 'Bold' : 'Italic'}
                </label>
              ))}
            </div>
          </>
        )}
        {kind === 'colorScale' && (
          <Pictures
            legend="Colors, from the lowest to the highest"
            look={look}
            options={scales.map(([name, given]) => ({
              name,
              shown: { ...FRESH, kind, stops: [...given] },
              on: coloursOf([...given]) === coloursOf(stops),
              // Places that someone chose stay, where there are as many.
              choose: () =>
                set({
                  stops: given.map(({ at, color }, i) => ({
                    at: given.length === own?.stops.length ? own.stops[i]!.at : at,
                    color,
                  })),
                }),
            }))}
          />
        )}
        {kind === 'dataBar' && (
          <Pictures
            legend="Color"
            look={look}
            options={bars.map((color) => ({
              name: BARS[color] ?? color,
              shown: { ...FRESH, kind, color },
              on: color === choice.color,
              choose: () => set({ color }),
            }))}
          >
            <p>Negative numbers have red bars, on the other side.</p>
          </Pictures>
        )}
        {kind === 'icons' && (
          <>
            <Pictures
              legend="Icons, from the lowest to the highest"
              look={look}
              options={Object.entries(SETS).map(([one, name]) => ({
                name,
                shown: { ...choice, set: one as IconSet },
                on: one === choice.set,
                choose: () => set({ set: one as IconSet }),
              }))}
            />
            <label className="dc-check sc-rule-check">
              <input
                type="checkbox"
                checked={choice.reverse}
                onChange={(e) => set({ reverse: e.target.checked })}
              />
              The other way round
            </label>
          </>
        )}
        {field('where', 'Cells', open.where, (where) => onChange({ ...open, where }), where)}
        <div>
          <button type="button" className="sc-link" onClick={onSelected}>
            Use the selected cells
          </button>
        </div>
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
