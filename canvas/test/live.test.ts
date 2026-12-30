import { describe, expect, it } from 'vitest';
import { LiveSheet, type Asked } from '../src/live/LiveSheet';
import { claudeIn, dayFirst } from '../src/live/LiveWorkbook';

const sizes = (bands: [number, number, number][]) => ({ count: 1_048_576, size: 24, bands });

describe('LiveSheet', () => {
  it('gives the same sizes until they change, and spreads out bands', () => {
    let bands: [number, number, number][] = [[3, 5, 0]];
    let asked = 0;
    const book = {
      ask: (op: string, _: object, otherwise: unknown) => {
        asked++;
        return op === 'sheet' ? { rows: sizes(bands), cols: sizes([]) } : otherwise;
      },
    } as unknown as Asked;
    const sheet = new LiveSheet('plan', book);
    const { exceptions } = sheet.rows();
    expect([...exceptions]).toEqual([[3, 0], [4, 0], [5, 0]]); // prettier-ignore
    sheet.changed();
    expect(sheet.rows().exceptions).toBe(exceptions);
    bands = [[3, 3, 40]];
    sheet.changed();
    expect([...sheet.rows().exceptions]).toEqual([[3, 40]]);
    // A block of cells is fetched once.
    const before = asked;
    for (let row = 1; row <= 64; row++) sheet.cell(row, 1);
    expect(asked).toBe(before + 1);
  });
});

it('reads AI’s place, and leaves out what does not read', () => {
  const range = { top: 1, left: 2, bottom: 3, right: 4 };
  expect(claudeIn([{ user: {} }, { claude: { status: 'Writing', sheet: 'a', range } }])).toEqual({
    status: 'Writing',
    sheet: 'a',
    range,
  });
  expect(claudeIn([{ claude: { status: 'Reading', range: { top: 1 } } }])).toEqual({
    status: 'Reading',
  });
  expect(claudeIn([{ user: {} }])).toBeNull();
});

it('knows where the day comes before the month', () => {
  expect([dayFirst('en-US'), dayFirst('en-GB')]).toEqual([false, true]);
});
