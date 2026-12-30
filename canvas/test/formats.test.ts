import { describe, expect, it } from 'vitest';
import { offered, withDecimals } from '../src/formats';

describe('decimals of a number format', () => {
  it('are one more or one fewer in every part', () => {
    const more = (code: string) => withDecimals(code, 1);
    const fewer = (code: string) => withDecimals(code, -1);
    expect(more('#,##0')).toBe('#,##0.0');
    expect(fewer('#,##0.00')).toBe('#,##0.0');
    expect(fewer('0.0%')).toBe('0%');
    expect(more('$#,##0;($#,##0)')).toBe('$#,##0.0;($#,##0.0)');
    expect(more('0.0"x"')).toBe('0.00"x"');
    expect(more('"v2.0 "0')).toBe('"v2.0 "0.0');
    expect(more('[>100]0;[Red]0.0')).toBe('[>100]0.0;[Red]0.00');
    // Accounting: padding, a dash for nothing, and text that stays as it is.
    expect(more('_($* #,##0.00_);_($* (#,##0.00);_($* "-"??_);_(@_)')).toBe(
      '_($* #,##0.000_);_($* (#,##0.000);_($* "-"??_);_(@_)',
    );
    expect(more('0.00E+00')).toBe('0.000E+00');
  });
  it('start from what General shows', () => {
    expect(withDecimals('General', 1, '12.5')).toBe('0.00');
    expect(withDecimals('General', -1, '12.5')).toBe('0');
    expect(withDecimals('General', -1, '12')).toBeNull();
  });
  it('cannot change where there are none', () => {
    expect(withDecimals('#,##0', -1)).toBeNull();
    for (const code of ['yyyy-mm-dd', 'hh:mm:ss.00', '@', '# ?/?'])
      expect(withDecimals(code, 1)).toBeNull();
  });
});

it('offers the workbook’s own formats, in place of built-in ones of the same name', () => {
  const formats = offered({ currency0: '$#,##0;($#,##0)', staff: '0" staff"' });
  expect(formats.find((f) => f.name === 'currency0')).toEqual({
    name: 'currency0',
    label: 'Currency, whole',
    code: '$#,##0;($#,##0)',
  });
  expect(formats.at(-1)).toEqual({ name: 'staff', label: 'Staff', code: '0" staff"' });
});

it('says what a format does whose name nobody chose', () => {
  const label = (name: string, code: string) => offered({ [name]: code }).at(-1)!.label;
  expect(label('decimal1', '#,##0.0')).toBe('Number, 1 decimal');
  expect(label('percent-1', '0.00%;(0.00%)')).toBe('Percent, 2 decimals');
  expect(label('currency-3', '[$€]#,##0')).toBe('Currency, no decimals');
  expect(label('date-1', 'm/d/yyyy')).toBe('Date');
  expect(label('date-2', 'd mmm yyyy h:mm AM/PM')).toBe('Date and time');
  expect(label('date-3', 'h:mm')).toBe('Time');
  expect(label('full-time_staff', '0')).toBe('Full time staff');
});
