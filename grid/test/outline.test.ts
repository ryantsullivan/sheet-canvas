import { describe, expect, it } from 'vitest';
import { Axis } from '../src/axis';
import type { OutlineRun } from '../src/model';
import { between, fold, foldTo, groupsOf, regroup } from '../src/outline';
import { Viewport } from '../src/viewport';

const run = (from: number, to: number, level: number, closed = false): OutlineRun => ({ from, to, level, closed }); // prettier-ignore
const shown = (runs: OutlineRun[]) =>
  groupsOf(runs).map((g) => `${g.level}:${g.from}-${g.to}${g.closed ? ' closed' : ''}`);

describe('outline', () => {
  it('gives a click on two buttons in one place to the one on top', () => {
    // Row 5 is hidden by hand, so both groups have their button at row 9.
    const rows = new Axis({ count: 100, size: 24, exceptions: new Map([[5, 0]]), outline: [run(2, 4, 1, true), run(6, 8, 1, true)] }); // prettier-ignore
    const cols = new Axis({ count: 26, size: 96, exceptions: new Map() });
    const view = new Viewport(rows, cols, { rows: 0, cols: 0 }, 640, 424, 0, 0);
    expect(view.hit(9, 24 + 24 + 12)).toMatchObject({ zone: 'outline', group: { from: 6, to: 8 } });
    expect(view.hit(9, 12)).toMatchObject({ zone: 'outline', axis: 'row', level: 1 });
    expect(view.hit(view.headerWidth - 5, 40)).toMatchObject({ zone: 'row' });
  });

  it('nests groups one level at a time, and leaves out what a closed one holds', () => {
    expect(shown([run(2, 3, 1), run(4, 6, 2, true), run(7, 7, 1)])).toEqual(['1:2-7', '2:4-6 closed']); // prettier-ignore
    expect(shown([run(2, 3, 1, true), run(4, 6, 2), run(7, 7, 1)])).toEqual(['1:2-7 closed']);
    expect(shown([run(1, 2, 1), run(4, 5, 1)])).toEqual(['1:1-2', '1:4-5']);
    // With no line of its own, the outer group is the inner one again.
    expect(shown([run(4, 6, 2)])).toEqual(['1:4-6', '2:4-6']);
    expect(shown([run(4, 6, 2, true)])).toEqual(['1:4-6 closed']);
  });

  it('puts lines further in and out, up to seven levels', () => {
    expect(regroup([], [{ from: 2, to: 5 }], 1)).toEqual([run(2, 5, 1)]);
    expect(regroup([run(2, 5, 1)], [{ from: 3, to: 7 }], 1)).toEqual([run(3, 5, 2), run(6, 7, 1)]);
    expect(regroup([run(2, 5, 1)], [{ from: 4, to: 8 }], -1)).toEqual([run(4, 5, 0)]);
    expect(regroup([run(2, 5, 7)], [{ from: 2, to: 5 }], 1)).toEqual([]);
  });

  it('never closes what showed when levels change', () => {
    const inner = [run(2, 3, 1), run(4, 6, 2, true), run(7, 7, 1)];
    // Its lines join the open group around them, which stays open.
    expect(regroup(inner, [{ from: 4, to: 6 }], -1)).toEqual([run(4, 6, 1)]);
    // With all of the outer group taken away, the inner one is still closed.
    expect(regroup(inner, [{ from: 2, to: 7 }], -1)).toEqual([run(2, 3, 0), run(4, 6, 1, true), run(7, 7, 0)]); // prettier-ignore
    // Grouped again, a closed group is inside the new one.
    expect(regroup([run(4, 6, 1, true)], [{ from: 2, to: 7 }], 1)).toEqual([run(2, 3, 1), run(4, 6, 2, true), run(7, 7, 1)]); // prettier-ignore
    // Lines beside a closed group become one with it, and all of it shows.
    expect(regroup([run(2, 4, 1, true)], [{ from: 5, to: 6 }], 1)).toEqual([run(2, 4, 1), run(5, 6, 1)]); // prettier-ignore
  });

  it('closes a group and keeps the ones in it', () => {
    const runs = [run(2, 3, 1), run(4, 6, 2, true), run(7, 7, 1)];
    expect(fold(runs, { from: 2, to: 7 }, true)).toEqual([run(2, 3, 1, true), run(7, 7, 1, true)]);
    expect(fold(runs, { from: 4, to: 6 }, false)).toEqual([run(4, 6, 2)]);
    expect(foldTo(runs, 1)).toEqual([run(2, 3, 1, true), run(7, 7, 1, true)]);
    expect(foldTo(runs, 3)).toEqual([run(4, 6, 2)]);
  });

  it('takes new lines into the groups that go on around them', () => {
    const runs = [run(2, 3, 1), run(4, 6, 2)];
    expect(between(runs, 4, 2)).toEqual([{ from: 4, to: 5, level: 1 }]);
    expect(between(runs, 5, 1)).toEqual([]);
    expect(between(runs, 7, 1)).toEqual([]);
  });

  it('gives lines in a closed group no room, and their size back after', () => {
    const sizes = { count: 100, size: 24, exceptions: new Map([[3, 40]]) };
    const closed = new Axis({ ...sizes, outline: [run(2, 4, 1, true)] });
    expect([closed.sizeOf(3), closed.start(5), closed.total]).toEqual([0, 24, 97 * 24]);
    expect(closed.isClosed(3)).toBe(true);
    expect(closed.buttonOf(closed.groups[0]!)).toBe(5);
    expect(closed.depth).toBe(1);
    const open = new Axis({ ...sizes, outline: [run(2, 4, 1)] });
    expect([open.sizeOf(3), open.start(5)]).toEqual([40, 3 * 24 + 40]);
    // At the end of the sheet the button is before the group.
    const end = new Axis({ ...sizes, outline: [run(98, 100, 1, true)] });
    expect(end.buttonOf(end.groups[0]!)).toBe(97);
  });
});
