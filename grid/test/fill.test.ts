import { describe, expect, it } from 'vitest';
import { MockSheet } from '../mock';
import { carryOn, fillCells, fillTarget } from '../src/fill';

const next = (source: string[], many: number, mode?: 'copy') => {
  const at = carryOn(source, mode);
  return Array.from({ length: many }, (_, i) => at(source.length + i));
};

describe('carrying on a series', () => {
  it.each([
    [['5'], ['5', '5']],
    [
      ['1', '2'],
      ['3', '4'],
    ],
    [
      ['0.1', '0.2'],
      ['0.3', '0.4'],
    ],
    [
      ['10', '7'],
      ['4', '1', '-2'],
    ],
    [
      ['1', '2', '4'],
      ['5.3333333333333', '6.8333333333333'],
    ],
    [
      ['5%', '10%'],
      ['15%', '20%'],
    ],
    [['5%'], ['5%', '5%']],
    [
      ['0.1%', '0.2%'],
      ['0.3%', '0.4%'],
    ],
    [['9:15'], ['10:15', '11:15']],
    [
      ['9:00', '9:30'],
      ['10:00', '10:30'],
    ],
    [
      ['10:30 AM', '11:30 AM'],
      ['12:30 PM', '1:30 PM'],
    ],
    [['11:45:30 PM'], ['12:45:30 AM']],
    [
      ['22:00', '23:00'],
      ['24:00', '25:00'],
    ],
    [['Jan'], ['Feb', 'Mar']],
    [['NOV'], ['DEC', 'JAN']],
    [
      ['Monday', 'Wednesday'],
      ['Friday', 'Sunday', 'Tuesday'],
    ],
    [['Q3'], ['Q4', 'Q1']],
    [['FY2027'], ['FY2028', 'FY2029']],
    [['Item 09'], ['Item 10', 'Item 11']],
    [
      ['a', 'b'],
      ['a', 'b', 'a'],
    ],
    [['2027-02-27'], ['2027-02-28', '2027-03-01']],
    [['2027-01-04', '2027-01-11'], ['2027-01-18']],
    [
      ['2027-01-15', '2027-02-15'],
      ['2027-03-15', '2027-04-15'],
    ],
    [
      ['2027-01-31', '2027-02-28'],
      ['2027-03-31', '2027-04-30'],
    ],
    [
      ['1', '2', 'x'],
      ['3', '4', 'x', '5'],
    ],
  ])('%j goes on as %j', (source, expected) =>
    expect(next(source, expected.length)).toEqual(expected),
  );

  it('goes backwards too, and copies when asked', () => {
    const at = carryOn(['3', '5']);
    expect([at(-1), at(-2)]).toEqual(['1', '-1']);
    expect(next(['1', '2'], 3, 'copy')).toEqual(['1', '2', '1']);
  });
});

describe('filling cells', () => {
  const sheet = new MockSheet({ cells: { A1: '1', B1: '=A1*2', A2: '2', B2: '=A2*3' } });
  it('fills down, moving references by whole laps of the source', () => {
    const cells = fillCells(
      sheet,
      { top: 1, left: 1, bottom: 2, right: 2 },
      { top: 1, left: 1, bottom: 4, right: 2 },
    );
    expect(cells).toEqual([
      { row: 3, col: 1, input: '3' },
      { row: 4, col: 1, input: '4' },
      { row: 3, col: 2, input: '=A3*2' },
      { row: 4, col: 2, input: '=A4*3' },
    ]);
  });
  it('fills across', () => {
    const cells = fillCells(
      sheet,
      { top: 1, left: 2, bottom: 1, right: 2 },
      { top: 1, left: 2, bottom: 1, right: 4 },
    );
    expect(cells.map((c) => c.input)).toEqual(['=B1*2', '=C1*2']);
  });
});

it('reaches along the axis the drag went further on, and shrinks inside the source', () => {
  const source = { top: 2, left: 2, bottom: 4, right: 3 };
  expect(fillTarget(source, 9, 4)).toEqual({ ...source, bottom: 9 });
  expect(fillTarget(source, 5, 9)).toEqual({ ...source, right: 9 });
  expect(fillTarget(source, 1, 2)).toEqual({ ...source, top: 1 });
  expect(fillTarget(source, 3, 3)).toEqual({ ...source, bottom: 3 });
});
