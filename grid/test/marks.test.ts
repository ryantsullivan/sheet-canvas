import { describe, expect, it } from 'vitest';
import { MockSheet } from '../mock';
import { describeCell } from '../src/Mirror';
import { HUES, TINT, barUnder, blend, contrast, textOn } from '../src/marks';
import { NEUTRAL_LOOK, shownStyle, styleOf } from '../src/theme';

describe('marks', () => {
  it('mixes colours, and keeps to the nearer one when it cannot', () => {
    expect(blend('#000000', '#ffffff', 0.5)).toBe('#808080');
    expect(blend('#fff', '#a00', 0)).toBe('#ffffff');
    expect(blend('#fff', '#a00', 1)).toBe('#aa0000');
    expect(blend('#102030', '#102030', 0.3)).toBe('#102030');
    expect(blend('red', '#ffffff', 0.4)).toBe('red');
  });

  it('keeps text readable on what a rule draws', () => {
    expect(contrast('#ffffff', '#000000')).toBeCloseTo(21);
    // Dark text stays on a light fill, and gives way on a dark one.
    expect(textOn('#ffeb84', '#1f1e1c', ['#ffffff'])).toBe('#1f1e1c');
    expect(textOn('#a1312b', '#1f1e1c', ['#1f1e1c', '#ffffff'])).toBe('#ffffff');
    for (const [text, surface] of [
      ['#1f1e1c', '#ffffff'],
      ['#eceae5', '#1e1e1c'],
    ] as const)
      // prettier-ignore
      for (const color of ['#2b5a87', '#a1312b', '#ffeb84', '#cfe0f1'])
        expect(contrast(barUnder(color, text, surface), text)).toBeGreaterThanOrEqual(4.5);
    expect(barUnder('#cfe0f1', '#1f1e1c', '#ffffff')).toBe('#cfe0f1');
  });

  it('puts a rule over the look of a cell, which itself stays what it was', () => {
    const mark = { style: { color: 'danger', border: { top: { line: 'thin' as const } } } };
    const view = { text: '1', kind: 'number' as const, role: 'total' as const, mark };
    expect(shownStyle(view, NEUTRAL_LOOK)).toMatchObject({ bold: true, color: 'danger' });
    expect(styleOf(view, NEUTRAL_LOOK)).toMatchObject({ bold: true, color: 'text' });
  });

  it('says an icon in words', () => {
    const icon = (set: 'arrows5' | 'ratings5', at: number) => {
      const sheet = new MockSheet({ cells: { A1: { input: '7', mark: { icon: { set, at } } } } });
      return describeCell(sheet, [], 1, 1);
    };
    expect(icon('arrows5', 3)).toBe('7, rising arrow');
    expect(icon('ratings5', 2)).toBe('7, rating 2 of 4');
  });

  it('keeps words readable on every color of a choice, in both themes', () => {
    for (const [text, surface] of [
      ['#1f1e1c', '#ffffff'],
      ['#eceae5', '#1e1e1c'],
    ] as const)
      for (const hue of Object.values(HUES))
        expect(contrast(blend(surface, hue, TINT), text)).toBeGreaterThanOrEqual(7);
  });

  it('says a checkbox in words', () => {
    const said = (check: boolean) =>
      describeCell(new MockSheet({ cells: { A1: { input: String(check).toUpperCase(), mark: { check } } } }), [], 1, 1); // prettier-ignore
    expect(said(true)).toBe('checkbox, ticked');
    expect(said(false)).toBe('checkbox, not ticked');
  });
});
