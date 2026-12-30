import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';
import type { CellView } from '../src/model';
import { NEUTRAL_LOOK, fontOf, pixelsOf, styleOf } from '../src/theme';

const cell = (more: Partial<CellView>): CellView => ({ text: '1', kind: 'number', ...more });

describe('how cells look', () => {
  it('has the styles of the neutral kit', () => {
    const file = new URL('../../kits/neutral/canvases/sheet/sheet.json', import.meta.url);
    const { roles, failedCheck } = JSON.parse(readFileSync(file, 'utf8'));
    expect(NEUTRAL_LOOK).toEqual({ roles, failedCheck });
  });
  it('puts a cell’s own formatting on top of its role, side by side for borders', () => {
    const own = { color: '#112233', border: { bottom: { line: 'double' as const } } };
    expect(styleOf(cell({ role: 'total', style: own }), NEUTRAL_LOOK)).toEqual({
      bold: true,
      color: '#112233',
      border: { top: { line: 'thin', color: 'text-muted' }, bottom: { line: 'double' } },
    });
    expect(styleOf(cell({}), NEUTRAL_LOOK)).toEqual({});
    // A table's look is under both.
    expect(styleOf(cell({ table: 'total' }), NEUTRAL_LOOK)).toEqual(
      styleOf(cell({ role: 'total' }), NEUTRAL_LOOK),
    );
    expect(styleOf(cell({ table: 'band', style: { fill: 'surface' } }), NEUTRAL_LOOK)).toEqual({
      fill: 'surface',
    });
  });
  it('shows the shading of a list in place of the fill of its inputs', () => {
    const { fill, ...bare } = NEUTRAL_LOOK.roles.input!;
    expect(fill).toBeDefined();
    const input = (more: Partial<CellView>) =>
      styleOf(cell({ role: 'input', ...more }), NEUTRAL_LOOK);
    expect(input({})).toEqual({ ...bare, fill });
    expect(input({ table: 'row' })).toEqual(bare);
    expect(input({ table: 'band' })).toEqual({ ...bare, fill: 'surface-sunken' });
    expect(input({ table: 'band', style: { fill: '#ffeeaa' } })).toEqual({
      ...bare,
      fill: '#ffeeaa',
    });
  });
  it('marks a check that does not hold, or gives no answer', () => {
    const color = (view: Partial<CellView>) =>
      styleOf(cell({ role: 'check', ...view }), NEUTRAL_LOOK).color;
    expect(color({ kind: 'boolean', text: 'TRUE' })).toBe('text-muted');
    expect(color({ kind: 'boolean', text: 'FALSE' })).toBe('danger');
    expect(color({ kind: 'error', text: '#REF!' })).toBe('danger');
    expect(color({ kind: 'number', text: '0' })).toBe('danger');
  });
  it('sizes text from the kit’s own size, and puts its font first', () => {
    const kit = { ...NEUTRAL_LOOK, font: { family: 'Brand Sans', size: 11 } };
    expect(pixelsOf({ size: 11 }, kit)).toBe(13);
    expect(pixelsOf({ size: 22 }, kit)).toBe(26);
    expect(fontOf({ bold: true, italic: true }, kit)).toMatch(/^italic 600 13px 'Brand Sans', /);
    const system = { ...NEUTRAL_LOOK, font: { family: 'system-ui', size: 10 } };
    expect(fontOf({}, system)).toMatch(/^400 13px system-ui, /);
    expect(fontOf({}, NEUTRAL_LOOK)).toMatch(/^400 13px 'Sheet Figures', /);
  });
});
