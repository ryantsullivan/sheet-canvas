// What to offer while a formula is typed: the functions and names that fit the word at the caret, and
// the arguments of the function the caret is in.
import { parseRange } from './address';
import { isFormula, tokenize } from './formula';
import { FUNCTIONS, type FunctionInfo } from './functions';
import type { Choice, Hue, SheetName } from './model';

export interface Suggestion {
  name: string;
  /** A choice is for the whole cell, and the others for the word being typed. */
  kind: 'function' | 'name' | 'choice';
  about: string;
  /** What a choice puts in the cell, where the list shows it another way. */
  input?: string;
  /** The color that a choice shows on. */
  color?: Hue;
}

/** The list under the word being typed. */
export interface Suggestions {
  /** Where the word is in the formula. */
  start: number;
  end: number;
  items: Suggestion[];
  /** The one a Tab takes, or -1 while the word may already be what was meant. */
  index: number;
  /** Whether the arrows chose it, so that Enter takes it as well. */
  picked: boolean;
}

const WORD = /[\p{L}_\\][\p{L}\p{N}_.\\]*$/u;
const MOST = 40;

/** What fits the word before the caret, or null when there is nothing to offer. */
export function suggest(
  text: string,
  caret: number,
  names: readonly SheetName[] = [],
): Suggestions | null {
  if (!isFormula(text)) return null;
  const word = WORD.exec(text.slice(0, caret))?.[0];
  if (!word || /^[\p{L}\p{N}_.\\!([:]/u.test(text.slice(caret))) return null;
  const start = caret - word.length;
  // Not inside a string, a table's brackets, another sheet's name or a reference such as $B$4.
  const tokens = tokenize(text);
  const token = tokens.find((t) => t.start <= start && t.end > start);
  if (token?.start !== start || !['name', 'ref', 'func'].includes(token.kind)) return null;
  if (/[$:!\d.\]]$/.test(text.slice(0, start))) return null;
  // A quote or a square bracket that is still open would otherwise have been part of a name.
  if (tokens.some((t) => t.start < start && (t.text === "'" || t.text === '['))) return null;

  const typed = word.toUpperCase();
  const fits = (name: string) => name.toUpperCase().startsWith(typed);
  const byName = [...names]
    .filter((n) => fits(n.name))
    .sort((a, b) => a.name.length - b.name.length || a.name.localeCompare(b.name));
  const found = [...FUNCTIONS.values()].filter((f) => fits(f.name));
  const rank = (f: FunctionInfo) => (f.common ? 0 : 1);
  // Among the everyday ones the short come first: SUM before SUBSTITUTE, and IF before INDEX.
  const length = (f: FunctionInfo) => (f.common ? f.name.length : 0);
  found.sort((a, b) => rank(a) - rank(b) || length(a) - length(b));
  const all: Suggestion[] = [
    ...byName.map((n) => ({ name: n.name, kind: 'name' as const, about: n.refersTo ?? '' })),
    ...found.map((f) => ({ name: f.name, kind: 'function' as const, about: f.about })),
  ];
  // What was typed in full comes before anything it is only the start of.
  const exact = (s: Suggestion) => s.name.toUpperCase() === typed;
  const items = [...all.filter(exact), ...all.filter((s) => !exact(s))].slice(0, MOST);
  if (!items.length) return null;
  const whole = byName.some((n) => n.name.toUpperCase() === typed) || !!parseRange(word);
  if (whole && items.length === 1 && items[0]!.kind === 'name') return null;
  return { start, end: caret, items, index: whole ? -1 : 0, picked: false };
}

/** The choices of a cell that fit what is typed in it, or all of them for a list that was opened. */
export function suggestChoices(
  text: string,
  choices: readonly Choice[],
  all = false,
): Suggestions | null {
  const typed = text.trim().toLowerCase();
  const shown = (c: Choice) => [c.text.toLowerCase(), c.input.toLowerCase()];
  const same = (c: Choice) => shown(c).includes(typed);
  let fits = choices;
  if (!all) {
    if (!typed || isFormula(text)) return null;
    // What was typed in full comes first, then what begins with it.
    const rank = (c: Choice) => (same(c) ? 0 : shown(c).some((s) => s.startsWith(typed)) ? 1 : 2);
    fits = choices
      .filter((c) => shown(c).some((s) => s.includes(typed)))
      .sort((a, b) => rank(a) - rank(b));
  }
  if (!fits.length) return null;
  const items = fits.map(({ text, input, color }) => ({
    name: text,
    kind: 'choice' as const,
    about: '',
    input,
    ...(color && { color }),
  }));
  // Enter takes the one that is chosen, so it is only one that the person can have meant.
  const begins = fits.filter((c) => shown(c).some((s) => s.startsWith(typed)));
  const only = !/^\W*\d/.test(typed) && begins.length === 1 ? fits.indexOf(begins[0]!) : -1;
  const exact = fits.findIndex(same);
  const index = all || exact >= 0 ? exact : only;
  return { start: 0, end: text.length, items, index, picked: true };
}

/** The function the caret is in, and which of its arguments. */
export interface Call {
  info: FunctionInfo;
  /**
   * Places in `info.args`: usually one. Two when the argument may be another of those that repeat or the
   * one after them, and none when there are more than the function takes.
   */
  args: number[];
}

export function callAt(text: string, caret: number): Call | null {
  if (!isFormula(text)) return null;
  // The brackets open at the caret: the function each belongs to, if any, and the commas in it so far.
  const open: { name: string | null; commas: number }[] = [];
  let name: string | null = null;
  for (const t of tokenize(text)) {
    if (t.end > caret) break;
    if (t.kind === 'op') {
      const top = open.at(-1);
      if (t.text === '(' || t.text === '{') open.push({ name, commas: 0 });
      else if (t.text === ')' || t.text === '}') open.pop();
      else if (t.text === ',' && top) top.commas++;
    }
    name = t.kind === 'func' ? t.text.toUpperCase().replace(/^(_XLFN\.|_XLWS\.)+/, '') : null;
  }
  // Brackets that only group, or hold a list, belong to an argument of the function around them. A
  // function this list does not know says nothing, rather than the one around it.
  const inside = open.findLast((o) => o.name !== null);
  const info = inside && FUNCTIONS.get(inside.name!);
  return info ? { info, args: argsAt(info, inside.commas) } : null;
}

function argsAt({ args, repeats, last }: FunctionInfo, index: number): number[] {
  if (!repeats) return index < args.length ? [index] : [];
  const head = args.length - last;
  const again = index < head ? index : head - repeats + ((index - head) % repeats);
  const mayEnd =
    last > 0 && (index >= head ? (index - head) % repeats === 0 : args[index]!.optional);
  return mayEnd ? [again, head] : [again];
}
