// Reads formula text just far enough for editing it: where the references are, so they can be coloured,
// pointed at, made absolute and shifted when a formula is copied. The engine does the real parsing.
import { MAX_COLS, MAX_ROWS, colName, colNumber, parseRange, rangeName } from './address';
import type { Cell, Range } from './model';

export type TokenKind = 'ref' | 'name' | 'func' | 'string' | 'number' | 'error' | 'op' | 'space';

export interface Token {
  kind: TokenKind;
  start: number;
  end: number;
  text: string;
  /** For a reference: the sheet it names, if any, and the range it covers. */
  sheet?: string;
  range?: Range;
}

const CELL = String.raw`\$?[A-Za-z]{1,3}\$?[1-9]\d{0,6}`;
const AREA = String.raw`(?:${CELL}(?::${CELL})?|\$?[A-Za-z]{1,3}:\$?[A-Za-z]{1,3}|\$?[1-9]\d{0,6}:\$?[1-9]\d{0,6})(?![\p{L}\p{N}_.(])`;
const REF = new RegExp(String.raw`(?:('(?:[^']|'')+'|[\p{L}_][\p{L}\p{N}_.]*)!)?(${AREA})`, 'uy');
// A table reference keeps its brackets, so a column called "Q1" is not taken for a cell.
const INSIDE = String.raw`(?:[^\[\]]|\[[^\]]*\])`;
const BRACKETS = String.raw`\[${INSIDE}*\]`;
const NAME = new RegExp(
  String.raw`(?:'(?:[^']|'')+'!)?[\p{L}_\\][\p{L}\p{N}_.\\!]*(?:${BRACKETS})?|${BRACKETS}`,
  'uy',
);
const RULES: [TokenKind, RegExp][] = [
  ['space', /\s+/y],
  ['string', /"(?:[^"]|"")*"?/y],
  ['error', /#[A-Za-z][A-Za-z/0]*[!?]?/y],
  ['func', /[\p{L}_][\p{L}\p{N}_.]*(?=\()/uy],
  ['name', NAME],
  ['number', /(?:\d+\.?\d*|\.\d+)(?:[eE][+-]?\d+)?/y],
];

export const isFormula = (text: string): boolean => text.startsWith('=') && text.length > 1;

export function tokenize(formula: string): Token[] {
  const tokens: Token[] = [];
  let at = 0;
  const push = (kind: TokenKind, length: number, more: Partial<Token> = {}) => {
    tokens.push({
      kind,
      start: at,
      end: at + length,
      text: formula.slice(at, at + length),
      ...more,
    });
    at += length;
  };
  next: while (at < formula.length) {
    REF.lastIndex = at;
    const ref = REF.exec(formula);
    if (ref) {
      const range = parseRange(ref[2]!);
      if (range) {
        const sheet = ref[1]?.replace(/^'|'$/g, '').replace(/''/g, "'");
        push('ref', ref[0].length, { range, ...(sheet === undefined ? {} : { sheet }) });
        continue;
      }
    }
    for (const [kind, rule] of RULES) {
      rule.lastIndex = at;
      const m = rule.exec(formula);
      if (m) {
        push(kind, m[0].length);
        continue next;
      }
    }
    push('op', 1);
  }
  return tokens;
}

const PART = /(\$?)([A-Za-z]{1,3})?(\$?)([1-9]\d{0,6})?/;

export interface Part {
  colFixed: boolean;
  col: number | null;
  rowFixed: boolean;
  row: number | null;
}

function readPart(text: string): Part {
  // A row alone, such as `$4`, has its dollar sign in the first group.
  const rowOnly = /^(\$?)(\d+)$/.exec(text);
  if (rowOnly) return { colFixed: false, col: null, rowFixed: !!rowOnly[1], row: +rowOnly[2]! };
  const m = PART.exec(text)!;
  return {
    colFixed: !!m[1],
    col: m[2] ? colNumber(m[2]) : null,
    rowFixed: !!m[3],
    row: m[4] ? +m[4] : null,
  };
}

const writePart = (p: Part): string =>
  (p.col === null ? '' : (p.colFixed ? '$' : '') + colName(p.col)) +
  (p.row === null ? '' : (p.rowFixed ? '$' : '') + p.row);

/** Rewrites the address in each reference, keeping the sheet name and everything around it. */
export function mapRefs(
  formula: string,
  change: (parts: Part[], token: Token) => Part[] | null,
): string {
  if (!isFormula(formula)) return formula;
  return tokenize(formula)
    .map((t) => {
      if (t.kind !== 'ref') return t.text;
      const bang = t.text.lastIndexOf('!') + 1;
      const parts = change(t.text.slice(bang).split(':').map(readPart), t);
      return t.text.slice(0, bang) + (parts ? parts.map(writePart).join(':') : '#REF!');
    })
    .join('');
}

/** The formula as it reads once copied `rows` down and `cols` across: relative references move along. */
export function shiftFormula(formula: string, rows: number, cols: number): string {
  if (!rows && !cols) return formula;
  return mapRefs(formula, (parts) => {
    const moved = parts.map((p) => ({
      ...p,
      col: p.col === null || p.colFixed ? p.col : p.col + cols,
      row: p.row === null || p.rowFixed ? p.row : p.row + rows,
    }));
    const inside = moved.every(
      (p) =>
        (p.col === null || (p.col >= 1 && p.col <= MAX_COLS)) &&
        (p.row === null || (p.row >= 1 && p.row <= MAX_ROWS)),
    );
    return inside ? moved : null;
  });
}

/**
 * The formula of a cell once rows have become columns: what it read two rows up, it reads two columns to
 * the left. A row that is held becomes a column that is, and a cell held in place stays.
 */
export function turnFormula(formula: string, from: Cell, to: Cell): string {
  return mapRefs(formula, (parts) => {
    const moved = parts.map((p): Part => {
      const col = p.col !== null && !p.colFixed;
      const row = p.row !== null && !p.rowFixed;
      if (col && row) return { ...p, col: to.col + p.row! - from.row, row: to.row + p.col! - from.col }; // prettier-ignore
      if (row && p.col !== null)
        return { ...p, col: to.col + p.row! - from.row, row: p.col, colFixed: false, rowFixed: true }; // prettier-ignore
      if (col && p.row !== null)
        return { ...p, row: to.row + p.col! - from.col, col: p.row, rowFixed: false, colFixed: true }; // prettier-ignore
      return {
        ...p,
        col: col ? p.col! + to.col - from.col : p.col,
        row: row ? p.row! + to.row - from.row : p.row,
      };
    });
    const inside = moved.every(
      (p) =>
        (p.col === null || (p.col >= 1 && p.col <= MAX_COLS)) &&
        (p.row === null || (p.row >= 1 && p.row <= MAX_ROWS)),
    );
    return inside ? moved : null;
  });
}

/** The reference the caret touches, if any. */
export const refAt = (formula: string, caret: number): Token | undefined =>
  isFormula(formula)
    ? tokenize(formula).find((t) => t.kind === 'ref' && t.start <= caret && caret <= t.end)
    : undefined;

/** F4: A1, then $A$1, A$1, $A1 and back, for the reference at the caret. */
export function cycleAbsolute(
  formula: string,
  caret: number,
): { text: string; caret: number } | null {
  const token = refAt(formula, caret);
  if (!token) return null;
  const bang = token.text.lastIndexOf('!') + 1;
  const parts = token.text.slice(bang).split(':').map(readPart);
  const first = parts[0]!;
  const whole = first.col === null || first.row === null;
  let col: boolean;
  let row: boolean;
  if (whole) col = row = !(first.colFixed || first.rowFixed);
  else if (first.colFixed && first.rowFixed) [col, row] = [false, true];
  else if (first.rowFixed) [col, row] = [true, false];
  else if (first.colFixed) [col, row] = [false, false];
  else [col, row] = [true, true];
  const next =
    token.text.slice(0, bang) +
    parts.map((p) => writePart({ ...p, colFixed: col, rowFixed: row })).join(':');
  return {
    text: formula.slice(0, token.start) + next + formula.slice(token.end),
    caret: token.start + next.length,
  };
}

/** Whether a click on a cell, with the caret here, should put that cell's address in the formula. */
export function takesReference(formula: string, caret: number): boolean {
  if (!formula.startsWith('=')) return false;
  const before = formula.slice(0, caret);
  const last = tokenize(before)
    .filter((t) => t.kind !== 'space')
    .at(-1);
  return last?.kind === 'op' && !'%)}#!'.includes(last.text);
}

/**
 * Every range a formula reads on this sheet, once each, in the order they first appear. With
 * `elsewhere`, references to other sheets are listed too.
 */
export function rangesRead(
  formula: string,
  sheet: string,
  resolveName?: (name: string) => Range | null,
  elsewhere = false,
): { key: string; range: Range; token: Token }[] {
  if (!isFormula(formula)) return [];
  const found = new Map<string, { key: string; range: Range; token: Token }>();
  for (const token of tokenize(formula)) {
    const range = rangeOf(token, sheet, resolveName) ?? (elsewhere ? token.range : null);
    if (!range) continue;
    const key = refKey(token);
    if (!found.has(key)) found.set(key, { key, range, token });
  }
  return [...found.values()];
}

function rangeOf(
  token: Token,
  sheet: string,
  resolveName?: (name: string) => Range | null,
): Range | null {
  if (token.kind === 'name') return resolveName?.(token.text) ?? null;
  if (token.kind !== 'ref' || !token.range) return null;
  return token.sheet === undefined || token.sheet.toLowerCase() === sheet.toLowerCase()
    ? token.range
    : null;
}

/** What goes before a reference to another sheet: `Costs!`, or `'Unit costs'!` where quotes are needed. */
export function sheetPrefix(name: string): string {
  // A name that reads as a cell, such as `Q1` or `R1C1`, or as a truth value needs them too.
  const plain =
    /^[\p{L}_][\p{L}\p{N}_.]*$/u.test(name) &&
    !/^(?:[a-z]{1,3}\d+|r\d*|c\d*|r\d*c\d*|true|false)$/i.test(name);
  return `${plain ? name : `'${name.replaceAll("'", "''")}'`}!`;
}

/** The same cells get the same colour however they are written: `B4`, `$B$4` or `b4`. */
export const refKey = (token: Token): string =>
  token.range
    ? `${(token.sheet ?? '').toLowerCase()}!${rangeName(token.range)}`
    : token.text.toLowerCase();

/** Which colour, counting from 0, each reference or known name in a formula has, by token start. */
export function refColors(
  formula: string,
  isName: (name: string) => boolean = () => false,
): Map<number, number> {
  const keys = new Map<string, number>();
  const colors = new Map<number, number>();
  if (!isFormula(formula)) return colors;
  for (const token of tokenize(formula)) {
    if (token.kind !== 'ref' && !(token.kind === 'name' && isName(token.text))) continue;
    const key = refKey(token);
    if (!keys.has(key)) keys.set(key, keys.size);
    colors.set(token.start, keys.get(key)!);
  }
  return colors;
}

const R1C1 = String.raw`(?:R(?:\[-?\d+\]|\d+)?(?:C(?:\[-?\d+\]|\d+)?)?|C(?:\[-?\d+\]|\d+)?)`;
const R1C1_AREA = new RegExp(
  // Text, sheet names and what is in a table reference's brackets are passed over.
  String.raw`"(?:[^"]|"")*"|'(?:[^']|'')+'|[\p{L}_][\p{L}\p{N}_.]*(?!\[-?\d+\])${BRACKETS}|\[[@#\[]${INSIDE}*\]|(?<![\p{L}\p{N}_.\]])(${R1C1})(?::(${R1C1}))?(?![\p{L}\p{N}_.(\[!])`,
  'gu',
);

/** Turns `=R[-1]C*2`, the way some spreadsheets copy formulas, into addresses as seen from a cell. */
export function fromR1C1(formula: string, row: number, col: number): string {
  const place = (part: string | undefined, from: number) =>
    part === undefined
      ? { at: null, fixed: false }
      : part === ''
        ? { at: from, fixed: false }
        : part.startsWith('[')
          ? { at: from + Number(part.slice(1, -1)), fixed: false }
          : { at: Number(part), fixed: true };
  const read = (text: string): Part => {
    const y = place(/R(\[-?\d+\]|\d*)/.exec(text)?.[1], row);
    const x = place(/C(\[-?\d+\]|\d*)/.exec(text)?.[1], col);
    return { row: y.at, rowFixed: y.fixed, col: x.at, colFixed: x.fixed };
  };
  return formula.replace(
    R1C1_AREA,
    (all, first: string | undefined, second: string | undefined) => {
      if (first === undefined) return all;
      const a = read(first);
      const whole = a.row === null || a.col === null;
      const parts = second !== undefined ? [a, read(second)] : whole ? [a, { ...a }] : [a];
      // An open end, as in B5:B, runs to the edge of the sheet.
      if (parts.some((p) => p.row !== null))
        for (const p of parts) p.row ??= p === a ? 1 : MAX_ROWS;
      if (parts.some((p) => p.col !== null))
        for (const p of parts) p.col ??= p === a ? 1 : MAX_COLS;
      const inside = parts.every(
        (p) =>
          (p.row === null || (p.row >= 1 && p.row <= MAX_ROWS)) &&
          (p.col === null || (p.col >= 1 && p.col <= MAX_COLS)),
      );
      return inside ? parts.map(writePart).join(':') : '#REF!';
    },
  );
}
