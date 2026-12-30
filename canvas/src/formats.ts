// Number formats as the toolbar offers them, and the change of one that shows more or fewer decimals.

/** The formats offered, by their names in `docs/FORMAT.md`, with their Excel codes. */
export const FORMATS: readonly { name: string; label: string; code: string }[] = [
  { name: 'general', label: 'General', code: 'General' },
  { name: 'integer', label: 'Whole number', code: '#,##0' },
  { name: 'decimal2', label: 'Number', code: '#,##0.00' },
  { name: 'currency0', label: 'Currency, whole', code: '$#,##0' },
  { name: 'currency2', label: 'Currency', code: '$#,##0.00' },
  { name: 'percent0', label: 'Percent, whole', code: '0%' },
  { name: 'percent1', label: 'Percent', code: '0.0%' },
  { name: 'multiple', label: 'Multiple', code: '0.0"x"' },
  { name: 'date', label: 'Date', code: 'yyyy-mm-dd' },
  { name: 'month', label: 'Month', code: 'mmm yyyy' },
  { name: 'year', label: 'Year', code: '0' },
  { name: 'datetime', label: 'Date and time', code: 'yyyy-mm-dd hh:mm' },
  { name: 'text', label: 'Text', code: '@' },
];

/** Those that the kit has no name for. A cell keeps the code of one. */
export const MORE_FORMATS: typeof FORMATS = [
  { name: '[$€] #,##0.00', label: 'Euro', code: '[$€] #,##0.00' },
  { name: '[$£]#,##0.00', label: 'Pound', code: '[$£]#,##0.00' },
  { name: '[$¥]#,##0', label: 'Yen', code: '[$¥]#,##0' },
  { name: '$#,##0.00;($#,##0.00)', label: 'Accounting', code: '$#,##0.00;($#,##0.00)' },
  { name: '0.00E+00', label: 'Scientific', code: '0.00E+00' },
  { name: 'h:mm', label: 'Time', code: 'h:mm' },
];

/** A name that the page or an import made up, such as `date-1` or `decimal1`, and not a person. */
const MADE_UP = /^(number|decimal|currency|percent|date|format)-?\d+$/;

/** What a workbook's own format is called: what it does, or the name that someone gave it. */
function labelOf(name: string, code: string): string {
  if (!MADE_UP.test(name)) {
    const words = name.replaceAll(/[-_]+/g, ' ');
    return words.charAt(0).toUpperCase() + words.slice(1);
  }
  const [first = ''] = code.split(';');
  const bare = first.replaceAll(/"[^"]*"|\\.|\[[^\]]*\]/g, '');
  const clock = /[hs]/i.test(bare);
  if (/[dy]/i.test(bare)) return clock ? 'Date and time' : 'Date';
  if (clock) return 'Time';
  if (/m/i.test(bare)) return 'Month';
  const places = /\.([0#?]+)/.exec(bare)?.[1]?.length ?? 0;
  const kind = bare.includes('%') ? 'Percent' : /[$€£¥]/.test(first) ? 'Currency' : 'Number';
  return `${kind}, ${places || 'no'} decimal${places === 1 ? '' : 's'}`;
}

/** The built-in formats with the workbook's codes for them, then the workbook's own. */
export function offered(own: Readonly<Record<string, string>> = {}): typeof FORMATS {
  const builtIn = new Set(FORMATS.map((f) => f.name));
  // One that was chosen here got a name in the workbook, which is no second choice.
  const more = new Set(MORE_FORMATS.map((f) => f.code));
  return [
    ...FORMATS.map((f) => ({ ...f, code: own[f.name] ?? f.code })),
    ...MORE_FORMATS,
    ...Object.entries(own)
      .filter(([name, code]) => !builtIn.has(name) && !(MADE_UP.test(name) && more.has(code)))
      .map(([name, code]) => ({ name, label: labelOf(name, code), code })),
  ];
}

const MOST = 15;
/** Text in quotes, an escaped or padding character, a condition or colour, the digits, or anything else. */
const PART = /"[^"]*"|[\\_*].|\[[^\]]*\]|[#?0,]*[#?0](?:\.[#?0]*)?|\.[#?0]+|./gs;

const digits = (part: string) => /^[#?0,.]*[#0]/.test(part);

/** One part of a code, for positive numbers, negative ones and so on. Null when it has no decimals to change. */
function section(parts: string[], by: 1 | -1): string | null {
  // Dates, fractions and text.
  if (parts.some((p) => /^[ymdhsg@/]$/i.test(p))) return null;
  const at = parts.findIndex(digits);
  if (at < 0) return null;
  const [whole, places = ''] = parts[at]!.split('.') as [string, string?];
  if (by < 0 ? !places : places.length >= MOST) return null;
  const now = by > 0 ? `${places}0` : places.slice(0, -1);
  return parts.with(at, now ? `${whole}.${now}` : whole || '0').join('');
}

/** The code with one decimal more or fewer in each of its parts, or null when that cannot be. */
export function withDecimals(code: string, by: 1 | -1, shown = ''): string | null {
  if (/^general$/i.test(code)) {
    const places = (/\.(\d+)/.exec(shown)?.[1]?.length ?? 0) + by;
    return places < 0 || places > MOST ? null : `0${places ? `.${'0'.repeat(places)}` : ''}`;
  }
  const sections: string[][] = [[]];
  for (const part of code.match(PART) ?? [])
    if (part === ';') sections.push([]);
    else sections.at(-1)!.push(part);
  const next = sections.map((parts) => section(parts, by));
  if (next.every((n) => n === null)) return null;
  return next.map((n, i) => n ?? sections[i]!.join('')).join(';');
}
