// Suggestions and comments on the grid: a tinted border around cells that would change, and a mark in
// the corner of cells with a comment.
import { THE_AI } from '@canvas/design';
import { contains, type GridFrame, type GridOverlay, type Range } from '@sheet-canvas/grid';
import type { Change, ReviewState, Suggestion, Thread } from './source';

const PAD = 6;

export type Active = { kind: 'suggestion' | 'thread'; id: string } | null;

const rangesOf = (suggestion: Suggestion, sheet: string): Range[] =>
  suggestion.changes.flatMap((c) => (c.sheet === sheet && c.ranges ? c.ranges : []));
const spotsOf = (thread: Thread, sheet: string): Range[] =>
  thread.spots.flatMap((s) => (s.sheet === sheet && s.range ? [s.range] : []));

/** Puts what a cell would hold in the place of what it holds, or strikes that through. */
function drawCell(
  frame: GridFrame,
  [row, col, text, number]: NonNullable<Change['drawn']>[number],
  color: string,
) {
  const { ctx } = frame;
  frame.within({ top: row, left: col, bottom: row, right: col }, (r) => {
    ctx.beginPath();
    ctx.rect(r.x + 1, r.y + 1, r.width - 2, r.height - 2);
    ctx.clip();
    if (!text) {
      ctx.fillStyle = frame.color(color);
      ctx.fillRect(r.x + PAD, Math.round(r.y + r.height / 2), r.width - 2 * PAD, 1);
      return;
    }
    ctx.fillStyle = frame.color('var(--color-surface)');
    ctx.fill();
    ctx.fillStyle = frame.color(color);
    ctx.font = "500 13px 'Inter Variable', system-ui, sans-serif";
    ctx.textAlign = number ? 'right' : 'left';
    ctx.textBaseline = 'middle';
    ctx.fillText(text, number ? r.x + r.width - PAD : r.x + PAD, r.y + r.height / 2 + 0.5);
  });
}

export function reviewOverlays(
  { suggestions, threads }: Pick<ReviewState, 'suggestions' | 'threads'>,
  sheet: string,
  active: Active,
): GridOverlay[] {
  const isActive = (kind: string, id: string) => active?.kind === kind && active.id === id;
  const suggested = suggestions.map((s) => ({
    ranges: rangesOf(s, sheet),
    drawn: s.changes.flatMap((c) => (c.sheet === sheet && !c.stale && c.drawn) || []),
    active: isActive('suggestion', s.id),
    color: s.author.claude ? 'var(--color-claude)' : 'var(--color-accent)',
    words: `${s.author.claude ? THE_AI : s.author.name} suggests a change here`,
  }));
  const commented = threads
    .filter((t) => !t.resolved || isActive('thread', t.id))
    .map((t) => ({ ranges: spotsOf(t, sheet), active: isActive('thread', t.id) }));
  const has = (ranges: Range[], row: number, col: number) =>
    ranges.some((r) => contains(r, row, col));
  return [
    {
      id: 'suggestions',
      draw(frame) {
        // Where two would change a cell, the first shows, as in the card beside it.
        for (const { drawn, color } of [...suggested].reverse())
          for (const cell of drawn) drawCell(frame, cell, color);
        for (const { ranges, active, color } of suggested)
          for (const range of ranges)
            frame.outline(range, {
              color,
              tint: active ? 0.14 : 0.07,
              width: active ? 2 : 1,
              dashed: !active,
            });
      },
      describe: (row, col) => suggested.find((s) => has(s.ranges, row, col))?.words ?? null,
    },
    {
      id: 'comments',
      draw(frame) {
        for (const { ranges, active } of commented)
          for (const range of ranges) {
            if (active) frame.outline(range, { color: 'var(--color-text-muted)', tint: 0.05 });
            frame.mark({ row: range.top, col: range.right }, 'var(--color-text-muted)');
          }
      },
      describe: (row, col) =>
        commented.some((c) => has(c.ranges, row, col)) ? 'Has a comment' : null,
    },
  ];
}

/** What is on a cell: the smallest range wins, as the one the person most likely means. */
export function hitAt(
  { suggestions, threads }: Pick<ReviewState, 'suggestions' | 'threads'>,
  sheet: string,
  row: number,
  col: number,
): Active {
  const size = (r: Range) => (r.bottom - r.top + 1) * (r.right - r.left + 1);
  let best: { active: Active; size: number } | null = null;
  const look = (active: Active, ranges: Range[]) => {
    for (const range of ranges)
      if (contains(range, row, col) && (!best || size(range) < best.size))
        best = { active, size: size(range) };
  };
  for (const s of suggestions) look({ kind: 'suggestion', id: s.id }, rangesOf(s, sheet));
  for (const t of threads) if (!t.resolved) look({ kind: 'thread', id: t.id }, spotsOf(t, sheet));
  return (best as { active: Active } | null)?.active ?? null;
}

/** Whether a suggestion would change this cell, also where a comment stands on it too. */
export const suggestedAt = (
  { suggestions }: Pick<ReviewState, 'suggestions'>,
  sheet: string,
  row: number,
  col: number,
): boolean => hitAt({ suggestions, threads: [] }, sheet, row, col) !== null;

/** The open comment on a cell, the one on the fewest cells when there are more. */
export const commentAt = (
  { threads }: Pick<ReviewState, 'threads'>,
  sheet: string,
  row: number,
  col: number,
): Thread | null => {
  const hit = hitAt({ suggestions: [], threads }, sheet, row, col);
  return threads.find((t) => t.id === hit?.id) ?? null;
};
