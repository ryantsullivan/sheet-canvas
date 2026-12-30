import { contains, intersect, isSingle, sameRange, single } from './address';
import type { Cell, Range } from './model';

/** 64 rows to a block. */
const BLOCK = 6;

/** The merged cells of a sheet. Each is one cell to the person: the first of its range holds everything. */
export class Merges {
  /** By blocks of rows, made when a place is first looked up. */
  private index: Map<number, Range[]> | null = null;

  constructor(readonly ranges: readonly Range[]) {}

  private near(row: number): readonly Range[] {
    if (!this.index) {
      this.index = new Map();
      for (const r of this.ranges)
        for (let block = r.top >> BLOCK; block <= r.bottom >> BLOCK; block++) {
          const held = this.index.get(block);
          if (held) held.push(r);
          else this.index.set(block, [r]);
        }
    }
    return this.index.get(row >> BLOCK) ?? [];
  }

  /** The merged cell that a place belongs to, or null when it is a cell of its own. */
  at({ row, col }: Cell): Range | null {
    if (!this.ranges.length) return null;
    return this.near(row).find((r) => contains(r, row, col)) ?? null;
  }

  /** The cells that act as one with this one: its merged cell, or only itself. */
  area(cell: Cell): Range {
    return this.at(cell) ?? single(cell);
  }

  /** The cell that holds what shows at a place. */
  first(cell: Cell): Cell {
    const r = this.at(cell);
    return r ? { row: r.top, col: r.left } : cell;
  }

  /** Whether a place lies under a merged cell, rather than being its first or a cell of its own. */
  covers(row: number, col: number): boolean {
    const r = this.at({ row, col });
    return !!r && (r.top !== row || r.left !== col);
  }

  /** Whether a range is one cell to the person. */
  isOne(range: Range): boolean {
    if (isSingle(range)) return true;
    const r = this.at({ row: range.top, col: range.left });
    return !!r && sameRange(r, range);
  }

  /** Those that a range touches, to look places up in it quickly. */
  touching(range: Range): Merges {
    if (!this.ranges.length) return this;
    return new Merges(this.ranges.filter((r) => intersect(r, range)));
  }

  /** Stretches a range until it cuts no merged cell in two. */
  grow(range: Range): Range {
    let grown = range;
    for (let again = this.ranges.length > 0; again;) {
      again = false;
      for (const r of this.ranges) {
        if (!intersect(r, grown)) continue;
        const next = {
          top: Math.min(r.top, grown.top),
          left: Math.min(r.left, grown.left),
          bottom: Math.max(r.bottom, grown.bottom),
          right: Math.max(r.right, grown.right),
        };
        if (sameRange(next, grown)) continue;
        grown = next;
        again = true;
      }
    }
    return grown;
  }
}
