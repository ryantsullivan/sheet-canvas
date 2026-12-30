// Data validation as the panel shows it: what a person chooses, and the limit that stands for it.
import { shiftFormula, type Hue, type Limit, type Range, type RuleOp } from '@sheet-canvas/grid';

type Compared = 'integer' | 'decimal' | 'date' | 'textLength';
export type Kind = 'values' | 'source' | 'checkbox' | Compared | 'formula';

export const KINDS: [Kind, string][] = [
  ['values', 'A choice from a list'],
  ['source', 'A value that other cells hold'],
  ['checkbox', 'A checkbox'],
  ['integer', 'A whole number'],
  ['decimal', 'A number'],
  ['date', 'A date'],
  ['textLength', 'Text of a certain length'],
  ['formula', 'Anything that makes a formula true'],
];
const OPS: [RuleOp, number: string, date: string][] = [
  ['between', 'Between', 'Between'],
  ['notBetween', 'Not between', 'Not between'],
  ['equal', 'Equal to', 'On'],
  ['notEqual', 'Not equal to', 'Not on'],
  ['greater', 'Greater than', 'After'],
  ['less', 'Less than', 'Before'],
  ['greaterOrEqual', 'At least', 'On or after'],
  ['lessOrEqual', 'At most', 'On or before'],
];
export const opsOf = (kind: Kind): [RuleOp, string][] =>
  OPS.map(([op, number, date]) => [op, kind === 'date' ? date : number]);

/** A limit as it is being chosen. What the kind does not use stays, for when the person goes back. */
export interface Choice {
  kind: Kind;
  /** The choices, one on each line. */
  values: string;
  /** The colors of the choices, by their text; null where they show none. */
  colors: Readonly<Record<string, Hue | 'none'>> | null;
  /** The cells that hold them. */
  source: string;
  op: RuleOp;
  a: string;
  b: string;
  formula: string;
  message: string;
  /** Whether the cell may be empty. */
  blank: boolean;
}

export const FRESH: Choice = {
  kind: 'values',
  values: '',
  colors: null,
  source: '',
  op: 'between',
  a: '',
  b: '',
  formula: '',
  message: '',
  blank: true,
};

export const isCompared = (kind: Kind): kind is Compared =>
  ['integer', 'decimal', 'date', 'textLength'].includes(kind);
export const takesTwo = (op: RuleOp): boolean => op === 'between' || op === 'notBetween';
/** Choices on lines. One alone with a comma in it keeps the end of its line, so that it stays one. */
const lined = (values: readonly unknown[]) =>
  values.join('\n') + (values.length === 1 && String(values[0]).includes(',') ? '\n' : '');

/** One on each line, where a comma is part of a choice. On a single line, commas part them as in Excel. */
export const choicesIn = (text: string): string[] =>
  text.split(text.includes('\n') ? '\n' : ',').map((one) => one.trim()).filter(Boolean); // prettier-ignore

/** The colors that choices get by themselves, one after another. */
const TURNS: Hue[] = ['gray', 'blue', 'green', 'yellow', 'red', 'purple', 'teal', 'orange', 'pink'];
/** Each choice with its color, or `none`. One that nobody gave a color gets one that no other has. */
export function coloredChoices({ values, colors }: Choice): [text: string, hue: Hue | 'none'][] {
  const texts = [...new Set(choicesIn(values))];
  if (!colors) return texts.map((text) => [text, 'none']);
  const taken = new Set(texts.map((text) => colors[text]));
  let turn = 0;
  return texts.map((text) => {
    const own = colors[text];
    if (own) return [text, own];
    const free = TURNS.find((hue) => !taken.has(hue)) ?? TURNS[turn++ % TURNS.length]!;
    taken.add(free);
    return [text, free];
  });
}

/** Cells without the signs that hold them all in place. A sheet's name can have one of its own. */
function plain(source: string): string {
  const at = source.lastIndexOf('!') + 1;
  const cells = source.slice(at);
  const held = /^\$[a-z]+\$\d+(:\$[a-z]+\$\d+)?$/i.test(cells);
  return source.slice(0, at) + (held ? cells.replaceAll('$', '') : cells);
}

/** A value as a person types it. In a file, a date can be the number of its day too. */
function shown(type: Compared, value: string | number | undefined): string {
  if (type === 'date' && typeof value === 'number' && Number.isInteger(value) && value > 60)
    return new Date(Date.UTC(1899, 11, 30) + value * 86_400_000).toISOString().slice(0, 10);
  return String(value ?? '');
}

/** The color of each choice. In a file, one can be written with other capitals than its choice. */
function colorsBy(colors: Record<string, Hue>, values: readonly (string | number)[]) {
  const all = new Map(Object.entries(colors).map(([text, hue]) => [text.toLowerCase(), hue]));
  const of = (text: string): Hue | 'none' => colors[text] ?? all.get(text.toLowerCase()) ?? 'none';
  return Object.fromEntries(values.map((value) => [value, of(String(value))]));
}

export function read(limit: Limit): Choice {
  const own = { ...FRESH, message: limit.message ?? '', blank: limit.allowBlank !== false };
  switch (limit.type) {
    case 'list':
      return limit.source !== undefined
        ? { ...own, kind: 'source', source: plain(limit.source) }
        : {
            ...own,
            values: lined(limit.values ?? []),
            colors: limit.colors ? colorsBy(limit.colors, limit.values ?? []) : null,
          };
    case 'checkbox':
      return { ...own, kind: 'checkbox' };
    case 'formula':
      return { ...own, kind: 'formula', formula: limit.formula };
    default:
      return {
        ...own,
        kind: limit.type,
        op: limit.op,
        a: shown(limit.type, limit.value),
        b: shown(limit.type, limit.to),
      };
  }
}

/** What keeps a choice from being a limit yet, by the field that it is about. */
export function problemOf(choice: Choice): Partial<Record<keyof Choice, string>> {
  const { kind, op } = choice;
  if (kind === 'values') return choicesIn(choice.values).length ? {} : { values: 'Type a choice.' };
  if (kind === 'source') return choice.source.trim() ? {} : { source: 'Type cells, such as F2:F9.' }; // prettier-ignore
  if (kind === 'checkbox') return {};
  if (kind === 'formula') return choice.formula.trim() ? {} : { formula: 'Type a formula.' };
  const wrong = kind === 'date' ? 'Type a date.' : 'Type a number.';
  return {
    ...(!choice.a.trim() && { a: wrong }),
    ...(takesTwo(op) && !choice.b.trim() && { b: wrong }),
  };
}

const asFormula = (text: string) => (text.startsWith('=') ? text : `=${text}`);

/**
 * The limit for a choice. `was` is the one it was made of, for the same first cell: what the person left
 * alone there goes back as it was written.
 */
export function write(choice: Choice, was?: Limit): Limit {
  const { kind, op } = choice;
  const first = was && read(was);
  const left = (key: 'source' | 'a' | 'b') => first?.kind === kind && choice[key] === first[key];
  const more = {
    ...(choice.message.trim() && { message: choice.message.trim() }),
    ...(!choice.blank && { allowBlank: false }),
  };
  if (kind === 'checkbox') return { type: 'checkbox' };
  if (kind === 'values') {
    const colors = coloredChoices(choice).filter((one): one is [string, Hue] => one[1] !== 'none');
    return {
      type: 'list',
      values: choicesIn(choice.values),
      ...(colors.length && { colors: Object.fromEntries(colors) }),
      ...more,
    };
  }
  if (kind === 'source') {
    const source = was?.type === 'list' && left('source') ? was.source! : choice.source.trim();
    // Colors of cells that hold the choices are Claude's to give, and stay.
    const colors = was?.type === 'list' && was.source !== undefined && was.colors;
    return { type: 'list', source, ...(colors && { colors }), ...more };
  }
  if (kind === 'formula')
    return { type: 'formula', formula: asFormula(choice.formula.trim()), ...more };
  const old = was && 'value' in was ? was : null;
  const value = old && left('a') ? old.value : choice.a.trim();
  const to = takesTwo(op) && { to: old?.to !== undefined && left('b') ? old.to : choice.b.trim() };
  return { type: kind, op, value, ...to, ...more };
}

const KEYS = Object.keys(FRESH) as (keyof Choice)[];

/** What the person has chosen on top of a limit that is itself different now. */
export function carriedOver(choice: Choice, was: Limit, now: Limit): Choice {
  const first = read(was);
  const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);
  const own = KEYS.filter((key) => !same(choice[key], first[key]));
  return { ...read(now), ...Object.fromEntries(own.map((key) => [key, choice[key]])) };
}

/** A limit as it reads for other cells, so that its formulas look at the same places beside them. */
export function rebased(limit: Limit, from: Range, to: Range): Limit {
  const move = <T extends string | number | undefined>(text: T): T =>
    typeof text === 'string' && text.startsWith('=')
      ? (shiftFormula(text, to.top - from.top, to.left - from.left) as T)
      : text;
  switch (limit.type) {
    case 'list':
      return limit.source === undefined
        ? limit
        : { ...limit, source: move(`=${limit.source}`).slice(1) };
    case 'checkbox':
      return limit;
    case 'formula':
      return { ...limit, formula: move(limit.formula) };
    default:
      return { ...limit, value: move(limit.value), ...(limit.to !== undefined && { to: move(limit.to) }) }; // prettier-ignore
  }
}
