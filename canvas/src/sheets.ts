// The rules for sheets, which are Excel's: what a name may be, and which sheet shows.
import type { SheetInfo } from './workbook';

const LONGEST = 31;

/** Why a name cannot be used, as a sentence, or null when it can. */
export function nameProblem(name: string, others: readonly string[]): string | null {
  if (!name.trim()) return 'A sheet needs a name.';
  if (name.length > LONGEST) return `A name has at most ${LONGEST} characters.`;
  const bad = /[:\\/?*[\]]/.exec(name)?.[0];
  if (bad) return `A name cannot contain "${bad}".`;
  if (/\p{Cc}/u.test(name)) return 'A name cannot contain tabs or other hidden characters.';
  if (/^'|'$/.test(name)) return 'A name cannot start or end with an apostrophe.';
  if (others.some((o) => o.toLowerCase() === name.toLowerCase()))
    return 'Another sheet has this name.';
  return null;
}

/** The first free name of the form "Sheet 4", or "Sheet4" beside such names, as Excel gives them. */
export function freeName(sheets: readonly SheetInfo[]): string {
  const taken = new Set(sheets.map((s) => s.name.toLowerCase()));
  const gap = sheets.some((s) => /^sheet\d+$/i.test(s.name)) ? '' : ' ';
  for (let n = sheets.length + 1; ; n++)
    if (!taken.has(`sheet ${n}`) && !taken.has(`sheet${n}`)) return `Sheet${gap}${n}`;
}

/** The name of a copy, as in Excel: `Plan (2)`. A long name is cut, as Excel takes 31 characters. */
export function copyName(name: string, sheets: readonly SheetInfo[]): string {
  const taken = new Set(sheets.map((s) => s.name.toLowerCase()));
  const base = name.replace(/ \(\d+\)$/, '');
  for (let n = 2; ; n++) {
    const end = ` (${n})`;
    const copy = base.slice(0, 31 - end.length).trimEnd() + end;
    if (!taken.has(copy.toLowerCase())) return copy;
  }
}

/** An id for a new sheet, which nobody else picks at the same time. */
export function freeId(sheets: readonly SheetInfo[]): string {
  for (;;) {
    const id = `sheet-${Math.random().toString(36).slice(2, 8)}`;
    if (!sheets.some((s) => s.id === id)) return id;
  }
}

/** The sheet to show when the open one is gone or hidden: the one nearest to where it was. */
export function nearest(
  sheets: readonly SheetInfo[],
  open: string | null,
  before: readonly SheetInfo[] = [],
): SheetInfo | undefined {
  const shown = sheets.filter((s) => !s.hidden);
  const here = shown.find((s) => s.id === open);
  if (here || open === null) return here ?? shown[0];
  const at = before.findIndex((s) => s.id === open);
  const after = before.slice(at + 1).concat(before.slice(0, Math.max(at, 0)).reverse());
  const id = after.find((b) => shown.some((s) => s.id === b.id))?.id;
  return shown.find((s) => s.id === id) ?? shown[0];
}
