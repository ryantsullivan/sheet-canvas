import { intersect, single } from './address';
import type { Axis } from './axis';
import type { Cell, Range } from './model';
import type { Group } from './outline';

/** The letters of the columns are in a strip this high. */
const LETTERS = 24;
/** The room for one level of the outline beside the headers. */
export const LANE = 18;
/** How close to a header's edge the pointer must be to resize it. */
const GRIP = 4;

export interface Rect {
  x: number;
  y: number;
  width: number;
  height: number;
}

/** One of the up to four parts of the grid that scroll differently because of frozen rows and columns. */
export interface Pane extends Rect {
  /** The cells in view, or null when the pane is empty. */
  cells: Range | null;
  /** What to take from a place on the sheet to get a place on the screen. */
  dx: number;
  dy: number;
}

export type Hit =
  | { zone: 'cell'; cell: Cell }
  | { zone: 'corner'; cell: Cell }
  | { zone: 'row' | 'col'; cell: Cell; resize: number | null }
  /** Beside the headers, on the button of a group, on that of a level, or on neither. */
  | { zone: 'outline'; axis: 'row' | 'col'; cell: Cell; group?: Group; level?: number };

/** Turns places on the sheet into places on the screen, and back, for one size and scroll position. */
export class Viewport {
  /** Everything before the cells: the outline, when there is one, and the numbers and letters. */
  readonly headerWidth: number;
  readonly headerHeight: number;
  /** The part of it that the outline takes. */
  readonly outline: { width: number; height: number };
  /** Where the scrolling part begins. */
  readonly left: number;
  readonly top: number;
  readonly panes: Pane[];
  /** The scrolling pane. */
  readonly main: Pane;

  constructor(
    readonly rows: Axis,
    readonly cols: Axis,
    readonly frozen: { rows: number; cols: number },
    readonly width: number,
    readonly height: number,
    readonly scrollX: number,
    readonly scrollY: number,
  ) {
    // One more than there are levels, as the lines in no group have a button too.
    const lanes = ({ depth }: Axis) => (depth ? (depth + 1) * LANE : 0);
    this.outline = { width: lanes(rows), height: lanes(cols) };
    this.headerHeight = this.outline.height + LETTERS;
    const inFrozen = rows.start(frozen.rows + 1);
    const lastRow = rows.indexAt(scrollY + Math.max(height, this.headerHeight) - this.headerHeight);
    // Wide enough for the longest number in sight, and steady while the count of digits is.
    this.headerWidth = this.outline.width + 16 + 8 * Math.max(3, String(lastRow).length);
    this.left = this.headerWidth + cols.start(frozen.cols + 1);
    this.top = this.headerHeight + inFrozen;
    const xs = this.strips(cols, frozen.cols, this.headerWidth, this.left, width, scrollX);
    const ys = this.strips(rows, frozen.rows, this.headerHeight, this.top, height, scrollY);
    this.panes = ys.flatMap((y) =>
      xs.map((x) => ({
        x: x.at,
        y: y.at,
        width: x.size,
        height: y.size,
        dx: x.shift,
        dy: y.shift,
        cells:
          x.size > 0 && y.size > 0 && x.to >= x.from && y.to >= y.from
            ? { top: y.from, bottom: y.to, left: x.from, right: x.to }
            : null,
      })),
    );
    this.main = this.panes[this.panes.length - 1]!;
  }

  private strips(
    axis: Axis,
    frozen: number,
    header: number,
    edge: number,
    size: number,
    scroll: number,
  ) {
    const moving = {
      at: Math.min(edge, size),
      size: Math.max(0, size - edge),
      shift: scroll - header,
      from: axis.indexAt(scroll + edge - header),
      to: axis.indexAt(scroll + Math.max(size - header, 0) - 0.01),
    };
    if (frozen >= axis.count) moving.to = moving.from - 1;
    if (!frozen) return [moving];
    const still = {
      at: header,
      size: Math.max(0, Math.min(edge, size) - header),
      shift: -header,
      from: 1,
      to: Math.min(frozen, axis.indexAt(Math.max(0, size - header))),
    };
    return [still, moving];
  }

  /** Where a range is, measured in one pane; it may reach far outside it. */
  rectIn(pane: Pane, r: Range): Rect {
    const x = this.cols.start(r.left) - pane.dx;
    const y = this.rows.start(r.top) - pane.dy;
    return {
      x,
      y,
      width: this.cols.end(r.right) - pane.dx - x,
      height: this.rows.end(r.bottom) - pane.dy - y,
    };
  }

  private paneOf(row: number, col: number): Pane {
    const down = this.frozen.rows && row > this.frozen.rows ? 1 : 0;
    const across = this.frozen.cols && col > this.frozen.cols ? 1 : 0;
    return this.panes[down * (this.frozen.cols ? 2 : 1) + across]!;
  }

  /** Where a cell is on the screen, even when it is scrolled out of sight. */
  cellRect(cell: Cell): Rect {
    return this.rangeRect(single(cell));
  }

  /** The same for a range, measured in the pane its first cell is in. */
  rangeRect(range: Range): Rect {
    return this.rectIn(this.paneOf(range.top, range.left), range);
  }

  /** The part of a range that shows, or null when none of it does. */
  visibleRect(range: Range): Rect | null {
    let [x0, y0, x1, y1] = [Infinity, Infinity, -Infinity, -Infinity];
    for (const pane of this.panes) {
      const part = pane.cells && intersect(range, pane.cells);
      if (!part) continue;
      const r = this.rectIn(pane, part);
      x0 = Math.min(x0, Math.max(r.x, pane.x));
      y0 = Math.min(y0, Math.max(r.y, pane.y));
      x1 = Math.max(x1, Math.min(r.x + r.width, pane.x + pane.width));
      y1 = Math.max(y1, Math.min(r.y + r.height, pane.y + pane.height));
    }
    return x1 > x0 && y1 > y0 ? { x: x0, y: y0, width: x1 - x0, height: y1 - y0 } : null;
  }

  private rowAt(y: number): number {
    return this.rows.indexAt(y - this.headerHeight + (y >= this.top ? this.scrollY : 0));
  }

  private colAt(x: number): number {
    return this.cols.indexAt(x - this.headerWidth + (x >= this.left ? this.scrollX : 0));
  }

  /** The nearest cell to a point, which may be outside the grid during a drag. */
  cellAt(x: number, y: number): Cell {
    return {
      row: this.rowAt(Math.max(this.headerHeight, Math.min(y, this.height - 1))),
      col: this.colAt(Math.max(this.headerWidth, Math.min(x, this.width - 1))),
    };
  }

  hit(x: number, y: number): Hit {
    const cell = this.cellAt(x, y);
    if (x < this.outline.width || y < this.outline.height) {
      const axis = y >= this.headerHeight || (x < this.outline.width && y >= this.outline.height) ? 'row' : 'col'; // prettier-ignore
      return { zone: 'outline', axis, cell, ...this.outlineAt(axis, axis === 'row' ? x : y, axis === 'row' ? y : x) }; // prettier-ignore
    }
    const [inTop, inLeft] = [y < this.headerHeight, x < this.headerWidth];
    if (inTop && inLeft) return { zone: 'corner', cell };
    if (inTop) return { zone: 'col', cell, resize: this.grip(this.cols, cell.col, x, (col) => this.cellRect({ row: 1, col }).x) }; // prettier-ignore
    if (inLeft) return { zone: 'row', cell, resize: this.grip(this.rows, cell.row, y, (row) => this.cellRect({ row, col: 1 }).y) }; // prettier-ignore
    return { zone: 'cell', cell };
  }

  /** What is at a place in the outline of the rows or columns: how far across its lanes, and along. */
  private outlineAt(axis: 'row' | 'col', across: number, along: number) {
    const lines = axis === 'row' ? this.rows : this.cols;
    const level = Math.floor(across / LANE) + 1;
    const [strip, first] = axis === 'row' ? [this.outline.height, this.headerHeight] : [this.outline.width, this.headerWidth]; // prettier-ignore
    if (level > lines.depth + 1 || along < strip) return {};
    if (along < first) return { level };
    const at = axis === 'row' ? this.rowAt(along) : this.colAt(along);
    // With hidden lines between two groups, both have their buttons here, and the last one is on top.
    const group = lines.groups.findLast((g) => g.level === level && lines.buttonOf(g) === at);
    return group ? { group } : {};
  }

  /** The row or column whose far edge is under the pointer. */
  private grip(axis: Axis, index: number, at: number, start: (i: number) => number): number | null {
    const from = start(index);
    if (Math.abs(from + axis.sizeOf(index) - at) <= GRIP) return index;
    // Just past a hidden one, its edge is what is dragged, which brings it back.
    if (at - from < GRIP && index > 1) return axis.sizeOf(index - 1) || axis.isClosed(index - 1) ? axis.visible(index - 1, -1) : index - 1; // prettier-ignore
    return null;
  }

  /** The scroll position that brings a cell fully into sight, moving as little as possible. */
  scrollFor({ row, col }: Cell): { x: number; y: number } {
    const along = (axis: Axis, i: number, frozen: number, scroll: number, edge: number, header: number, size: number) => {
      if (i <= frozen) return scroll;
      const start = axis.start(i) - (edge - header);
      const end = axis.end(i) - (size - header);
      return start < scroll || axis.sizeOf(i) > size - edge ? start : Math.max(scroll, end);
    }; // prettier-ignore
    return {
      x: along(
        this.cols,
        col,
        this.frozen.cols,
        this.scrollX,
        this.left,
        this.headerWidth,
        this.width,
      ),
      y: along(
        this.rows,
        row,
        this.frozen.rows,
        this.scrollY,
        this.top,
        this.headerHeight,
        this.height,
      ),
    };
  }

  /** Whole rows and columns in the scrolling part: how far a page goes. */
  get page(): { rows: number; cols: number } {
    const c = this.main.cells;
    return { rows: c ? Math.max(1, c.bottom - c.top - 1) : 1, cols: c ? Math.max(1, c.right - c.left - 1) : 1 }; // prettier-ignore
  }
}
