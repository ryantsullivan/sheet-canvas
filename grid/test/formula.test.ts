import { describe, expect, it } from 'vitest';
import {
  cycleAbsolute,
  fromR1C1,
  rangesRead,
  refColors,
  sheetPrefix,
  shiftFormula,
  turnFormula,
  takesReference,
  tokenize,
} from '../src/formula';

const refs = (f: string) =>
  tokenize(f)
    .filter((t) => t.kind === 'ref')
    .map((t) => t.text);

describe('finding references', () => {
  it.each([
    ['=A1+$B$2*C$3', ['A1', '$B$2', 'C$3']],
    ['=SUM(B2:D9,F:F,3:4)', ['B2:D9', 'F:F', '3:4']],
    ["='Year one'!A1+Inputs!B2:B4", ["'Year one'!A1", 'Inputs!B2:B4']],
    ['="A1"&B1', ['B1']],
    ['=LOG10(A1)+ATAN2(1,2)', ['A1']],
    ['=Q1_sales+TAX2027.rate', []],
    ['=Revenue[Q1]+Revenue[[#Totals],[Q2]]', []],
    ['=XFE1+A1048577', []],
    ['=#REF!+A1', ['A1']],
    ['=Año1*2+Größe1+Größe!B2', ['Größe!B2']],
    ['=[@Q1]*2+[@[Q2]]', []],
  ])('%s', (formula, expected) => expect(refs(formula)).toEqual(expected));

  it('puts the text back together', () => {
    const f = '= SUM( A1:B2 ) & "x ""y""" / Tbl[Col 1]-1.5e3';
    expect(tokenize(f).map((t) => t.text).join('')).toBe(f); // prettier-ignore
  });
});

describe('copying a formula', () => {
  it.each([
    ['=A1+$B$2+C$3+$D4', 1, 2, '=C2+$B$2+E$3+$D5'],
    ['=SUM(A:A)+SUM(2:2)', 1, 1, '=SUM(B:B)+SUM(3:3)'],
    ['=SUM($A:$A)+SUM($2:$2)', 1, 1, '=SUM($A:$A)+SUM($2:$2)'],
    ['=Inputs!A1&"A1"', 1, 0, '=Inputs!A2&"A1"'],
    ['=A1*2', -1, 0, '=#REF!*2'],
    ['A1', 1, 1, 'A1'],
  ])('%s moved by %i, %i', (f, rows, cols, expected) =>
    expect(shiftFormula(f, rows, cols)).toBe(expected),
  );
});

describe('F4', () => {
  it('goes round the four forms and keeps the caret at the reference', () => {
    let at = { text: '=A1*2', caret: 3 };
    const seen = [];
    for (let i = 0; i < 4; i++) {
      at = cycleAbsolute(at.text, at.caret)!;
      seen.push(at.text);
    }
    expect(seen).toEqual(['=$A$1*2', '=A$1*2', '=$A1*2', '=A1*2']);
    expect(at.caret).toBe(3);
  });
  it('changes both ends of a range, and whole columns', () => {
    expect(cycleAbsolute('=SUM(A1:B2)', 7)?.text).toBe('=SUM($A$1:$B$2)');
    expect(cycleAbsolute('=SUM(A:B)', 6)?.text).toBe('=SUM($A:$B)');
    expect(cycleAbsolute('=1+2', 2)).toBeNull();
  });
});

describe('pointing', () => {
  it.each([
    ['=', true],
    ['=A1+', true],
    ['=SUM(', true],
    ['=SUM(A1, ', true],
    ['=A1', false],
    ['=(A1)', false],
    ['=50%', false],
    ['="a+', false],
    ['total', false],
    ['', false],
  ])('%s takes a reference: %s', (text, expected) =>
    expect(takesReference(text, text.length)).toBe(expected),
  );
});

describe('colours', () => {
  it('gives the same cells one colour, however they are written', () => {
    expect([...refColors('=B4+$B$4+Inputs!B4+C4').values()]).toEqual([0, 0, 1, 2]);
  });
  it('lists the ranges on this sheet, with names', () => {
    const price = { top: 6, left: 2, bottom: 6, right: 2 };
    const read = rangesRead('=A1*Price+Other!C3+Plan!D4', 'Plan', (n) => n === 'Price' ? price : null); // prettier-ignore
    expect(read.map((r) => r.range)).toEqual([
      { top: 1, left: 1, bottom: 1, right: 1 },
      price,
      { top: 4, left: 4, bottom: 4, right: 4 },
    ]);
  });
});

it('reads relative row and column notation', () => {
  expect(fromR1C1('=R[-1]C*RC[-1]+R1C1+SUM(R2C:R[0]C)', 5, 3)).toBe('=C4*B5+$A$1+SUM(C$2:C5)');
  expect(fromR1C1('="RC"&R[-9]C', 5, 3)).toBe('="RC"&#REF!');
  expect(fromR1C1('=SUM(C[-1]:C[-1])+SUM(C)+SUM(R[1]:R2)+SUM(R[1]C:C)', 5, 3)).toBe(
    '=SUM(B:B)+SUM(C:C)+SUM(6:$2)+SUM(C6:C1048576)',
  );
  expect(fromR1C1('=SUM(Table1[C])+[@R]+RC[-1]', 5, 4)).toBe('=SUM(Table1[C])+[@R]+C5');
  expect(fromR1C1('=Rate*COUNT(RC1)+Tax!R1C2', 5, 3)).toBe('=Rate*COUNT($A5)+Tax!$B$1');
});

it('puts quotes around a sheet’s name where Excel needs them', () => {
  expect(['Plan', 'Größe', 'FY.2027'].map(sheetPrefix)).toEqual(['Plan!', 'Größe!', 'FY.2027!']);
  for (const name of ['Unit costs', 'Q1', '2027', 'R1C1', 'R', 'TRUE', 'a-b'])
    expect(sheetPrefix(name)).toBe(`'${name}'!`);
  expect(sheetPrefix("Kai's plan")).toBe("'Kai''s plan'!");
  expect(tokenize(`=${sheetPrefix("Kai's plan")}B2`)[1]).toMatchObject({ sheet: "Kai's plan" });
});

it.each([
  ['=B2', '=C2'],
  ['=$B$2', '=$B$2'],
  ['=$B2', '=C$2'],
  ['=B$1', '=$A2'],
])('%s turned around from A1 to B1', (formula, turned) => {
  expect(turnFormula(formula, { row: 1, col: 1 }, { row: 1, col: 2 })).toBe(turned);
});
