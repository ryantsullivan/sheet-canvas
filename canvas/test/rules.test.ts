import { expect, test } from 'vitest';
import { parseRange, type Rule } from '@sheet-canvas/grid';
import {
  FRESH,
  KINDS,
  carried,
  carriedOver,
  describe,
  placeOf,
  problemOf,
  read,
  rebased,
  shifted,
  write,
} from '../src/rules';

const range = parseRange('B2:D9')!;

test('every kind is read back from the rule that it makes', () => {
  for (const [kind] of KINDS.flatMap(([, kinds]) => kinds)) {
    const a = { top: '5', bottom: '5', formula: '=B2>$D$1', contains: 'say "hi", (now)' }[kind as string] ?? '=E1'; // prettier-ignore
    const choice = { ...FRESH, kind, a, b: '=E2' };
    expect(problemOf(choice)).toEqual({});
    const again = read(write(choice, range), range);
    expect(again.kind).toBe(kind);
    expect(write(again, range)).toEqual(write(choice, range));
    expect(describe(again)).toBe(describe(choice));
  }
});

test('some kinds are formulas for the first cell', () => {
  const formula = (kind: 'duplicate' | 'top' | 'contains', a = '') =>
    (write({ ...FRESH, kind, a }, range) as Extract<Rule, { rule: 'formula' }>).formula;
  expect(formula('duplicate')).toBe('=AND(B2<>"",COUNTIF($B$2:$D$9,B2)>1)');
  expect(formula('top', '3')).toBe('=AND(ISNUMBER(B2),B2>=LARGE($B$2:$D$9,MIN(3,COUNT($B$2:$D$9))))');
  expect(formula('contains', ' a"b')).toBe('=ISNUMBER(SEARCH(" a""b",B2))');
  // One that looks alike but counts other cells is a formula of the person's own.
  const other: Rule = { rule: 'formula', formula: formula('duplicate'), style: {} };
  expect(read(other, parseRange('B3:D9')!).kind).toBe('formula');
}); // prettier-ignore

test('says what is missing', () => {
  expect(problemOf(FRESH)).toEqual({ a: 'Type a value.' });
  expect(problemOf({ ...FRESH, kind: 'top', a: '2.5' }).a).toContain('whole number');
  expect(problemOf({ ...FRESH, a: '1', style: {} }).style).toBeTruthy();
  expect(problemOf({ ...FRESH, kind: 'dataBar', style: {} })).toEqual({});
});

test('what was typed goes along to a kind that can use it', () => {
  expect(carried({ ...FRESH, a: '7' }, 'between')).toBe('7');
  expect(carried({ ...FRESH, a: '7' }, 'top')).toBe('10');
  expect(carried({ ...FRESH, a: '=A1' }, 'formula')).toBe('');
  // Past a kind that has nothing to type.
  expect(carried({ ...FRESH, kind: 'colorScale', a: '7' }, 'greater')).toBe('7');
  expect(carried({ ...FRESH, kind: 'colorScale', a: '7' }, 'formula')).toBe('');
  expect(carried({ ...FRESH, kind: 'colorScale' }, 'top')).toBe('10');
});

test('a rule is found again after others came, went or changed', () => {
  const list = (names: string) => [...names].map((name, at) => ({ at, name }));
  const place = (open: string, before: string, after: string) => {
    const was = list(before).find((rule) => rule.name === open)!;
    return placeOf(was, list(before), list(after))?.at ?? null;
  };
  expect(place('b', 'abc', 'bc')).toBe(0);
  expect(place('b', 'abc', 'axc')).toBe(1);
  expect(place('b', 'abc', 'zaxc')).toBe(2);
  // All of them changed, as when rows go in above.
  expect(place('b', 'abc', 'xyz')).toBe(1);
  expect(place('b', 'abc', 'ac')).toBeNull();
  // It went, and another one came.
  expect(place('b', 'ab', 'xa')).toBeNull();
  expect(placeOf(list('aba')[2]!, list('aba'), list('aa'))?.at).toBe(1);
});

test('formulas go along with the cells that they are for', () => {
  const at = (name: string) => parseRange(name)!;
  const rule = (formula: string): Rule => ({ rule: 'formula', formula, style: {} });
  const choice = (a: string) => ({ ...read(rule('=B2>$D$1'), at('B2:B9')), a });
  const was = { range: at('B2:B9'), rule: rule('=B2>$D$1') };
  expect(shifted(choice('B2>$D$1'), at('B2'), at('D4')).a).toBe('=D4>$D$1');
  expect(shifted({ ...FRESH, a: '=C2', b: 'C2' }, at('B2'), at('B3'))).toMatchObject({ a: '=C3', b: 'C2' }); // prettier-ignore
  // Left alone, it looks at the same places beside it. What was typed is for the new first cell.
  expect(rebased(choice('=B2>$D$1'), was, at('B4:B9')).a).toBe('=B4>$D$1');
  expect(rebased(choice('=B4>5'), was, at('B4:B9')).a).toBe('=B4>5');
  // A row went in above while a new formula was being typed.
  const now = { range: at('B3:B10'), rule: rule('=B3>$D$2') };
  expect(carriedOver(choice('=B2>5'), was, now, true).a).toBe('=B3>5');
  expect(carriedOver(choice('=B2>$D$1'), was, now, true).a).toBe('=B3>$D$2');
});

test('values are shown the way they are typed', () => {
  const shows = (value: string | number) =>
    read({ rule: 'cell', op: 'equal', value, style: {} }, range).a;
  expect(['=TRUE', '00123', 'true', '2027-01-01', 'Pier', '=A1', 7].map(shows)).toEqual(
    ['TRUE', "'00123", "'true", '2027-01-01', 'Pier', '=A1', '7'],
  ); // prettier-ignore
});
