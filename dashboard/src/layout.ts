import type { TileView } from './model';

/** One row of a dashboard's height, and the space between tiles. */
export const ROW = 64;
export const GAP = 16;
/** The grid's own rows are finer, so that a note can be as high as its words. */
export const UNIT = 8;

export type Columns = 12 | 6 | 2;

export function columnsFor(width: number): Columns {
  return width >= 960 ? 12 : width >= 600 ? 6 : 2;
}

/** The height of a tile in grid rows, with the space below it. */
export function unitsFor(rows: number): number {
  return (rows * (ROW + GAP)) / UNIT;
}

type Sized = Pick<TileView, 'type' | 'width'>;

/**
 * How many columns each tile takes. Twelve columns are the author's own layout. In fewer, small tiles
 * that follow each other share their rows evenly, and nothing leaves a hole.
 */
export function spans(tiles: readonly Sized[], columns: Columns): number[] {
  if (columns === 12) return tiles.map((tile) => tile.width);
  const small = (tile: Sized | undefined) =>
    tile !== undefined &&
    (columns === 6 ? tile.width <= 4 : tile.type === 'kpi' && tile.width <= 6);
  const out: number[] = [];
  while (out.length < tiles.length) {
    let run = 0;
    while (small(tiles[out.length + run])) run++;
    if (run === 0) out.push(columns);
    else
      for (const count of share(run, columns === 6 ? 3 : 2))
        out.push(...Array<number>(count).fill(columns / count));
  }
  return out;
}

/** Splits a run into rows of at most `most`, without leaving one alone in the last if it can be helped. */
function share(run: number, most: number): number[] {
  const rows: number[] = [];
  while (run > 0) {
    const take = run === most + 1 ? 2 : Math.min(run, most);
    rows.push(take);
    run -= take;
  }
  return rows;
}
