import { describe, expect, it } from 'vitest';
import type { GridFrame } from '@sheet-canvas/grid';
import { checkOverlay, COLORS, type Finding, type Severity } from '../src/check';

const finding = (severity: Severity, message: string, sheet: string, bottom: number): Finding => ({
  rule: 'r',
  severity,
  message,
  places: [{ sheet, range: { top: 2, left: 2, bottom, right: 2 }, address: 'x' }],
});
const findings = [
  finding('error', 'Wrong.', 'plan', 2),
  finding('note', 'Odd.', 'plan', 100_000),
  finding('error', 'Elsewhere.', 'other', 5),
];

describe('marks of a check', () => {
  it('marks only the cells that show, the most serious last', () => {
    const marks: unknown[] = [];
    const frame = {
      view: { panes: [{ cells: { top: 1, left: 1, bottom: 3, right: 3 } }, { cells: null }] },
      mark: (cell: { row: number }, color: string) => marks.push([cell.row, color]),
    } as unknown as GridFrame;
    checkOverlay(findings, 'plan')!.draw(frame);
    expect(marks).toEqual([[2, COLORS.note], [3, COLORS.note], [2, COLORS.error]]); // prettier-ignore
  });

  it('says what is wrong with a cell', () => {
    const overlay = checkOverlay(findings, 'plan')!;
    expect(overlay.describe!(2, 2)).toBe('Wrong. Odd.');
    expect(overlay.describe!(2, 3)).toBeNull();
    expect(checkOverlay(findings, 'empty')).toBeNull();
  });
});
