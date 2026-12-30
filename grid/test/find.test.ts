import { describe, expect, it } from 'vitest';
import { MockSheet } from '../mock';
import { cellName } from '../src/address';
import { GridController } from '../src/controller';
import { findCells, replaceIn, replaced, type FindQuery } from '../src/find';
import type { Cell, CellView, SheetSource } from '../src/model';

const query = (text: string, more: Partial<FindQuery> = {}): FindQuery => ({
  text,
  matchCase: false,
  whole: false,
  formulas: false,
  ...more,
});
const sheet = () =>
  new MockSheet({
    cells: {
      A1: 'Pier (north)',
      B1: 'pier',
      A3: { input: '1200', format: '#,##0' },
      C2: '=A3*2',
      C4: 'Pier pier',
    },
  });

describe('finding text', () => {
  const found = (text: string, more?: Partial<FindQuery>) =>
    findCells(sheet(), query(text, more)).map(cellName);
  it('goes row by row, in either case unless asked', () => {
    expect(found('PIER')).toEqual(['A1', 'B1', 'C4']);
    expect(found('pier', { matchCase: true })).toEqual(['B1', 'C4']);
    expect(found('pier', { whole: true })).toEqual(['B1']);
  });
  it('looks at what shows, or at what was typed', () => {
    expect(found('1,200')).toEqual(['A3']);
    expect(found('2400')).toEqual(['C2']);
    expect(found('A3', { formulas: true })).toEqual(['C2']);
  });
  it('takes signs as they are, and finds nothing for nothing', () => {
    expect(found('(north)')).toEqual(['A1']);
    expect(found('p.er')).toEqual([]);
    expect(found('')).toEqual([]);
  });
});

describe('replacing', () => {
  it('takes a day or a time as it shows, and leaves one that would be neither any more', () => {
    const shows = ['3/14/2026', '9:15', 'a-b', 'Mar 2026'];
    const days = new MockSheet({
      cells: { A1: '2026-03-14', A2: '0.385', A3: 'a-b', A4: '2026-03-01' },
    });
    const sheet: SheetSource = Object.assign(days, {
      cell: (row: number) => ({ text: shows[row - 1]! }) as CellView,
      moment: ({ row }: Cell) => (row === 3 ? null : { text: row === 4 ? null : shows[row - 1]! }),
      momentTyped: (_: Cell, text: string) =>
        /^(\d+\/\d+\/\d{4}|\d+:\d\d|\d{4}-\d\d-\d\d)$/.test(text) ? `read ${text}` : null,
    });
    const how = (text: string) => query(text, { formulas: true });
    const cells = [1, 2, 3, 4].map((row) => ({ row, col: 1 }));
    const all = (text: string, by: string) => {
      const { changes, kept } = replaced(sheet, cells, how(text), by);
      return [changes.map((c) => c.input), kept];
    };
    expect(findCells(sheet, how('3/14/2026'))).toEqual([cells[0]]);
    expect(findCells(sheet, how('2026-03-14'))).toEqual([cells[0]]);
    expect(findCells(sheet, how('-'))).toEqual([cells[2]]);
    expect(findCells(sheet, how('385'))).toEqual([]);
    expect(all('-', '')).toEqual([['ab'], 0]);
    expect(all('2026', '2027')).toEqual([['read 3/14/2027'], 1]);
    expect(all('2026-03-14', '2026-03-15')).toEqual([['read 2026-03-15'], 0]);
    expect(all('15', '45')).toEqual([['read 9:45'], 0]);
    expect(all('/', '')).toEqual([[], 1]);
    expect(all('0.385', '0.5')).toEqual([[], 0]);
    expect(all('3/14/2026', '')).toEqual([[''], 0]);
    expect(all('/', '/')).toEqual([[], 0]);
  });
  it('replaces every match, with the text as it is', () => {
    expect(replaceIn('Pier pier', query('pier'), '$& $1')).toBe('$& $1 $& $1');
    expect(replaceIn('Dock', query('pier'), 'x')).toBeNull();
  });
  it('leaves the mark before text where it is', () => {
    const held = new MockSheet({ cells: { A1: "'00123" } });
    expect(findCells(held, query('00123', { whole: true, formulas: true }))).toHaveLength(1);
    expect(findCells(held, query("'", { formulas: true }))).toEqual([]);
    expect(replaceIn("'00123", query('123'), '7')).toBe("'007");
    expect(replaceIn("'00123", query('00123'), '')).toBe('');
  });
  it('changes the cells in one step', () => {
    const grid = new GridController(sheet());
    const cells = findCells(grid.sheet, query('pier'));
    expect(grid.replace(cells, query('pier'), 'Quay')).toBe(3);
    expect(grid.sheet.input(4, 3)).toBe('Quay Quay');
    grid.undo();
    expect(grid.sheet.input(1, 2)).toBe('pier');
  });
  it('changes nothing while edits are refused', () => {
    const grid = new GridController(sheet(), true);
    expect(grid.replace(findCells(grid.sheet, query('pier')), query('pier'), 'x')).toBe(0);
  });
});
