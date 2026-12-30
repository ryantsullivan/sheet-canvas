// The cells that a text names, to make them links: what Claude says of a number, and comments.
import { parseRange, type Range } from '@sheet-canvas/grid';
import { placeOf } from './links';
import type { SheetInfo } from './workbook';

export interface Place {
  sheet: string;
  range: Range;
}

/** A part of a text, with the cells it names if it does. */
export interface Part {
  text: string;
  place?: Place;
}

// `'My sheet'!A1:B2`, `Plan!A1`, or `A1` alone. A letter, a digit or the like beside it makes it a part of
// a word, and a bracket after it a function such as LOG10(…). Quotes and punctuation may stand around it.
const AREA = String.raw`\$?[A-Za-z]{1,3}\$?\d{1,7}(?::\$?[A-Za-z]{1,3}\$?\d{1,7})?`;
const REFERENCE = new RegExp(
  String.raw`(?<![\p{L}\p{N}_.$!])((?:'(?:[^']|'')+'|[\p{L}\p{N}_.]+)!)?(${AREA})(?![\p{L}\p{N}_(]|[!:]\$?[\p{L}\p{N}]|\.\d)`,
  'gu',
);

/**
 * Takes a text apart. An address without a sheet means one on `here`. It has to be in capitals, and must
 * not be a period such as Q1. In a formula Q1 is a cell, and a text, a table's column
 * or a sheet can be called that.
 */
export function partsOf(
  text: string,
  sheets: readonly SheetInfo[],
  here?: string,
  formula = false,
): Part[] {
  const parts: Part[] = [];
  const names = formula
    ? [...text.matchAll(NAMES)].map((m) => ({ from: m.index, to: m.index + m[0].length }))
    : [];
  let from = 0;
  for (const match of text.matchAll(REFERENCE)) {
    const [whole, sheet, area = ''] = match;
    if (names.some((name) => match.index > name.from && match.index < name.to)) continue;
    const isPeriod = !formula && !sheet && PERIOD.test(area);
    const place = sheet ? placeOf(whole, sheets) : here && !isPeriod ? alone(area, here) : null;
    if (!place) continue;
    if (match.index > from) parts.push({ text: text.slice(from, match.index) });
    parts.push({ text: whole, place });
    from = match.index + whole.length;
  }
  if (from < text.length || !parts.length) parts.push({ text: text.slice(from) });
  return parts;
}

/** What a formula has in quotes or brackets: texts, sheets and columns. */
const NAMES = /"[^"]*"|'(?:[^']|'')*'|\[[^\]]*\]/g;

/** Quarters, halves and years look like cells: Q1, H2, FY27. */
const PERIOD = /^(?:Q[1-4]|H[12]|FY\d{2,4})$/;

function alone(area: string, sheet: string): Place | null {
  if (area !== area.toUpperCase()) return null;
  const range = parseRange(area);
  return range && { sheet, range };
}
