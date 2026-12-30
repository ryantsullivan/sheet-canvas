import { describe, expect, it } from 'vitest';
import type { BookName } from '../src/workbook';
import { placeOf, readLink, viewed } from '../src/links';

const sheets = [
  { id: 'plan', name: 'Plan' },
  { id: 'q1', name: "Q1's plan" },
];

describe('links', () => {
  it('finds the cells that an address names', () => {
    const range = { top: 7, left: 2, bottom: 8, right: 3 };
    expect(placeOf('Plan!B7:C8', sheets)).toEqual({ sheet: 'plan', range });
    expect(placeOf("'Q1''s plan'!B7:C8", sheets)).toEqual({ sheet: 'q1', range });
    expect(placeOf('Gone!B7', sheets)).toBeNull();
    expect(placeOf('B7', sheets)).toBeNull();
  });

  it('finds what another file shows of the workbook', () => {
    const at = { top: 3, left: 2, bottom: 3, right: 2 };
    const sheetOf = (id: string) => ({
      floats: () => (id === 'q1' ? [{ id: 'costs', cell: { row: 3, col: 2 } } as never] : []),
      resolveName: (name: string) => (id === 'q1' && name === 'Rent' ? at : null),
    });
    const lead = (view: string) => viewed(view, sheets, sheetOf);
    expect(lead('chart:costs')).toEqual({ sheet: 'q1', range: at });
    expect(lead('Rent')).toEqual({ sheet: 'q1', range: at });
    expect(lead("'Q1''s plan'!Rent")).toEqual({ sheet: 'q1', range: at });
    expect(lead('tile:plan/revenue')).toEqual({ sheet: 'plan', tile: 'revenue' });
    expect(lead("'Q1''s plan'")).toEqual({ sheet: 'q1' });
    expect(lead('Plan!B3')).toEqual({ sheet: 'plan', range: at });
    for (const gone of ['chart:gone', 'tile:gone/a', 'Gone', 'Plan!Gone'])
      expect(lead(gone)).toBeNull();
  });

  it('takes the name of the whole workbook before one of a sheet', () => {
    const name = (refersTo: string, scope: string | null) =>
      ({ name: 'Rent', refersTo, scope, sheet: null, only: null, note: null }) as BookName;
    const names = [name('Plan!$C$3', 'plan'), name("'Q1''s plan'!$B$7", null)];
    const one = (row: number, col: number) => ({ top: row, left: col, bottom: row, right: col });
    const lead = (view: string) => viewed(view, sheets, () => ({}), names);
    expect(lead('rent')).toEqual({ sheet: 'q1', range: one(7, 2) });
    expect(lead('Plan!Rent')).toEqual({ sheet: 'plan', range: one(3, 3) });
    // A sheet's own name can stand for cells of another.
    names[0] = name("'Q1''s plan'!$B$2", 'plan');
    expect(lead('Plan!Rent')).toEqual({ sheet: 'q1', range: one(2, 2) });
  });

  it('reads a tile only with its sheet', () => {
    expect(readLink('#sheet=plan&tile=revenue')).toEqual({ sheet: 'plan', tile: 'revenue' });
    expect(readLink('#tile=revenue')).toBeNull();
    expect(readLink('')).toBeNull();
  });
});
