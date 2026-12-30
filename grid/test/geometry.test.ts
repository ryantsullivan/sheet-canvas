import { describe, expect, it } from 'vitest';
import { colName, colNumber, parseRange, rangeName } from '../src/address';
import { Axis } from '../src/axis';
import { Viewport } from '../src/viewport';

describe('addresses', () => {
  it('names columns both ways', () => {
    for (const [n, name] of [
      [1, 'A'],
      [26, 'Z'],
      [27, 'AA'],
      [702, 'ZZ'],
      [703, 'AAA'],
      [16384, 'XFD'],
    ] as const) {
      // prettier-ignore
      expect(colName(n)).toBe(name);
      expect(colNumber(name)).toBe(n);
    }
  });
  it.each(['B2', 'B2:D9', 'B:D', '2:9'])('reads and writes %s', (text) =>
    expect(rangeName(parseRange(text)!)).toBe(text),
  );
  it.each(['', 'B', '2', 'B2:D', 'XFE1', 'A0', 'A1048577', 'Price'])('refuses %j', (text) =>
    expect(parseRange(text)).toBeNull(),
  );
});

describe('axis', () => {
  const axis = new Axis({ count: 100_000, size: 24, exceptions: new Map([[3, 50], [5, 0], [6, 0]]) }); // prettier-ignore
  it('knows where each one starts, and which one is at a place', () => {
    expect([1, 3, 4, 5, 7].map((i) => axis.start(i))).toEqual([0, 48, 98, 122, 122]);
    expect([0, 47, 48, 97, 98, 122].map((v) => axis.indexAt(v))).toEqual([1, 2, 3, 3, 4, 7]);
    expect(axis.total).toBe(100_000 * 24 + 26 - 48);
    expect(axis.indexAt(1e9)).toBe(100_000);
  });
  it('steps over hidden ones and stops at the ends', () => {
    expect(axis.step(4, 1)).toBe(7);
    expect(axis.step(7, -1)).toBe(4);
    expect(axis.step(2, -9)).toBe(1);
    expect(axis.step(99_999, 9)).toBe(100_000);
  });
});

describe('viewport', () => {
  const rows = new Axis({ count: 1000, size: 20, exceptions: new Map() });
  const cols = new Axis({ count: 26, size: 100, exceptions: new Map() });
  const at = (x: number, y: number, frozen = { rows: 1, cols: 1 }) =>
    new Viewport(rows, cols, frozen, 640, 424, x, y);

  it('keeps frozen cells in place while the rest scrolls', () => {
    const v = at(250, 1000);
    expect(v.panes).toHaveLength(4);
    expect(v.cellRect({ row: 1, col: 1 })).toMatchObject({ x: v.headerWidth, y: 24 });
    expect(v.main.cells).toMatchObject({ top: 52, left: 4 });
    expect(v.hit(v.headerWidth + 5, 30).cell).toEqual({ row: 1, col: 1 });
    expect(v.hit(v.left + 1, v.top + 1).cell).toEqual({ row: 52, col: 4 });
  });
  it('finds the edge to resize, on either side of it', () => {
    const v = at(0, 0, { rows: 0, cols: 0 });
    expect(v.hit(v.headerWidth + 98, 5)).toMatchObject({ zone: 'col', resize: 1 });
    expect(v.hit(v.headerWidth + 102, 5)).toMatchObject({ zone: 'col', resize: 1 });
    expect(v.hit(v.headerWidth + 50, 5)).toMatchObject({ zone: 'col', resize: null });
    const few = new Axis({ count: 2, size: 100, exceptions: new Map() });
    const short = new Viewport(rows, few, { rows: 0, cols: 0 }, 640, 424, 0, 0);
    expect(short.hit(500, 5)).toMatchObject({ zone: 'col', resize: null });
  });
  it('scrolls only as far as it must', () => {
    const v = at(0, 0);
    expect(v.scrollFor({ row: 5, col: 2 })).toEqual({ x: 0, y: 0 });
    expect(v.scrollFor({ row: 100, col: 1 })).toEqual({ x: 0, y: 1600 });
    expect(at(0, 1600).scrollFor({ row: 50, col: 1 })).toEqual({ x: 0, y: 960 });
  });
});
