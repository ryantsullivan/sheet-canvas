import type { AxisSizes } from './model';
import { groupsOf, type Group } from './outline';

/**
 * Where each row or column starts. Only the ones with a size of their own are stored, so a million rows
 * cost nothing until they are resized, and every lookup is a binary search over the exceptions.
 */
export class Axis {
  readonly count: number;
  readonly size: number;
  /** Numbers with their own size, in order, and how far they push everything after them. */
  private readonly at: number[];
  private readonly shift: number[];
  private readonly own: ReadonlyMap<number, number>;
  readonly total: number;
  /** The groups of rows or columns that can be seen, the outer ones first. */
  readonly groups: readonly Group[];
  /** How many levels the outline has. */
  readonly depth: number;

  constructor({ count, size, exceptions, outline = [] }: AxisSizes) {
    this.count = count;
    this.size = size;
    this.groups = groupsOf(outline);
    this.depth = outline.reduce((most, run) => Math.max(most, run.level), 0);
    const closed = this.groups.filter((g) => g.closed);
    if (closed.length) {
      const own = new Map(exceptions);
      for (const { from, to } of closed)
        for (let i = from; i <= Math.min(to, count); i++) own.set(i, 0);
      exceptions = own;
    }
    this.own = exceptions;
    this.at = [...exceptions.keys()].filter((i) => i >= 1 && i <= count).sort((a, b) => a - b);
    let sum = 0;
    this.shift = this.at.map((i) => (sum += exceptions.get(i)! - size));
    this.total = count * size + sum;
  }

  sizeOf(index: number): number {
    return this.own.get(index) ?? this.size;
  }

  /** Whether a closed group hides it. */
  isClosed(index: number): boolean {
    return this.groups.some((g) => g.closed && index >= g.from && index <= g.to);
  }

  /** Where the button of a group is: at what follows it, or before it at the end of the sheet. */
  buttonOf({ from, to }: Group): number | null {
    return this.visible(to + 1, 1) ?? this.visible(from - 1, -1);
  }

  /** The distance from the start of the first to the start of `index`. */
  start(index: number): number {
    let lo = 0;
    let hi = this.at.length;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if (this.at[mid]! < index) lo = mid + 1;
      else hi = mid;
    }
    return (index - 1) * this.size + (lo ? this.shift[lo - 1]! : 0);
  }

  end(index: number): number {
    return this.start(index) + this.sizeOf(index);
  }

  /** The one that covers a distance, kept within the axis. Hidden ones are never returned. */
  indexAt(offset: number): number {
    if (offset <= 0) return this.visible(1, 1) ?? 1;
    if (offset >= this.total) return this.visible(this.count, -1) ?? this.count;
    let lo = 1;
    let hi = this.count;
    while (lo < hi) {
      const mid = (lo + hi + 1) >> 1;
      if (this.start(mid) <= offset) lo = mid;
      else hi = mid - 1;
    }
    return lo;
  }

  /** The first one that is not hidden, from `index` on in a direction; null past the end. */
  visible(index: number, step: 1 | -1): number | null {
    let i = index;
    while (i >= 1 && i <= this.count && this.sizeOf(i) === 0) i += step;
    return i >= 1 && i <= this.count ? i : null;
  }

  /** `by` visible steps away, stopping at the last one there is. */
  step(index: number, by: number): number {
    const dir = by < 0 ? -1 : 1;
    let at = index;
    for (let left = Math.abs(by); left > 0; left--) {
      const next = this.visible(at + dir, dir);
      if (next === null) break;
      at = next;
    }
    return at;
  }
}
