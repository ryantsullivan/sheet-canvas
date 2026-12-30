// A small calculator for the mock sheet: enough of Excel's formulas to try the grid with. The real
// sheet is calculated by the shared engine.
import { tokenize, type Token } from '../src/formula';
import type { Range } from '../src/model';

export type Value = number | string | boolean | null | CellError;
export class CellError {
  constructor(readonly code: string) {}
}

export interface Reader {
  value(row: number, col: number): Value;
  name(name: string): Range | null;
  sheet: string;
  used(): Range | null;
}

const fail = (code: string): never => {
  throw new CellError(code);
};

export function evaluate(formula: string, from: Reader): Value {
  const tokens = tokenize(formula.slice(1)).filter((t) => t.kind !== 'space');
  let at = 0;
  const peek = () => tokens[at]?.text;
  const take = (text: string) => peek() === text && !!++at;

  const number = (v: Value | Value[]): number => {
    const one = Array.isArray(v) ? (v.length === 1 ? v[0]! : fail('#VALUE!')) : v;
    if (one instanceof CellError) throw one;
    if (one === null || one === '') return 0;
    const n = Number(one);
    return Number.isNaN(n) ? fail('#VALUE!') : n;
  };
  const scalar = (v: Value | Value[]): Value => {
    const one = Array.isArray(v) ? (v[0] ?? null) : v;
    if (one instanceof CellError) throw one;
    return one;
  };

  function read(range: Range): Value[] {
    const used = from.used();
    const out: Value[] = [];
    for (let row = range.top; row <= Math.min(range.bottom, used?.bottom ?? 0); row++)
      for (let col = range.left; col <= Math.min(range.right, used?.right ?? 0); col++)
        out.push(from.value(row, col));
    return out.length ? out : [null];
  }

  function atom(): Value | Value[] {
    const t: Token | undefined = tokens[at++];
    if (!t) return fail('#ERROR!');
    if (t.kind === 'number') return Number(t.text);
    if (t.kind === 'string') return t.text.slice(1, -1).replace(/""/g, '"');
    if (t.kind === 'error') return fail(t.text);
    if (t.kind === 'ref') {
      if (t.sheet && t.sheet.toLowerCase() !== from.sheet.toLowerCase()) return fail('#REF!');
      return read(t.range!);
    }
    if (t.kind === 'name') {
      if (/^(true|false)$/i.test(t.text)) return t.text.toLowerCase() === 'true';
      return read(from.name(t.text) ?? fail('#NAME?'));
    }
    if (t.kind === 'func') return call(t.text.toUpperCase());
    if (t.text === '(') {
      const v = compare();
      return take(')') ? v : fail('#ERROR!');
    }
    if (t.text === '-') return -number(power());
    if (t.text === '+') return number(power());
    return fail('#ERROR!');
  }

  function call(name: string): Value {
    const args: (Value | Value[])[] = [];
    at++;
    if (!take(')'))
      do args.push(compare());
      while (take(',') || (!take(')') && fail('#ERROR!')));
    const numbers = () => {
      const all = args.flatMap((a) => (Array.isArray(a) ? a : [a]));
      const bad = all.find((v) => v instanceof CellError);
      if (bad) throw bad;
      return all.filter((v): v is number => typeof v === 'number');
    };
    switch (name) {
      case 'SUM':
        return numbers().reduce((a, b) => a + b, 0);
      case 'AVERAGE': {
        const n = numbers();
        return n.length ? n.reduce((a, b) => a + b, 0) / n.length : fail('#DIV/0!');
      }
      case 'MIN':
        return numbers().reduce((a, b) => Math.min(a, b), Infinity);
      case 'MAX':
        return numbers().reduce((a, b) => Math.max(a, b), -Infinity);
      case 'COUNT':
        return numbers().length;
      case 'ABS':
        return Math.abs(number(args[0] ?? 0));
      case 'ROUND': {
        const by = 10 ** number(args[1] ?? 0);
        return Math.round(number(args[0] ?? 0) * by) / by;
      }
      case 'IF':
        return scalar((scalar(args[0] ?? null) ? args[1] : (args[2] ?? false)) ?? 0);
      default:
        return fail('#NAME?');
    }
  }

  function power(): Value | Value[] {
    let v = atom();
    while (take('^')) v = number(v) ** number(atom());
    while (take('%')) v = number(v) / 100;
    return v;
  }
  function times(): Value | Value[] {
    let v = power();
    for (;;) {
      if (take('*')) v = number(v) * number(power());
      else if (take('/')) {
        const by = number(power());
        v = by ? number(v) / by : fail('#DIV/0!');
      } else return v;
    }
  }
  function plus(): Value | Value[] {
    let v = times();
    for (;;) {
      if (take('+')) v = number(v) + number(times());
      else if (take('-')) v = number(v) - number(times());
      else return v;
    }
  }
  function join(): Value | Value[] {
    let v = plus();
    while (take('&')) v = String(scalar(v) ?? '') + String(scalar(plus()) ?? '');
    return v;
  }
  function compare(): Value | Value[] {
    let v = join();
    for (;;) {
      let op = peek();
      if (op !== '=' && op !== '<' && op !== '>') return v;
      at++;
      if (op === '<' && take('>')) op = '<>';
      else if (op !== '=' && take('=')) op += '=';
      const [a, b] = [scalar(v) ?? 0, scalar(join()) ?? 0];
      v = op === '=' ? a === b : op === '<>' ? a !== b : op === '<' ? a < b : op === '>' ? a > b : op === '<=' ? a <= b : a >= b; // prettier-ignore
    }
  }

  try {
    const v = scalar(compare());
    return at < tokens.length ? new CellError('#ERROR!') : (v ?? 0);
  } catch (e) {
    if (e instanceof CellError) return e;
    throw e;
  }
}
