/** The built-in formats of `docs/FORMAT.md` that the samples use. */
const CODES: Record<string, string> = {
  general: 'General',
  integer: '#,##0',
  decimal1: '#,##0.0',
  decimal2: '#,##0.00',
  percent0: '0%',
  percent1: '0.0%',
  multiple: '0.0"x"',
  currency0: '$#,##0',
  currency2: '$#,##0.00',
  date: 'yyyy-mm-dd',
  month: 'mmm yyyy',
  year: '0',
  datetime: 'yyyy-mm-dd hh:mm',
  text: '@',
};
export const codeOf = (format: string, own: Record<string, string> = {}): string =>
  own[format] ?? CODES[format] ?? format;

const MONTH = new Intl.DateTimeFormat('en-US', {
  month: 'short',
  year: 'numeric',
  timeZone: 'UTC',
});
const made = new Map<string, Intl.NumberFormat>();
/** Making one of these takes far longer than using it, and a flick formats thousands of cells. */
function digitsOf(places: number, useGrouping: boolean): Intl.NumberFormat {
  const key = `${places} ${useGrouping}`;
  let format = made.get(key);
  if (!format) {
    format = new Intl.NumberFormat('en-US', {
      minimumFractionDigits: places,
      maximumFractionDigits: places,
      useGrouping,
    });
    made.set(key, format);
  }
  return format;
}

/** Enough of Excel's number formats for the samples: digits with something before and after them. */
export function formatNumber(value: number, code: string): string {
  if (/^(yyyy|mmm)/.test(code)) {
    const date = new Date(Date.UTC(1899, 11, 30) + Math.round(value * 86_400_000));
    // Excel's calendar runs from 1900 to 9999.
    if (value < 0 || value >= 2_958_466) return '####';
    if (code === 'mmm yyyy') return MONTH.format(date);
    return date
      .toISOString()
      .replace('T', ' ')
      .slice(0, code.includes('hh') ? 16 : 10);
  }
  const [, before = '', digits = '', after = ''] =
    /^(.*?)([#0,]*0(?:\.0+)?)(.*)$/.exec(code.split(';')[0]!) ?? [];
  if (!digits) return String(Number(value.toPrecision(11)));
  const places = digits.split('.')[1]?.length ?? 0;
  const text = digitsOf(places, digits.includes(',')).format(
    Math.abs(after.includes('%') ? value * 100 : value),
  );
  return (value < 0 ? '-' : '') + (before + text + after).replaceAll('"', '');
}
