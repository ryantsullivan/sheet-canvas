import { describe, expect, it } from 'vitest';
import { hitAt, suggestedAt } from '../src/review/overlays';
import type { Impact, Suggestion, Thread } from '../src/review/source';
import { ago, around, quiet, selectedPart } from '../src/review/words';

const range = (top: number, left: number, bottom = top, right = left) => ({ top, left, bottom, right }); // prettier-ignore
const suggestion = (ranges: ReturnType<typeof range>[], sheet = 'plan') =>
  ({ id: 's-1', changes: [{ key: 'a', place: '', sheet, ranges }] }) as unknown as Suggestion;

describe('the selected part of a suggestion', () => {
  const at = suggestion([range(2, 2, 5, 2)]);
  it('is only the cells of it that are selected', () => {
    expect(selectedPart(at, 'plan', [range(1, 1, 3, 3)])).toEqual([
      { id: 's-1', range: { sheet: 'plan', range: range(1, 1, 3, 3) } },
    ]);
  });
  it('is nothing for all of it, for none of it, for one cell and on another sheet', () => {
    expect(selectedPart(at, 'plan', [range(1, 1, 9, 9)])).toBeNull();
    expect(selectedPart(at, 'plan', [range(7, 1, 9, 9)])).toBeNull();
    expect(selectedPart(at, 'plan', [range(3, 2)])).toBeNull();
    expect(selectedPart(at, 'costs', [range(1, 1, 3, 3)])).toBeNull();
  });
  it('counts a cell once that is selected twice', () => {
    expect(selectedPart(at, 'plan', [range(2, 2, 4, 2), range(2, 1, 4, 2)])).toHaveLength(2);
    expect(selectedPart(at, 'plan', [range(2, 2, 4, 2), range(4, 1, 5, 2)])).toBeNull();
  });
  it('is nothing of a change that is taken as one', () => {
    const [change] = suggestion([range(2, 1, 5, 9)]).changes;
    const rows = { id: 's-1', changes: [{ ...change!, whole: true }] } as unknown as Suggestion;
    expect(selectedPart(rows, 'plan', [range(1, 1, 3, 3)])).toBeNull();
    const both = { ...rows, changes: [...rows.changes, ...at.changes] };
    expect(selectedPart(both, 'plan', [range(1, 1, 9, 9)])).toHaveLength(1);
  });
  it('can be cells that are picked one by one', () => {
    expect(selectedPart(at, 'plan', [range(3, 2), range(5, 2)])).toHaveLength(2);
  });
});

it('finds the smallest thing on a cell', () => {
  const thread = { id: 't-1', resolved: false, spots: [{ sheet: 'plan', range: range(3, 2) }] };
  const state = { suggestions: [suggestion([range(2, 2, 5, 2)])], threads: [thread as Thread] };
  expect(hitAt(state, 'plan', 3, 2)).toEqual({ kind: 'thread', id: 't-1' });
  expect(hitAt(state, 'plan', 4, 2)).toEqual({ kind: 'suggestion', id: 's-1' });
  expect(hitAt(state, 'plan', 4, 3)).toBeNull();
  // The card of the suggestion opens under the comment too.
  expect(suggestedAt(state, 'plan', 3, 2)).toBe(true);
  expect(suggestedAt(state, 'plan', 4, 3)).toBe(false);
});

it('says when something was', () => {
  const now = Date.parse('2026-12-22T10:00:00Z');
  const times = ['2026-12-22T09:59:40Z', '2026-12-22T09:55:00Z', '2026-12-22T07:00:00Z', '2026-12-21T09:00:00Z', 'x']; // prettier-ignore
  expect(times.map((t) => ago(t, now))).toEqual(['just now', '5 min ago', '3 h ago', '1 day ago', '']); // prettier-ignore
});

it('shows where long formulas differ', () => {
  const long = (end: string) => `=IFERROR(SUMIFS(${'A'.repeat(120)}${end}),0)`;
  const [before, after] = around(long(',1'), long(',2'), 90);
  expect(before).toContain(',1),0)');
  expect(after).toContain(',2),0)');
  expect(before.length).toBeLessThan(93);
  expect(around('1', '2', 90)).toEqual(['1', '2']);
});

it('says when no output moves', () => {
  expect(quiet({ of: 0 } as Impact)).toBe('No results change.');
  expect(quiet({ of: 3 } as Impact)).toBe('No watched output moves.');
});
