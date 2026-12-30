// Walkthroughs: Claude lights up cells, charts or tiles one stop at a time, with a few words on each.
// `sheet_live::walk` gives them. This finds the place for the card.
import { contains, type GridOverlay, type Range } from '@sheet-canvas/grid';

/** What a stop lights: cells, a chart that floats on the sheet, or a tile of the dashboard. */
export type Lit = { label: string } & ({ range: Range } | { chart: string } | { tile: string });

/** Words, or words with the cells they are about. A single cell comes with what it shows. */
export type Piece = string | { words: string; address: string; value: string | null };

export interface WalkStop {
  sheet?: string;
  /** All on that sheet, and all of one kind where there are tiles. */
  lit: readonly Lit[];
  say: readonly Piece[];
  /** Why there is nothing to light, when there is not. */
  gone?: string;
}

export interface Walk {
  id: string;
  /** Only one that is kept has a name. */
  name: string | null;
  /** Its id among the kept ones. */
  kept?: string;
  stops: readonly WalkStop[];
}

export interface Walks {
  /** The one that Claude gave last. */
  now: Walk | null;
  /** Those that the workbook keeps, by the alphabet. */
  kept: readonly Walk[];
}

export const NO_WALKS: Walks = { now: null, kept: [] };

/** How far the person got in the last one that Claude gave. */
export interface Walked {
  id: string;
  at: number;
  /** Whether they closed it or came to its end. */
  done?: boolean;
}

export const isOnBoard = (stop: WalkStop): boolean => stop.lit.some((lit) => 'tile' in lit);

/** What the stop says, for a screen reader. */
export const spoken = (stop: WalkStop): string =>
  stop.say
    .map((piece) =>
      typeof piece === 'string' ? piece : [piece.words, piece.value].filter(Boolean).join(' '),
    )
    .join('');

/** What is lit, in words: the first by name, and how many more. */
export function litWords({ lit }: WalkStop): string {
  const [first] = lit;
  if (!first) return '';
  return lit.length > 1 ? `${first.label} and ${lit.length - 1} more` : first.label;
}

/** Says of a cell that it is lit, for whoever does not see it. */
export function walkOverlay(stop: WalkStop, sheet: string): GridOverlay | null {
  if (stop.sheet !== sheet) return null;
  const ranges = stop.lit.flatMap((lit) => ('range' in lit ? [lit.range] : []));
  return {
    id: 'walk',
    // The card lights the cells, and tiles and charts in the same way.
    draw: () => {},
    describe: (row, col) =>
      ranges.some((range) => contains(range, row, col)) ? 'In this stop of the walkthrough' : null,
  };
}

export interface Box {
  x: number;
  y: number;
  width: number;
  height: number;
}

const GAP = 12;
const EDGE = 12;

/**
 * Where a card goes that covers nothing that is lit: under it, beside it or over it, the first that has
 * room in `area`. Where none has, it takes the corner in which it covers the least.
 */
export function placeCard(
  lit: readonly Box[],
  area: Box,
  size: { width: number; height: number },
): { x: number; y: number } {
  const { width, height } = size;
  const least = { x: area.x + EDGE, y: area.y + EDGE };
  const most = {
    x: Math.max(least.x, area.x + area.width - width - EDGE),
    y: Math.max(least.y, area.y + area.height - height - EDGE),
  };
  const within = (at: number, axis: 'x' | 'y') => Math.max(least[axis], Math.min(at, most[axis]));
  const corner = { x: most.x, y: most.y };
  if (!lit.length) return corner;
  const left = Math.min(...lit.map((box) => box.x));
  const top = Math.min(...lit.map((box) => box.y));
  const right = Math.max(...lit.map((box) => box.x + box.width));
  const bottom = Math.max(...lit.map((box) => box.y + box.height));
  const beside = [
    { x: within(left, 'x'), y: bottom + GAP },
    { x: right + GAP, y: within(top, 'y') },
    { x: left - GAP - width, y: within(top, 'y') },
    { x: within(left, 'x'), y: top - GAP - height },
  ];
  const fits = (at: { x: number; y: number }) =>
    at.x >= least.x && at.x <= most.x && at.y >= least.y && at.y <= most.y;
  const free = beside.find(fits);
  if (free) return free;
  const covers = (at: { x: number; y: number }) =>
    lit.reduce((sum, box) => {
      const wide = Math.min(at.x + width, box.x + box.width) - Math.max(at.x, box.x);
      const high = Math.min(at.y + height, box.y + box.height) - Math.max(at.y, box.y);
      return sum + Math.max(0, wide) * Math.max(0, high);
    }, 0);
  const corners = [corner, { x: least.x, y: most.y }, { x: most.x, y: least.y }, least];
  return corners.reduce((best, at) => (covers(at) < covers(best) ? at : best));
}
