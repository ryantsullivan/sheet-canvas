import { GridController, type GridFrame } from '@sheet-canvas/grid';
import { MockSheet } from '@sheet-canvas/grid/mock';
import { expect, it } from 'vitest';
import { claudeOverlay } from '../src/claude';

it('puts AI’s name below its cell when a merged title shows above it', () => {
  const sheet = new MockSheet({
    cells: { A1: 'Title' },
    merges: [{ top: 1, left: 1, bottom: 1, right: 3 }],
  });
  const range = { top: 2, left: 2, bottom: 2, right: 2 };
  const claude = { sheet: 's', range } as Parameters<typeof claudeOverlay>[0];
  const rows: number[] = [];
  const frame = {
    ctx: { measureText: () => ({ width: 30 }) },
    outline: () => {},
    within: (r: { top: number }) => rows.push(r.top),
  } as unknown as GridFrame;
  claudeOverlay(claude, 's', new GridController(sheet))!.draw!(frame);
  expect(rows).toEqual([3]);
});
