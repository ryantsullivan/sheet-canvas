// The fill handle: what goes in the cells it is dragged over. Formulas are copied with their references
// moved along; numbers, percentages, dates, times, weekdays, months, quarters and "Item 1" carry on as a series.
import { height, width } from './address';
import { isFormula, shiftFormula } from './formula';
import type { CellInput, Range, SheetSource } from './model';

export type FillMode = 'series' | 'copy';

const LISTS = [
  ['January', 'February', 'March', 'April', 'May', 'June', 'July', 'August', 'September', 'October', 'November', 'December'],
  ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'],
  ['Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday', 'Sunday'],
  ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun'],
]; // prettier-ignore

const DAY = 86_400_000;
const NUMBER = /^[+-]?(?:\d+\.?\d*|\.\d+)(?:e[+-]?\d+)?$/i;
/** A date, with or without a time of day, as the workbook files write it. */
const DATE = /^(\d{4}-\d\d-\d\d)(T\d\d:\d\d(?::\d\d(?:\.\d+)?)?)?$/;

const PERCENT = /^[+-]?(?:\d+\.?\d*|\.\d+)(?:e[+-]?\d+)?%$/i;
/** A time of day or a duration, such as 9:15, 2:30 PM or 26:30:00. */
const TIME = /^(\d{1,4}):([0-5]\d)(?::([0-5]\d))?(?: ([AP])M)?$/;
const HOUR = 3600;

type Next = (index: number) => string;
type Kind = 'formula' | 'number' | 'percent' | 'time' | 'date' | 'text' | 'empty';

const mod = (a: number, n: number): number => ((a % n) + n) % n;

function kindOf(input: string): Kind {
  if (input === '') return 'empty';
  if (isFormula(input)) return 'formula';
  if (NUMBER.test(input)) return 'number';
  if (PERCENT.test(input)) return 'percent';
  if (TIME.test(input)) return 'time';
  return dayOf(input) === null ? 'text' : 'date';
}

function dayOf(input: string): number | null {
  const date = DATE.exec(input)?.[1];
  if (!date) return null;
  const time = Date.parse(date);
  return !Number.isNaN(time) && isoDay(time / DAY) === date ? time / DAY : null;
}

const isoDay = (day: number): string => new Date(day * DAY).toISOString().slice(0, 10);

/** Sums such as 0.1 + 0.2 come out as people write them. */
const tidy = (n: number): string => String(Number(n.toPrecision(14)));

/** The straight line through the values, as Excel fits it: exact when they are evenly spaced. */
function line(values: number[]): (index: number) => number {
  const n = values.length;
  const even = values.every(
    (v, i) => i < 2 || Math.abs(v - values[i - 1]! - (values[1]! - values[0]!)) < 1e-9,
  );
  if (even) return (i) => values[0]! + (values[1]! - values[0]!) * i;
  const midX = (n - 1) / 2;
  const midY = values.reduce((a, b) => a + b, 0) / n;
  let top = 0;
  let bottom = 0;
  values.forEach((v, i) => {
    top += (i - midX) * (v - midY);
    bottom += (i - midX) ** 2;
  });
  return (i) => midY + (top / bottom) * (i - midX);
}

const monthOf = (day: number) => {
  const d = new Date(day * DAY);
  return { month: d.getUTCFullYear() * 12 + d.getUTCMonth(), date: d.getUTCDate() };
};

/** A date some months on, held to the last day of a shorter month. */
function inMonth(month: number, date: number): string {
  const last = new Date(Date.UTC(Math.floor(month / 12), mod(month, 12) + 1, 0)).getUTCDate();
  return isoDay(Date.UTC(Math.floor(month / 12), mod(month, 12), Math.min(date, last)) / DAY);
}

function secondsOf(time: string): number {
  const [, h, m, s, half] = TIME.exec(time)!;
  const hours = half ? (+h! % 12) + (half === 'P' ? 12 : 0) : +h!;
  return hours * HOUR + +m! * 60 + +(s ?? 0);
}

/** Times go on by what lies between them, and one alone by an hour, as in Excel. */
function times(inputs: string[]): Next {
  const from = inputs.map(secondsOf);
  const at = line(from.length > 1 ? from : [from[0]!, from[0]! + HOUR]);
  const half = inputs.some((t) => t.endsWith('M'));
  const long = inputs.some((t) => t.split(':').length > 2);
  const two = (n: number) => String(n).padStart(2, '0');
  return (i) => {
    let n = Math.round(at(i));
    // A time of day starts again at midnight, and there is no time below none.
    if (half || n < 0) n = mod(n, 24 * HOUR);
    const hours = Math.floor(n / HOUR);
    const rest = `:${two(Math.floor(n / 60) % 60)}${long || n % 60 ? `:${two(n % 60)}` : ''}`;
    return half ? `${((hours + 11) % 12) + 1}${rest} ${hours < 12 ? 'AM' : 'PM'}` : hours + rest;
  };
}

function dates(days: number[]): Next {
  if (days.length === 1) return (i) => isoDay(days[0]! + i);
  const parts = days.map(monthOf);
  const step = parts[1]!.month - parts[0]!.month;
  const lastDays = days.every((d) => monthOf(d + 1).date === 1);
  const date = lastDays ? 31 : parts[0]!.date;
  const monthly =
    step !== 0 &&
    parts.every((p, i) => p.month === parts[0]!.month + step * i && (lastDays || p.date === date));
  if (monthly) return (i) => inMonth(parts[0]!.month + step * i, date);
  const at = line(days);
  return (i) => isoDay(Math.round(at(i)));
}

/** Weekdays, months, quarters and text that ends in a number; null when the text is just text. */
function words(texts: string[]): Next | null {
  for (const list of LISTS) {
    const places = texts.map((t) => list.findIndex((w) => w.toLowerCase() === t.toLowerCase()));
    if (places.includes(-1)) continue;
    const first = places[0]!;
    const step = places.length > 1 ? mod(places[1]! - first, list.length) || list.length : 1;
    if (!places.every((p, i) => p === mod(first + step * i, list.length))) return null;
    const sample = texts[0]!;
    const dress = (w: string) =>
      sample === sample.toUpperCase() ? w.toUpperCase() : sample === sample.toLowerCase() ? w.toLowerCase() : w; // prettier-ignore
    return (i) => dress(list[mod(first + step * i, list.length)]!);
  }
  // The last digits of a time such as 10:59 do not count on.
  if (texts.some((t) => /\d:\d+$/.test(t))) return null;
  const parts = texts.map((t) => /^(.*?)(\d+)$/s.exec(t));
  const head = parts[0]?.[1];
  if (head === undefined || !parts.every((p) => p?.[1] === head)) return null;
  const at = line(
    parts.length > 1 ? parts.map((p) => +p![2]!) : [+parts[0]![2]!, +parts[0]![2]! + 1],
  );
  const digits = parts[0]![2]!.startsWith('0') ? parts[0]![2]!.length : 0;
  const quarter =
    /(?:^|\s)(?:q|qtr|quarter ?)$/i.test(head) && parts.every((p) => +p![2]! >= 1 && +p![2]! <= 4);
  return (i) => {
    const n = Math.round(at(i));
    return head + String(quarter ? mod(n - 1, 4) + 1 : Math.abs(n)).padStart(digits, '0');
  };
}

/**
 * How one row or column of the source carries on. Index 0 is its first cell; an index past the end, or
 * below 0 when filling up or left, is a cell being filled.
 */
export function carryOn(source: string[], mode: FillMode = 'series'): (index: number) => string {
  const n = source.length;
  const copy: Next = (i) => source[mod(i, n)]!;
  if (mode === 'copy') return copy;
  // Runs of one kind each make their own series: 1, 2, "a" goes on as 3, 4, "a".
  const runs: { from: number; length: number; next: Next }[] = [];
  for (let from = 0; from < n;) {
    const kind = kindOf(source[from]!);
    let to = from + 1;
    while (to < n && kindOf(source[to]!) === kind) to++;
    const inputs = source.slice(from, to);
    let next: Next | null = null;
    if (kind === 'date') {
      const times = new Set(inputs.map((t) => DATE.exec(t)![2] ?? ''));
      const day = dates(inputs.map((t) => dayOf(t)!));
      // The days go on and the time of day stays; mixed times have no one way to go on.
      if (times.size === 1) next = (i) => day(i) + [...times][0]!;
    }
    if (kind === 'text') next = words(inputs);
    else if (kind === 'number' && inputs.length > 1) {
      const at = line(inputs.map(Number));
      next = (i) => tidy(at(i));
    } else if (kind === 'percent' && inputs.length > 1) {
      const at = line(inputs.map((t) => parseFloat(t)));
      next = (i) => `${tidy(at(i))}%`;
    } else if (kind === 'time') next = times(inputs);
    runs.push({ from, length: to - from, next: next ?? ((i) => inputs[mod(i, inputs.length)]!) });
    from = to;
  }
  return (index) => {
    const place = mod(index, n);
    const lap = Math.floor(index / n);
    const run = runs.find((r) => place >= r.from && place < r.from + r.length)!;
    return run.next(lap * run.length + place - run.from);
  };
}

/** The inputs for the cells of `target` outside `source`. The two share either rows or columns. */
export function fillCells(
  sheet: Pick<SheetSource, 'input'>,
  source: Range,
  target: Range,
  mode: FillMode = 'series',
): CellInput[] {
  const down = source.left === target.left && source.right === target.right;
  const cells: CellInput[] = [];
  const lines = down ? width(source) : height(source);
  const many = down ? height(source) : width(source);
  const [from, to, start] = down
    ? [target.top, target.bottom, source.top]
    : [target.left, target.right, source.left];
  for (let l = 0; l < lines; l++) {
    const inputs = Array.from({ length: many }, (_, i) =>
      down
        ? sheet.input(source.top + i, source.left + l)
        : sheet.input(source.top + l, source.left + i),
    );
    const next = carryOn(inputs, mode);
    for (let at = from; at <= to; at++) {
      const index = at - start;
      if (index >= 0 && index < many) continue;
      const original = inputs[mod(index, many)]!;
      const away = index - mod(index, many);
      const input = isFormula(original)
        ? shiftFormula(original, down ? away : 0, down ? 0 : away)
        : next(index);
      cells.push(
        down ? { row: at, col: source.left + l, input } : { row: source.top + l, col: at, input },
      );
    }
  }
  return cells;
}

/** Where a drag of the fill handle to a cell reaches: along the axis it went further on. */
export function fillTarget(source: Range, row: number, col: number): Range {
  const down = row > source.bottom ? row - source.bottom : row < source.top ? row - source.top : 0;
  const across =
    col > source.right ? col - source.right : col < source.left ? col - source.left : 0;
  if (!down && !across) {
    // Back inside the source: what is past the pointer is left out, and gets cleared.
    const up = source.bottom - row;
    const back = source.right - col;
    return up >= back ? { ...source, bottom: row } : { ...source, right: col };
  }
  if (Math.abs(down) >= Math.abs(across))
    return { ...source, top: Math.min(source.top, row), bottom: Math.max(source.bottom, row) };
  return { ...source, left: Math.min(source.left, col), right: Math.max(source.right, col) };
}
