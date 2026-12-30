// The words and small rules of the review panel.
import type { MouseEvent } from 'react';
import { pickedIn } from '@canvas/design';
import type { Range } from '@sheet-canvas/grid';
import type { Change, Impact, On, Pick, Suggestion } from './source';

/** Words that the person picked keep the browser's own menu, which can copy them. */
export const keepWords = (e: MouseEvent) => {
  if (pickedIn(e.currentTarget)) e.stopPropagation();
};

const many = (n: number, one: string, more = `${one}s`) =>
  `${n.toLocaleString()} ${n === 1 ? one : more}`;
export { many };

/** "just now", "5 min ago", or a date once it is longer ago than a week. */
export function ago(iso: string, now = Date.now()): string {
  const then = Date.parse(iso);
  if (Number.isNaN(then)) return '';
  const minutes = Math.floor((now - then) / 60_000);
  if (minutes < 1) return 'just now';
  if (minutes < 60) return `${minutes} min ago`;
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return `${hours} h ago`;
  const days = Math.floor(hours / 24);
  if (days < 7) return many(days, 'day') + ' ago';
  return new Date(then).toLocaleDateString(undefined, { dateStyle: 'medium' });
}

/** The line when no output moves. */
export function quiet(impact: Impact): string {
  if (impact.of) return impact.of === 1 ? 'The watched output stays the same.' : 'No watched output moves.'; // prettier-ignore
  return 'No results change.';
}

/** The change in a few words, for the names of buttons. */
export function brief(change: Change): string {
  const [cell] = change.cells ?? [];
  if (cell && change.cells!.length === 1 && !change.more && !cell.look)
    return `${change.place} to ${cell.after || 'nothing'}`;
  return change.place;
}

const overlap = (a: Range, b: Range) =>
  Math.max(0, Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top) + 1) *
  Math.max(0, Math.min(a.right, b.right) - Math.max(a.left, b.left) + 1);
const size = (r: Range) => overlap(r, r);
/** How many cells of a range some others cover, which may lie over each other. */
const cellsOf = (all: readonly Range[], within: Range): number => {
  let left = [within];
  for (const s of all)
    left = left.flatMap((r) => {
      if (!overlap(r, s)) return [r];
      const top = Math.max(r.top, s.top);
      const bottom = Math.min(r.bottom, s.bottom);
      const around = [
        { ...r, bottom: top - 1 },
        { ...r, top: bottom + 1 },
        { ...r, top, bottom, right: s.left - 1 },
        { ...r, top, bottom, left: s.right + 1 },
      ];
      return around.filter((r) => size(r) > 0);
    });
  return size(within) - left.reduce((n, r) => n + size(r), 0);
};

/** Two texts cut to `room` characters around the first place where they differ. */
export function around(before: string, after: string, room: number): [string, string] {
  if (Math.max(before.length, after.length) <= room) return [before, after];
  let same = 0;
  while (same < before.length && before[same] === after[same]) same++;
  const from = same < room / 2 ? 0 : same - Math.floor(room / 4);
  const cut = (text: string) => {
    const part = text.slice(from, from + room);
    return `${from && part ? '…' : ''}${part}${text.length > from + room ? '…' : ''}`;
  };
  return [cut(before), cut(after)];
}

/**
 * The selected part of a suggestion, when that is some of its cells but not all of it. Taking a part
 * works on cells only, so the rest of a suggestion counts as not selected.
 */
export function selectedPart(
  { id, changes }: Suggestion,
  sheet: string,
  selected: readonly Range[],
): Pick[] | null {
  const cells = (c: Change) => (c.sheet === sheet && !c.whole && c.ranges) || null;
  const ranges = changes.flatMap((c) => cells(c) ?? []);
  const total = ranges.reduce((n, r) => n + size(r), 0);
  const inside = selected.filter((s) => ranges.some((r) => overlap(r, s) > 0));
  const covered = ranges.reduce((n, r) => n + cellsOf(inside, r), 0);
  const other = changes.some((c) => !cells(c));
  // One cell is selected whenever someone looks at it, which asks for nothing yet.
  const looks = selected.length === 1 && size(selected[0]!) === 1;
  if (!covered || (covered >= total && !other) || looks) return null;
  return inside.map((range) => ({ id, range: { sheet, range } }));
}

/** The first cells that a suggestion or a thread is on. */
export const firstPlace = (
  all: { sheet?: string; range?: Range; ranges?: Range[] }[],
): On | null => {
  for (const { sheet, range, ranges } of all) {
    const at = range ?? ranges?.[0];
    if (sheet && at) return { sheet, range: at };
  }
  return null;
};
