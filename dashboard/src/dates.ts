// Days as `2027-01-31`, without a time or a zone.

export const DAY = 86_400_000;
export const at = (day: string) => new Date(`${day}T00:00:00Z`);
export const iso = (date: Date) => date.toISOString().slice(0, 10);
const day = (year: number, month: number, date: number) =>
  iso(new Date(Date.UTC(year, month, date)));

export interface Period {
  from: string;
  to: string;
}

/** The person's own day today. */
export function today(now = new Date()): string {
  return day(now.getFullYear(), now.getMonth(), now.getDate());
}

/** The periods worth offering: every day there is, and those that have days in the data. */
export function presets(
  span: readonly [string, string] | undefined,
  now: string,
): (Period & { name: string })[] {
  const date = at(now);
  const [year, month] = [date.getUTCFullYear(), date.getUTCMonth()];
  const quarter = month - (month % 3);
  const back = (days: number) => iso(new Date(date.getTime() - days * DAY));
  const all = [
    { name: 'Last 7 days', from: back(6), to: now },
    { name: 'Last 30 days', from: back(29), to: now },
    { name: 'This month', from: day(year, month, 1), to: day(year, month + 1, 0) },
    { name: 'Last month', from: day(year, month - 1, 1), to: day(year, month, 0) },
    { name: 'This quarter', from: day(year, quarter, 1), to: day(year, quarter + 3, 0) },
    { name: 'Last quarter', from: day(year, quarter - 3, 1), to: day(year, quarter, 0) },
    { name: 'This year', from: day(year, 0, 1), to: day(year, 11, 31) },
    { name: 'Last year', from: day(year - 1, 0, 1), to: day(year - 1, 11, 31) },
  ];
  const [first, last] = span ?? ['', ''];
  return [
    { name: 'All dates', from: '', to: '' },
    ...all.filter((period) => period.from <= last && period.to >= first),
  ];
}

/** A period in the reader's own way of writing dates. */
export function periodText(from: string, to: string): string {
  const format = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium', timeZone: 'UTC' });
  if (from && to)
    return from > to
      ? `${format.format(at(from))} – ${format.format(at(to))}`
      : format.formatRange(at(from), at(to));
  if (from) return `From ${format.format(at(from))}`;
  if (to) return `Until ${format.format(at(to))}`;
  return 'All dates';
}
