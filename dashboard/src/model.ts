// What a dashboard shows, as `crates/sheet-live/src/board.rs` writes it, and what the view needs from
// an open workbook to show it.
import type { CellSpark } from '@sheet-canvas/grid/marks';

export type Theme = 'light' | 'dark';

/** Words, and the cell they come from. */
export interface Said {
  text: string;
  cell?: string;
  /** Why the words cannot be shown. */
  problem?: string;
}

export interface Order {
  column: string;
  descending?: boolean;
}

/** What a person asked of the tables, which is not part of the workbook. */
export interface Asked {
  /** The order of a table, by its tile. */
  sorts?: Readonly<Record<string, Order>>;
  /** The tables that show all their rows. */
  all?: readonly string[];
}

/** What to explain: the figures of a tile as the person has it, or the one of a cell. */
export type Explained = { tile: string; asked: Asked } | { cell: string };

export interface FilterView {
  /** The cell it writes, which names the filter as well. */
  cell: string;
  label: string;
  control: 'choice' | 'dates' | 'toggle';
  /** The option chosen or `All`, `TRUE` or `FALSE`, or the first day as `2027-01-31`. */
  value: string;
  /** The last day. */
  to?: string;
  /** Without `All`. */
  options?: readonly string[];
  /** The first and last day in the filtered column. */
  span?: readonly [string, string];
  /** How many options there are beside those listed. */
  more?: number;
  problem?: string;
}

/** An input cell that a person tries other values in, as `crates/sheet-live/src/controls.rs` has it. */
export interface ControlView {
  /** The cell it writes, which names the control as well. */
  cell: string;
  label: string;
  control: 'slider' | 'number' | 'choice' | 'toggle';
  /** As the cell shows it, or `TRUE` or `FALSE`. */
  value: string;
  number?: number;
  min?: number;
  max?: number;
  step?: number;
  options?: readonly string[];
  /** How many more options there are. */
  more?: number;
  /** What Reset puts back, as the cell would show it. */
  start?: string;
  start_number?: number;
  /** Whether it stands at something other than its start. */
  changed: boolean;
  /** Its cell cannot be set, as when it holds a formula. */
  fixed?: boolean;
  problem?: string;
}

/** A scenario that the controls can show. */
export interface PresetView {
  name: string;
  note?: string;
  /** Whether every control stands where it puts them. */
  on: boolean;
  /** What it sets, by the cells of the controls. */
  values: readonly (readonly [cell: string, value: FilterValue])[];
  /** Why it cannot be used. */
  problem?: string;
}

export interface Compared {
  text: string;
  label: string;
  /** The other value, as its cell shows it. */
  other: string;
  way: 'up' | 'down' | 'same';
  /** Null when a change is neither good nor bad. */
  good: boolean | null;
}

export interface ColumnView {
  name: string;
  number: boolean;
  /** The small chart in place of the text of each row, when there are any. */
  sparks?: readonly (CellSpark | null)[];
  /** The filter that a click on one of its values sets, by its cell. */
  filter?: string;
  /** The option of that filter that the value in each row is. */
  picks?: readonly (string | null)[];
}

export type Shows =
  | { type: 'kpi'; value: string | null; compare: Compared | null; trend: readonly unknown[] }
  | {
      type: 'chart';
      chart: string;
      /** The filter that a click on one of its marks sets, by its cell. */
      filter?: string;
      /** The option of that filter that each category is, in order. */
      picks?: readonly (string | null)[];
    }
  | {
      type: 'table';
      columns: readonly ColumnView[];
      rows: readonly (readonly string[])[];
      /** How many rows match the filters, shown or not. */
      total: number;
      sort: Order | null;
      /** The colours of its small charts, by their names there. */
      colors?: Readonly<Record<string, string>>;
    }
  | { type: 'note'; text: Said }
  | { type: 'unknown' };

export type TileView = Shows & {
  id: string;
  /** Of 12 columns. */
  width: number;
  /** In rows. Null for a tile as high as its words. */
  height: number | null;
  title: Said | null;
  /** The ranges behind it. */
  cells: readonly string[];
  /** Why there is nothing to show, or not all of it. */
  problem: string | null;
  waiting: boolean;
};

export interface Board {
  id: string;
  title: string;
  /** Why its own title is not there, and the sheet's name is. */
  title_problem?: string;
  subtitle: Said | null;
  takeaway: Said | null;
  filters: readonly FilterView[];
  controls: readonly ControlView[];
  presets: readonly PresetView[];
  tiles: readonly TileView[];
  problems: readonly string[];
}

/** A chart, drawn by `crates/sheet-chart`. */
export interface Drawing {
  svg: string;
  width: number;
  height: number;
  alt: string;
  title?: string;
  subtitle?: string;
  source?: string;
  entries: readonly { name: string; color: string; mark: 'box' | 'line' | 'dot' }[];
  legend: 'none' | 'top' | 'right' | 'bottom';
  spots: readonly Spot[];
  /** Whether a pointer finds the nearest spot anywhere, or has to be over one. */
  nearest: boolean;
  notes: readonly string[];
  /** How many categories are drawn and have no spot, because there are so many. */
  skipped: number;
}

/** A place to rest on: a category, a point or a slice. */
export interface Spot {
  x: number;
  y: number;
  width: number;
  height: number;
  label: string;
  index: number;
  values: readonly SpotValue[];
}

export interface SpotValue {
  entry: number;
  text: string;
  share?: string;
  at?: readonly [number, number];
  /** The color of its mark, when that is not its entry's. */
  color?: string;
}

/**
 * What sets a filter or a control. A control takes a number too, null for its start, and `keep` to make
 * what it stands at its start. A preset may give a date.
 */
export type FilterValue =
  | string
  | number
  | boolean
  | null
  | { from: string; to: string }
  | { date: string }
  | { keep: true };

/** Draws the charts of a workbook. The calls answer at once. */
export interface ChartSource {
  chart(id: string, theme: Theme, width: number, height: number): Drawing;
}

/** One dashboard of an open workbook. A call that cannot be done throws an error with a sentence. */
export interface DashboardSource extends ChartSource {
  /** Changes whenever anything that the dashboard shows may have. */
  version(): number;
  subscribe(listener: () => void): () => void;
  board(asked: Asked): Board;
  /**
   * Sets filters and controls by their cells, as one step for undo. With `more` it goes on with the last
   * step, as while a slider is dragged.
   */
  choose(values: readonly { filter: string; value: FilterValue }[], more?: boolean): void;
  /** Whether nothing that is set here lasts, so that no start can be saved. */
  passing?: boolean;
  /** A trend line, as SVG. Null when there is too little to draw. */
  spark(values: readonly unknown[], theme: Theme, width: number, height: number): string | null;
  /** The values of a tile. Left out where no file can be saved. */
  csv?(tile: string, asked: Asked): string;
}
