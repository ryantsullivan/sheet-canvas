// Conditional formats as the panel shows them: what a person chooses, and the rule that stands for it.
// Some choices are formulas in the file, written the way Excel writes them, and are read back as choices.
import {
  cellName,
  rangeName,
  shiftFormula,
  type CellStyle,
  type IconSet,
  type Range,
  type Rule,
  type RuleOp,
  type RuleStop,
} from '@sheet-canvas/grid';

type Written = 'contains' | 'blank' | 'filled' | 'duplicate' | 'top' | 'bottom';
export type Kind = RuleOp | Written | 'formula' | 'colorScale' | 'dataBar' | 'icons';

/** What each kind is called, in the groups that the panel offers them in. */
export const KINDS: [group: string, kinds: [Kind, string][]][] = [
  [
    'Style cells by their value',
    [
      ['greater', 'Greater than'],
      ['less', 'Less than'],
      ['greaterOrEqual', 'At least'],
      ['lessOrEqual', 'At most'],
      ['between', 'Between'],
      ['notBetween', 'Not between'],
      ['equal', 'Equal to'],
      ['notEqual', 'Not equal to'],
      ['contains', 'Text contains'],
      ['top', 'Among the highest'],
      ['bottom', 'Among the lowest'],
      ['duplicate', 'There more than once'],
      ['blank', 'Empty'],
      ['filled', 'Not empty'],
    ],
  ],
  ['Style cells by a formula', [['formula', 'A formula is true']]],
  [
    'Mark every number with',
    [
      ['colorScale', 'A color scale'],
      ['dataBar', 'Data bars'],
      ['icons', 'Icons'],
    ],
  ],
];
const WORDS = new Map(KINDS.flatMap(([, kinds]) => kinds));

/** A rule as it is being chosen. What the kind does not use stays, for when the person goes back. */
export interface Choice {
  kind: Kind;
  a: string;
  b: string;
  style: CellStyle;
  stops: RuleStop[];
  color: string;
  set: IconSet;
  reverse: boolean;
}

export const FRESH: Choice = {
  kind: 'greater',
  a: '',
  b: '',
  style: { color: 'danger', fill: 'delete-soft' },
  stops: [
    { at: 'min', color: 'surface' },
    { at: 'max', color: 'success' },
  ],
  color: 'accent',
  set: 'arrows3',
  reverse: false,
};

/** How many values a person gives for a kind. */
export const inputs = (kind: Kind): 0 | 1 | 2 =>
  kind === 'between' || kind === 'notBetween'
    ? 2
    : ['blank', 'filled', 'duplicate', 'colorScale', 'dataBar', 'icons'].includes(kind)
      ? 0
      : 1;

export const hasStyle = (kind: Kind): boolean => !['colorScale', 'dataBar', 'icons'].includes(kind);

const takes = (kind: Kind) =>
  kind === 'top' || kind === 'bottom'
    ? 'count'
    : kind === 'formula' || !inputs(kind)
      ? kind
      : 'value';

/** What is typed already, as far as it means something for another kind. */
export function carried({ kind, a }: Choice, to: Kind): string {
  if (!inputs(to) || takes(kind) === takes(to)) return a;
  // One without a field keeps what the one before it had, so only the text itself can tell.
  const fits = { count: /^\d+$/, formula: /^=/ }[takes(to) as string] ?? /^/;
  if (!inputs(kind) && fits.test(a.trim())) return a;
  return takes(to) === 'count' ? '10' : '';
}

const fixed = (range: Range) => rangeName(range).replace(/([A-Z]+)|(\d+)/g, '$$$&');

/** The formula of a kind that has no rule of its own, for the first cell of a range. */
function written(kind: Written, range: Range, a: string): string {
  const cell = cellName({ row: range.top, col: range.left });
  const all = fixed(range);
  switch (kind) {
    case 'contains':
      return `=ISNUMBER(SEARCH("${a.replaceAll('"', '""')}",${cell}))`;
    case 'blank':
      return `=LEN(TRIM(${cell}))=0`;
    case 'filled':
      return `=LEN(TRIM(${cell}))>0`;
    case 'duplicate':
      return `=AND(${cell}<>"",COUNTIF(${all},${cell})>1)`;
    case 'top':
      return `=AND(ISNUMBER(${cell}),${cell}>=LARGE(${all},MIN(${a},COUNT(${all}))))`;
    case 'bottom':
      return `=AND(ISNUMBER(${cell}),${cell}<=SMALL(${all},MIN(${a},COUNT(${all}))))`;
  }
}

/** The choice that a formula was written for, if any. */
function choiceOf(formula: string, range: Range): Pick<Choice, 'kind' | 'a'> | null {
  const text = /^=ISNUMBER\(SEARCH\("(.*)",[^"]*$/s.exec(formula)?.[1]?.replaceAll('""', '"') ?? '';
  const count = /MIN\((\d+),COUNT/.exec(formula)?.[1] ?? '';
  const tried: [Written, string][] = [
    ['contains', text],
    ['blank', ''],
    ['filled', ''],
    ['duplicate', ''],
    ['top', count],
    ['bottom', count],
  ];
  const found = tried.find(([kind, a]) => written(kind, range, a) === formula);
  return found ? { kind: found[0], a: found[1] } : null;
}

/** A value as a person types it. Text that would read as something else has a mark before it, as in a cell. */
function typed(value: string | number | undefined): string {
  if (typeof value !== 'string') return String(value ?? '');
  if (/^=(TRUE|FALSE)$/.test(value)) return value.slice(1);
  const plain = /^(=|\d{4}-\d\d-\d\d$)/.test(value);
  return !plain && /^(['\d\s$€£¥+\-.(]|(true|false)$)/i.test(value) ? `'${value}` : value;
}

export function read(rule: Rule, range: Range): Choice {
  switch (rule.rule) {
    case 'cell':
      return { ...FRESH, kind: rule.op, a: typed(rule.value), b: typed(rule.to), style: rule.style }; // prettier-ignore
    case 'formula': {
      const own = { kind: 'formula' as const, a: rule.formula };
      return { ...FRESH, ...(choiceOf(rule.formula, range) ?? own), style: rule.style };
    }
    case 'colorScale':
      return { ...FRESH, kind: 'colorScale', stops: rule.stops };
    case 'dataBar':
      return { ...FRESH, kind: 'dataBar', color: rule.color };
    case 'icons':
      return { ...FRESH, kind: 'icons', set: rule.set, reverse: !!rule.reverse };
  }
}

/** What keeps a choice from being a rule yet, by the field that it is about. */
export function problemOf({ kind, a, b, style }: Choice): {
  a?: string;
  b?: string;
  style?: string;
} {
  const problem: ReturnType<typeof problemOf> = {};
  const needs = inputs(kind);
  if (needs > 0 && !a.trim()) problem.a = kind === 'formula' ? 'Type a formula.' : 'Type a value.';
  else if ((kind === 'top' || kind === 'bottom') && !/^\s*[1-9]\d{0,6}\s*$/.test(a))
    problem.a = 'Type a whole number above 0.';
  if (needs > 1 && !b.trim()) problem.b = 'Type a value.';
  if (hasStyle(kind) && !Object.values(style).some(Boolean))
    problem.style = 'Choose how the cells look.';
  return problem;
}

export function write(choice: Choice, range: Range): Rule {
  const { kind, style, stops, color, set, reverse } = choice;
  const a = choice.a.trim();
  switch (kind) {
    case 'colorScale':
      return { rule: 'colorScale', stops };
    case 'dataBar':
      return { rule: 'dataBar', color };
    case 'icons':
      return { rule: 'icons', set, ...(reverse && { reverse }) };
    case 'formula':
      return { rule: 'formula', formula: a.startsWith('=') ? a : `=${a}`, style };
    case 'contains':
    case 'blank':
    case 'filled':
    case 'duplicate':
    case 'top':
    case 'bottom':
      return { rule: 'formula', formula: written(kind, range, kind === 'contains' ? choice.a : a), style }; // prettier-ignore
    default:
      return { rule: 'cell', op: kind, value: a, ...(inputs(kind) > 1 && { to: choice.b.trim() }), style }; // prettier-ignore
  }
}

/** A rule in a few words. */
export function describe({ kind, a, b }: Choice): string {
  const word = WORDS.get(kind)!;
  if (kind === 'formula') return a;
  const many = a === '1' ? '' : `${a} `;
  if (kind === 'top') return `The ${many}highest`;
  if (kind === 'bottom') return `The ${many}lowest`;
  if (kind === 'contains') return `${word} “${a}”`;
  if (inputs(kind) === 2) return `${word} ${a} and ${b}`;
  return inputs(kind) === 1 ? `${word} ${a}` : word;
}

type Moved = (text: string) => string;
/** Moves what a formula says of cells beside it, as when a cell with the formula is copied. */
const moving =
  (from: Range, to: Range): Moved =>
  (text) =>
    shiftFormula(text, to.top - from.top, to.left - from.left);
const isFormula = (kind: Kind, text: string) =>
  kind === 'formula' || (takes(kind) === 'value' && text.trimStart().startsWith('='));

/** A choice made for the first cell of one range, for the first cell of another. */
export function shifted(choice: Choice, from: Range, to: Range): Choice {
  const move = moving(from, to);
  const one = (text: string) => {
    if (!isFormula(choice.kind, text)) return text;
    const formula = text.trim();
    return move(formula.startsWith('=') ? formula : `=${formula}`);
  };
  return { ...choice, a: one(choice.a), b: one(choice.b) };
}

const KEYS = Object.keys(FRESH) as (keyof Choice)[];
const alike = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);
const pick = (choice: Choice, keys: (keyof Choice)[]) =>
  Object.fromEntries(keys.map((key) => [key, choice[key]])) as Partial<Choice>;

/** What the person has chosen on top of a rule that is itself different now. */
export function carriedOver(choice: Choice, was: Placed, now: Placed, follows: boolean): Choice {
  const first = read(was.rule, was.range);
  const own = KEYS.filter((key) => !alike(choice[key], first[key]));
  // What was typed for the first cell is for where that cell went.
  const mine = follows ? shifted(choice, was.range, now.range) : choice;
  return { ...read(now.rule, now.range), ...pick(mine, own) };
}

/** The choice for other cells: a formula that the person left alone keeps looking at the same places beside it. */
export function rebased(choice: Choice, was: Placed, to: Range): Choice {
  const first = read(was.rule, was.range);
  const moved = shifted(choice, was.range, to);
  const kept = (['a', 'b'] as const).filter((key) => choice[key] === first[key]);
  return { ...choice, ...pick(moved, kept) };
}

interface Placed {
  range: Range;
  rule: Rule;
}

/**
 * Where a rule is after a change to the list. The ones that are the same before and after hold the rest in
 * place: a rule that is not among them is one that changed, if as many are between the same two. Null when
 * it is gone, or when nobody can tell.
 */
export function placeOf<T extends { at: number }>(
  was: T,
  before: readonly T[],
  after: readonly T[],
): T | null {
  const plain = ({ at: _, ...rest }: T) => JSON.stringify(rest);
  const [old, now] = [before.map(plain), after.map(plain)];
  const own = plain(was);
  const place = before.findIndex((rule) => rule.at === was.at);
  const same = after.filter((_, i) => now[i] === own);
  // Of several that are the same, the first stays the first.
  const nth = old.slice(0, place).filter((text) => text === own).length;
  if (same.length) return same[Math.min(nth, same.length - 1)]!;
  if (place < 0) return null;
  const single = (texts: string[], text: string) =>
    texts.indexOf(text) >= 0 && texts.indexOf(text) === texts.lastIndexOf(text);
  const held = (i: number) => single(old, old[i]!) && single(now, old[i]!);
  let [low, high] = [place - 1, place + 1];
  while (low >= 0 && !held(low)) low--;
  while (high < old.length && !held(high)) high++;
  const from = low < 0 ? -1 : now.indexOf(old[low]!);
  const to = high < old.length ? now.indexOf(old[high]!) : now.length;
  return to - from === high - low ? after[from + place - low]! : null;
}
