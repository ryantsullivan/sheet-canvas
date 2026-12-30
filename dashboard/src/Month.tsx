import { useEffect, useRef, useState, type KeyboardEvent } from 'react';
import { IconButton } from '@canvas/design';
import { ChevronRight } from '@canvas/design/icons';
import { at, DAY, iso } from './dates';

const later = (day: string, days: number) => iso(new Date(at(day).getTime() + days * DAY));

/** The same day some months on, or the last of a shorter month. */
export function monthsOn(day: string, months: number): string {
  const was = at(day);
  const [year, month] = [was.getUTCFullYear(), was.getUTCMonth() + months];
  const last = new Date(Date.UTC(year, month + 1, 0)).getUTCDate();
  return iso(new Date(Date.UTC(year, month, Math.min(was.getUTCDate(), last))));
}

/** The first day of the week where the person is, from 0 for Sunday. */
function firstOfWeek(): number {
  const locale = new Intl.Locale(navigator.language) as Intl.Locale & {
    getWeekInfo?: () => { firstDay: number };
    weekInfo?: { firstDay: number };
  };
  return ((locale.getWeekInfo?.() ?? locale.weekInfo)?.firstDay ?? 7) % 7;
}

/** The days of the weeks that a month is in, from the first day of the first one. */
export function weeksOf(day: string, start: number): string[][] {
  const first = `${day.slice(0, 8)}01`;
  const from = later(first, -((at(first).getUTCDay() - start + 7) % 7));
  const all = Array.from({ length: 6 }, (_, week) =>
    Array.from({ length: 7 }, (_, i) => later(from, week * 7 + i)),
  );
  return all.filter((week) => week.some((one) => one.slice(0, 7) === day.slice(0, 7)));
}

const words = (style: Intl.DateTimeFormatOptions) =>
  new Intl.DateTimeFormat(undefined, { ...style, timeZone: 'UTC' });

/** A month to pick a period from: the first press begins it, and the next one ends it. */
export function Month({
  from,
  to,
  today,
  onChange,
}: {
  from: string;
  to: string;
  today: string;
  onChange: (period: { from: string; to: string }) => void;
}) {
  const [day, setDay] = useState(to || from || today);
  // The first day was just pressed, and the last one is still to come.
  const [began, setBegan] = useState(false);
  const table = useRef<HTMLTableElement>(null);
  const moved = useRef(false);
  useEffect(() => {
    if (moved.current) table.current?.querySelector<HTMLElement>('[tabindex="0"]')?.focus();
    moved.current = false;
  });
  const weeks = weeksOf(day, firstOfWeek());
  const [named, whole, long] = [
    words({ weekday: 'narrow' }),
    words({ month: 'long', year: 'numeric' }),
    words({ dateStyle: 'full' }),
  ];
  const pick = (one: string) => {
    setDay(one);
    setBegan(!began);
    if (!began) onChange({ from: one, to: one });
    else onChange(one < from ? { from: one, to: from } : { from, to: one });
  };
  const onKeyDown = (e: KeyboardEvent) => {
    const to = {
      ArrowLeft: () => later(day, -1),
      ArrowRight: () => later(day, 1),
      ArrowUp: () => later(day, -7),
      ArrowDown: () => later(day, 7),
      PageUp: () => monthsOn(day, -1),
      PageDown: () => monthsOn(day, 1),
      Home: () => weeks.find((week) => week.includes(day))![0]!,
      End: () => weeks.find((week) => week.includes(day))![6]!,
    }[e.key];
    if (!to || e.ctrlKey || e.metaKey || e.altKey) return;
    e.preventDefault();
    moved.current = true;
    setDay(to());
  };
  return (
    <div className="sd-month">
      <div className="sd-month-head">
        <IconButton size="sm" label="Month before" onClick={() => setDay(monthsOn(day, -1))}>
          <ChevronRight size={16} aria-hidden style={{ rotate: '180deg' }} />
        </IconButton>
        <strong aria-live="polite">{whole.format(at(day))}</strong>
        <IconButton size="sm" label="Next month" onClick={() => setDay(monthsOn(day, 1))}>
          <ChevronRight size={16} aria-hidden />
        </IconButton>
      </div>
      <table ref={table} role="grid" aria-label={whole.format(at(day))} onKeyDown={onKeyDown}>
        <thead>
          <tr>
            {weeks[0]!.map((one) => (
              <th key={one} scope="col" aria-label={words({ weekday: 'long' }).format(at(one))}>
                {named.format(at(one))}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {weeks.map((week) => (
            <tr key={week[0]}>
              {week.map((one) => {
                const inside = !!from && !!to && one >= from && one <= to;
                return (
                  <td key={one} role="gridcell" aria-selected={inside}>
                    <button
                      type="button"
                      tabIndex={one === day ? 0 : -1}
                      aria-label={long.format(at(one))}
                      data-other={one.slice(0, 7) === day.slice(0, 7) ? undefined : ''}
                      data-end={one === from || one === to || undefined}
                      data-today={one === today || undefined}
                      onClick={() => pick(one)}
                    >
                      {at(one).getUTCDate()}
                    </button>
                  </td>
                );
              })}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
