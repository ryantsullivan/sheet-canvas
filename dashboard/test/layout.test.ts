import { describe, expect, it } from 'vitest';
import { columnsFor, spans, unitsFor } from '../src/layout';

const kpi = { type: 'kpi' as const, width: 3 };
const chart = { type: 'chart' as const, width: 6 };
const kpis = (n: number) => Array<typeof kpi>(n).fill(kpi);

describe('the layout', () => {
  it('keeps the author’s widths when there is room', () => {
    expect(spans([kpi, chart, { type: 'note', width: 12 }], 12)).toEqual([3, 6, 12]);
  });

  it('shares rows evenly on a tablet', () => {
    expect(spans([...kpis(4), chart, chart], 6)).toEqual([3, 3, 3, 3, 6, 6]);
    expect(spans(kpis(3), 6)).toEqual([2, 2, 2]);
    expect(spans(kpis(5), 6)).toEqual([2, 2, 2, 3, 3]);
    expect(spans([chart, kpi, chart], 6)).toEqual([6, 6, 6]);
  });

  it('puts two numbers side by side on a phone, and everything else alone', () => {
    expect(spans([...kpis(3), { type: 'chart', width: 4 }], 2)).toEqual([1, 1, 2, 2]);
  });

  it('knows its sizes', () => {
    expect([1200, 700, 390].map(columnsFor)).toEqual([12, 6, 2]);
    expect(unitsFor(2)).toBe(20);
  });
});
