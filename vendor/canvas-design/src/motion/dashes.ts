// The dashes that show the first part of a line.

/** More dashes than this are drawn as a whole line while it grows. */
const MOST = 2000;

/** The lengths in a `stroke-dasharray`, each a dash or the gap after it, or null for a whole line. */
export function dashesOf(text: string, unit: number): number[] | null {
  const lengths = text
    .split(/[\s,]+/)
    .filter(Boolean)
    .map((length) => (/^[\d.]+(px)?$/.test(length) ? parseFloat(length) * unit : NaN));
  if (!lengths.some(Boolean) || lengths.some(Number.isNaN)) return null;
  return lengths.length % 2 ? [...lengths, ...lengths] : lengths;
}

/**
 * The pattern that shows a line as far as `drawn`, with its own dashes from `offset` on, and the
 * offset of the pattern itself.
 */
export function drawnPart(
  drawn: number,
  length: number,
  own: readonly number[] | null,
  offset: number,
): { pattern: number[]; offset: number } {
  // Longer than the line, so that the pattern never starts again.
  const rest = length + 1;
  const round = own?.reduce((sum, one) => sum + one, 0) ?? 0;
  if (!own || (drawn / round) * own.length > MOST) return { pattern: [drawn, rest], offset: 0 };
  const pattern: number[] = [];
  let [at, i, start] = [-(((offset % round) + round) % round), 0, 0];
  while (at < drawn) {
    const end = at + own[i % own.length]!;
    const shown = Math.min(end, drawn) - Math.max(at, 0);
    // A dash of nothing is a dot, when the line has round ends.
    const shows = end > 0 || (at === 0 && i % 2 === 0);
    // A line that starts in a gap starts at its first dash.
    if (shows && !pattern.length && i % 2) start = shown;
    else if (shows) pattern.push(shown);
    at = end;
    i += 1;
  }
  if (!pattern.length) return { pattern: [0, rest], offset: 0 };
  // It ends in a dash, or the gap it ends in goes on.
  if (pattern.length % 2) pattern.push(rest);
  else pattern[pattern.length - 1]! += rest;
  return { pattern, offset: -start };
}
