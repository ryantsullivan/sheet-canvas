import { expect, test } from 'vitest';
import { parseRange, type Limit } from '@sheet-canvas/grid';
import {
  FRESH,
  KINDS,
  carriedOver,
  coloredChoices,
  problemOf,
  read,
  rebased,
  write,
} from '../src/limits';

const LIMITS: Limit[] = [
  { type: 'list', values: ['On time', 'Late'], message: 'Choose one.' },
  { type: 'list', source: 'Lists!A1:A9' },
  { type: 'integer', op: 'between', value: '1', to: '=D2' },
  { type: 'date', op: 'greater', value: '2027-01-31', allowBlank: false },
  { type: 'formula', formula: '=LEN(B2)=5' },
  { type: 'list', values: ['Open', 'Done'], colors: { Done: 'green' } },
  { type: 'checkbox' },
];

test('a limit is read back as the choice that makes it', () => {
  for (const limit of LIMITS) {
    expect(write(read(limit), limit)).toEqual(limit);
    expect(write(read(limit))).toEqual(limit);
    expect(problemOf(read(limit))).toEqual({});
  }
  const source = (source: string) => read({ type: 'list', source }).source;
  expect(source('Lists!$A$1:$A$9')).toBe('Lists!A1:A9');
  expect(source("'Cost $'!$A$1")).toBe("'Cost $'!A1");
  expect(source('$A2:$B2')).toBe('$A2:$B2');
});

test('what the person left alone goes back as it was written', () => {
  for (const limit of [
    { type: 'list', source: '$A2:$B2' },
    { type: 'list', source: 'Lists!$A$1' },
    { type: 'date', op: 'between', value: 46000, to: 46000.5 },
  ] as Limit[])
    expect(write({ ...read(limit), message: 'Hm.' }, limit)).toEqual({ ...limit, message: 'Hm.' });
  expect(read({ type: 'date', op: 'less', value: 46000 }).a).toBe('2025-12-09');
  const list: Limit = { type: 'list', source: 'Lists!$A$1' };
  expect(write({ ...read(list), kind: 'values', values: 'a' }, list)).toEqual({
    type: 'list',
    values: ['a'],
  });
});

test('every kind says what is missing', () => {
  for (const [kind] of KINDS.filter(([kind]) => kind !== 'checkbox'))
    expect(problemOf({ ...FRESH, kind })).not.toEqual({});
  expect(problemOf({ ...FRESH, kind: 'date', op: 'less', a: '1/2/2027' })).toEqual({});
  expect(write({ ...FRESH, values: ' Yes, No' })).toMatchObject({ values: ['Yes', 'No'] });
  expect(write({ ...FRESH, values: 'Yes\n\n Not yet, later ' })).toMatchObject({
    values: ['Yes', 'Not yet, later'],
  });
  const one: Limit = { type: 'list', values: ['Not yet, later'] };
  expect(write(read(one), one)).toEqual(one);
  expect(write({ ...FRESH, kind: 'formula', formula: 'B2>1' })).toMatchObject({ formula: '=B2>1' });
});

test('what the person changed stays when the limit changes under them', () => {
  const [, , was] = LIMITS as [Limit, Limit, Limit];
  const mine = { ...read(was), a: '5' };
  const now: Limit = { type: 'integer', op: 'between', value: 2, to: '=D3', message: 'Hm.' };
  expect(carriedOver(mine, was, now)).toMatchObject({ a: '5', b: '=D3', message: 'Hm.' });
});

test('a limit for other cells looks beside them', () => {
  const [from, to] = [parseRange('B2:B9')!, parseRange('C4')!];
  expect(rebased(LIMITS[2]!, from, to)).toMatchObject({ value: '1', to: '=E4' });
  expect(rebased({ type: 'list', source: '$A2:$B2' }, from, to)).toMatchObject({
    source: '$A4:$B4',
  });
  expect(rebased(LIMITS[4]!, from, to)).toMatchObject({ formula: '=LEN(C4)=5' });
});

test('choices get colors of their own, and keep those that they have', () => {
  const choice = { ...FRESH, values: 'Open\nDone\nLate', colors: {} };
  expect(coloredChoices(choice)).toEqual([
    ['Open', 'gray'],
    ['Done', 'blue'],
    ['Late', 'green'],
  ]);
  const own = { ...choice, colors: { Open: 'none', Done: 'gray' } as const };
  expect(coloredChoices(own).map(([, hue]) => hue)).toEqual(['none', 'gray', 'blue']);
  expect(write(own)).toEqual({
    type: 'list',
    values: ['Open', 'Done', 'Late'],
    colors: { Done: 'gray', Late: 'blue' },
  });
  expect(write({ ...own, colors: null })).not.toHaveProperty('colors');
  // Colors of choices that cells hold are not lost when something else changes.
  const held: Limit = { type: 'list', source: 'A1:A3', colors: { Done: 'green' } };
  expect(write({ ...read(held), message: 'Hm.' }, held)).toMatchObject({ colors: held.colors });
});
