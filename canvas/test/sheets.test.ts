import { describe, expect, it } from 'vitest';
import { copyName, freeId, freeName, nameProblem, nearest } from '../src/sheets';

const sheets = (...ids: string[]) =>
  ids.map((id) => ({ id: id.replace('-', ''), name: id, hidden: id.startsWith('-') }));

describe('a sheet’s name', () => {
  it('follows Excel’s rules', () => {
    expect(nameProblem('Unit costs', ['Plan'])).toBeNull();
    expect(nameProblem("The bay's plan", [])).toBeNull();
    expect(nameProblem('x'.repeat(31), [])).toBeNull();
    for (const bad of ['', '  ', 'a/b', 'a[1]', 'x'.repeat(32), "'plan", 'PLAN', 'a\tb'])
      expect(nameProblem(bad, ['Plan'])).toMatch(/\.$/);
  });
  it('is free when the page picks it', () => {
    expect(freeName(sheets('Plan', 'Sheet 3'))).toBe('Sheet 4');
    expect(freeName(sheets('Sheet1', 'Sheet2'))).toBe('Sheet3');
    expect(copyName('Plan', sheets('Plan'))).toBe('Plan (2)');
    expect(copyName('Plan (2)', sheets('Plan', 'plan (2)'))).toBe('Plan (3)');
    expect(copyName('x'.repeat(31), [])).toBe(`${'x'.repeat(27)} (2)`);
    expect(freeId(sheets('a'))).toMatch(/^sheet-[a-z0-9]{1,6}$/);
  });
});

describe('the sheet that shows', () => {
  it('is the open one, or the first that is not hidden', () => {
    expect(nearest(sheets('a', 'b'), 'b')?.id).toBe('b');
    expect(nearest(sheets('-a', 'b'), null)?.id).toBe('b');
    expect(nearest([], null)).toBeUndefined();
  });
  it('is the next one when the open one goes, or the one before it', () => {
    const before = sheets('a', 'b', 'c');
    expect(nearest(sheets('a', 'c'), 'b', before)?.id).toBe('c');
    expect(nearest(sheets('a', 'b'), 'c', before)?.id).toBe('b');
    expect(nearest(sheets('a', '-b', 'c'), 'b', before)?.id).toBe('c');
  });
});
