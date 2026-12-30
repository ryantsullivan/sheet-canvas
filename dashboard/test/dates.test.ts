import { describe, expect, it } from 'vitest';
import { periodText, presets, today } from '../src/dates';

describe('periods', () => {
  it('offers those that have days in the data', () => {
    const offered = presets(['2026-01-01', '2026-12-01'], '2027-02-14');
    expect(offered.map((p) => p.name)).toEqual(['All dates', 'Last quarter', 'Last year']);
    expect(offered[0]).toEqual({ name: 'All dates', from: '', to: '' });
    expect(presets(undefined, '2027-02-14').map((p) => p.name)).toEqual(['All dates']);
    expect(offered[1]).toEqual({ name: 'Last quarter', from: '2026-10-01', to: '2026-12-31' });
  });

  it('knows how long months and quarters are', () => {
    const named = Object.fromEntries(
      presets(['2020-01-01', '2030-01-01'], '2028-03-01').map((p) => [p.name, `${p.from} ${p.to}`]),
    );
    expect(named['Last month']).toBe('2028-02-01 2028-02-29');
    expect(named['This quarter']).toBe('2028-01-01 2028-03-31');
    expect(named['Last 7 days']).toBe('2028-02-24 2028-03-01');
  });

  it('writes a period, open or not', () => {
    expect(periodText('', '')).toBe('All dates');
    expect(periodText('2027-01-01', '')).toContain('2027');
    expect(periodText('2027-01-01', '2027-01-31')).toContain('31');
    expect(today(new Date(2027, 0, 5, 23))).toBe('2027-01-05');
  });
});
