// Looks and links of single words in a cell. The rules are those of `crates/sheet-model/src/words.rs`: only
// typed text has them, and they go over what the whole cell looks like.
import { isFormula } from './formula';
import { LINK, over } from './theme';
import type { CellInput, CellStyle, CellView, StyleChange } from './model';

/** What some words have besides the look of their cell. */
export interface WordLook {
  bold?: true;
  italic?: true;
  underline?: true;
  strike?: true;
  color?: string;
  /** Where they lead, as a cell's `link` has it. */
  link?: string;
}

/** A piece of a cell's text with one look. The pieces of a cell make up all of its text. */
export interface Run extends WordLook {
  text: string;
}

export const MARKS = ['bold', 'italic', 'underline', 'strike'] as const;
export type Mark = (typeof MARKS)[number];

export const lookOf = ({ text: _, ...look }: Run): WordLook => look;

const LOOKS = [...MARKS, 'color', 'link'] as const;
const alike = (a: WordLook, b: WordLook): boolean => LOOKS.every((what) => a[what] === b[what]);
const isPlain = (look: WordLook): boolean => alike(look, {});

export const plain = (text: string): Run[] => (text ? [{ text }] : []);
export const textOf = (runs: readonly Run[]): string => runs.map(({ text }) => text).join('');
export const isMarked = (runs: readonly Run[]): boolean => runs.some((run) => !isPlain(run));

/** The same text in as few pieces as it takes. */
function joined(runs: readonly Run[]): Run[] {
  const out: Run[] = [];
  for (const run of runs) {
    const last = out.at(-1);
    if (last && alike(last, run)) last.text += run.text;
    else if (run.text) out.push({ ...run });
  }
  return out;
}

export const sameRuns = (a: readonly Run[], b: readonly Run[]): boolean =>
  a.length === b.length && a.every((run, i) => run.text === b[i]!.text && alike(run, b[i]!));

export function sliced(runs: readonly Run[], from: number, to = Infinity): Run[] {
  const out: Run[] = [];
  let at = 0;
  for (const run of runs) {
    const text = run.text.slice(Math.max(0, from - at), Math.max(0, to - at));
    if (text) out.push({ ...run, text });
    at += run.text.length;
  }
  return out;
}

/** Puts pieces in the place of a part of the text. */
export const spliced = (
  runs: readonly Run[],
  from: number,
  to: number,
  by: readonly Run[],
): Run[] => joined([...sliced(runs, 0, from), ...by, ...sliced(runs, to)]);

/** The look that text gets which is typed over a part: that of what it replaces, or of what is before it. */
export function lookAt(runs: readonly Run[], from: number, to = from): WordLook {
  const [first] = sliced(runs, from, Math.max(to, from + 1));
  const [before] = from ? sliced(runs, from - 1, from) : [];
  const like = from < to ? first : (before ?? first);
  if (!like) return {};
  const { link, ...look } = lookOf(like);
  // What is typed right after a link, or before one, is not a part of it.
  return link && (from < to || first?.link === before?.link) ? { ...look, link } : look;
}

/** Puts text in the place of a part, with the look that is there. */
export const typedOver = (runs: readonly Run[], from: number, to: number, text: string, look = lookAt(runs, from, to)): Run[] =>
  spliced(runs, from, to, text ? [{ ...look, text }] : []); // prettier-ignore

/**
 * The pieces of a text after it was changed to another. `caret` is where the change ends, which tells
 * which of several equal letters is new.
 */
export function carried(runs: readonly Run[], text: string, caret: number, look?: WordLook): Run[] {
  const was = textOf(runs);
  if (was === text) return [...runs];
  let after = text.length - caret;
  const least = Math.min(was.length, text.length);
  if (after < 0 || after > least || !was.endsWith(text.slice(caret))) {
    after = 0;
    while (after < least && was.at(-1 - after) === text.at(-1 - after)) after++;
  }
  let from = 0;
  while (from < least - after && was[from] === text[from]) from++;
  return typedOver(runs, from, was.length - after, text.slice(from, text.length - after), look);
}

/** Gives a part of the text a look. `null` takes one away. */
export function marked(
  runs: readonly Run[],
  from: number,
  to: number,
  change: { [what in keyof WordLook]?: WordLook[what] | false | null },
): Run[] {
  const part = sliced(runs, from, to).map((run) => {
    const all = Object.entries({ ...run, ...change });
    return Object.fromEntries(all.filter(([, value]) => value)) as unknown as Run;
  });
  return spliced(runs, from, to, part);
}

/** What all of the pieces have in common. */
export function common(runs: readonly Run[]): WordLook {
  const [first, ...rest] = runs;
  if (!first) return {};
  const shared = Object.entries(lookOf(first)).filter(([what, value]) =>
    rest.every((run) => run[what as keyof WordLook] === value),
  );
  return Object.fromEntries(shared);
}

/** How words look in a cell that looks like `style`. */
export function wordStyle(style: CellStyle, { link, ...own }: WordLook): CellStyle {
  return over(link ? over(style, LINK) : style, own);
}

/** The places that the words of a cell lead to, each once. */
export const linksOf = (view: Pick<CellView, 'words'> | null | undefined): string[] => [
  ...new Set(view?.words?.flatMap(({ link }) => link ?? [])),
];

/** The mark before a text that would read as something else is no part of it. */
const start = (input: string): number => (input.startsWith("'") ? 1 : 0);

/** The pieces of all that is typed for a cell, its mark of a text included. */
export function runsFor(input: string, view: Pick<CellView, 'words'> | null): Run[] {
  const words = view?.words;
  const [mark, text] = [input.slice(0, start(input)), input.slice(start(input))];
  return words && textOf(words) === text ? joined([...plain(mark), ...words]) : plain(input);
}

/** What to say of the words when something is typed: nothing when none has a look. */
export function wordsFor(input: string, runs: readonly Run[]): Pick<CellInput, 'words'> {
  if (isFormula(input) || textOf(runs) !== input) return {};
  const words = joined(sliced(runs, start(input)));
  return isMarked(words) ? { words } : {};
}

/** Whether what is typed is words, which can have a look of their own, and no number or formula. */
export const hasWords = (text: string): boolean =>
  !isFormula(text) && (text.startsWith("'") || /\p{L}/u.test(text));

/** The web or mail address that a text is, and nothing else. This is as long as Excel takes one. */
export function addressIn(text: string): string | null {
  const to = text.trim();
  // A part of an address means nothing away from its page.
  return /^(https?:\/\/|mailto:)[^\s\p{Cc}]+$/iu.test(to) && to.length <= 2079 ? to : null;
}

/** The part of a change of look that words can have; null when it is about more than that. */
export function forWords({ bold, italic, underline, strike, color, ...rest }: StyleChange) {
  if (Object.values(rest).some((value) => value !== undefined)) return null;
  const all = Object.entries({ bold, italic, underline, strike, color });
  return Object.fromEntries(all.filter(([, value]) => value !== undefined)) as {
    [what in Mark]?: boolean | null;
  } & { color?: string | null };
}
