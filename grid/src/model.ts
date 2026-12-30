// What the grid needs from a sheet. Everything is synchronous, because painting a frame cannot wait on
// a round trip: the page's own calculation engine answers, and edits travel to the server from there.
// Rows and columns count from one, as in the engine and the workbook files: A1 is row 1, column 1.
import type { FindQuery } from './find';
import type { Run } from './words';

/** One cell's place. */
export interface Cell {
  row: number;
  col: number;
}

/** A rectangle of cells, both ends included, with `top <= bottom` and `left <= right`. */
export interface Range {
  top: number;
  left: number;
  bottom: number;
  right: number;
}

/** `empty` is a cell with a look but nothing in it, such as the rest of a header row. */
export type CellKind = 'number' | 'text' | 'boolean' | 'error' | 'empty';

/** Whether a cell holds something, rather than being blank or only styled. */
export const isFilled = (view: CellView | null): view is CellView =>
  view !== null && view.kind !== 'empty';

/** What a cell is for. The brand kit decides how each role looks. */
export type StyleRole =
  'input' | 'calc' | 'output' | 'link' | 'check' | 'label' | 'header' | 'total';

/** A cell as it shows. */
export interface CellView {
  /** The formatted value, such as "1,204.50". */
  text: string;
  /**
   * Shorter ways to write a plain number, from the longest to the shortest, for a column too narrow for
   * its text. A number with a format of its own has none, and shows as `###` there.
   */
  shorter?: readonly string[];
  kind: CellKind;
  /** The text piece by piece, when some of its words have a look or a link of their own. */
  words?: readonly Run[];
  /** What the number format colors this value, such as `[Red]`. It goes over the color of the style. */
  color?: string;
  role?: StyleRole;
  /** Direct formatting, over the role's. */
  style?: CellStyle;
  /**
   * The number format in effect, as an Excel code such as `#,##0.00`; `yyyy-mm-dd` for a date that has
   * none of its own. Left out, it is `General`.
   */
  format?: string;
  /** The format that the cell itself was given, as a name or a code, for a copy to take along. */
  formatName?: string;
  /** Where it leads: its own link, or the web address that it holds. Starts with `#` for a place in the workbook. */
  link?: string;
  /** The link that the cell itself was given, for a copy to take along. */
  ownLink?: string;
  /** What a formula comes to, as a person would type it, to paste it as a value. */
  value?: string;
  /** The part of a table that it is in, which gives it a look under its role and its own style. */
  table?: 'header' | 'band' | 'row' | 'total';
  /** What the sheet's rules do to it: how it looks now, and nothing that it has itself. */
  mark?: CellMark;
}

export type IconSet = 'arrows3' | 'arrows5' | 'lights3' | 'signs3' | 'flags3' | 'ratings5';

/** What conditional formats, colored choices and checkboxes do to a cell. */
export interface CellMark {
  /** Over the cell's own style. */
  style?: CellStyle;
  /** The fill of a colour scale: `part` of the way from one colour to another. */
  scale?: { from: string; to: string; part: number };
  /** A bar from one part of the cell's width to another. */
  bar?: { from: number; to: number; color: string };
  /** An icon before the text, counted from 0 for the lowest of its set. */
  icon?: { set: IconSet; at: number };
  /** The small chart that the cell's own formula draws, in place of its text. */
  spark?: CellSpark;
  /** The color of the choice that the cell holds, around its words. */
  pill?: Hue;
  /** A checkbox in place of TRUE or FALSE, and whether it is ticked. An empty cell has one too. */
  check?: boolean;
}

/** A small chart, ready to draw at any size. Colours are as in a `CellStyle`. */
export interface CellSpark {
  kind: 'line' | 'columns' | 'bar';
  /** Where each point is, from 0 at the bottom to 1 at the top. For a bar, how full it is. */
  values: readonly (number | null)[];
  /** Where columns grow from. */
  base: number;
  /** Whether there is a line at the base. */
  axis?: boolean;
  color: string;
  /** Of a line, in pixels. */
  width: number;
  /** The points that have a dot, or a column of another colour. */
  marks?: readonly (readonly [at: number, color: string])[];
  /** For those who do not see it. */
  words: string;
}

/** The colors that a choice of a list can show on. */
export type Hue =
  'gray' | 'red' | 'orange' | 'yellow' | 'green' | 'teal' | 'blue' | 'purple' | 'pink';

/** One edge of a cell. Without a colour it takes the text's. */
export interface BorderLine {
  line: 'thin' | 'medium' | 'thick' | 'dashed' | 'dotted' | 'double';
  color?: string;
}
export type Edge = 'top' | 'right' | 'bottom' | 'left';

/**
 * How a cell is drawn, in the shape of the workbook's `styles.json` and a kit's `sheet.json`. Colours
 * are names of design tokens, such as `accent`, or `#rrggbb`.
 */
export interface CellStyle {
  bold?: boolean;
  italic?: boolean;
  underline?: boolean;
  strike?: boolean;
  /** In points. */
  size?: number;
  color?: string;
  fill?: string;
  /** Without one, numbers sit on the right, text on the left and the rest in the middle. */
  align?: 'left' | 'center' | 'right' | 'fill' | 'justify';
  vertical?: 'top' | 'middle' | 'bottom';
  /** Breaks text into lines, as many as the row has room for. */
  wrap?: boolean;
  /** Steps in from the side the text sits on. */
  indent?: number;
  border?: Partial<Record<Edge, BorderLine>>;
}

/** The sizes of rows or columns: one default and the exceptions, by number. A size of 0 hides it. */
export interface AxisSizes {
  count: number;
  size: number;
  exceptions: ReadonlyMap<number, number>;
  /** The groups they are in. A closed group hides its lines, whatever their size here. */
  outline?: readonly OutlineRun[];
  /** The rows that a filter of a table hides, whose size is 0. Edits to cells go past them. */
  filtered?: readonly (readonly [from: number, to: number])[];
  /** Whether a row has the height that its contents need, and follows them. Left out where none do. */
  fits?: (index: number) => boolean;
}

/** Tells the rows that a filter hides. */
export function filteredRows(sheet: SheetSource): (row: number) => boolean {
  const runs = sheet.rows().filtered ?? [];
  return (row) => runs.some(([from, to]) => from <= row && row <= to);
}

/** The rows of these runs that go when they are deleted: a filter keeps those it hides, unless their
 * whole table goes. */
export function removableRows(
  sheet: SheetSource,
  runs: readonly { from: number; to: number }[],
): { from: number; to: number }[] {
  const tables = (sheet.tables?.() ?? []).map((table) => table.range);
  const kept = (sheet.rows().filtered ?? []).filter(
    ([a]) =>
      !tables.some(
        ({ top, bottom }) =>
          top <= a && a <= bottom && runs.some(({ from, to }) => from <= top && bottom <= to),
      ),
  );
  return runs.flatMap((run) => {
    const out = [];
    let { from } = run;
    for (const [a, b] of kept) {
      if (b < from || a > run.to) continue;
      if (a > from) out.push({ from, to: a - 1 });
      from = b + 1;
    }
    return from <= run.to ? [...out, { from, to: run.to }] : out;
  });
}

/** Rows or columns side by side at one level of the outline, from 1, the outermost, to 7. */
export interface OutlineRun {
  from: number;
  to: number;
  level: number;
  /** Closes the group that these are in at their level. */
  closed?: boolean;
}

/** A change to direct formatting: what it names is set, and null goes back to the role's. */
export type StyleChange = { [K in keyof Omit<CellStyle, 'border'>]?: CellStyle[K] | null } & {
  /** The edges it does not name stay as they are. */
  border?: Partial<Record<Edge, BorderLine | null>> | null;
};

/** A change to how cells look. What is left out stays as it is. */
export interface LookChange {
  role?: StyleRole | null;
  /** An Excel code, or the name of a format such as `currency0`, which the workbook may define. */
  format?: string | null;
  /** Null takes all direct formatting away. */
  style?: StyleChange | null;
  /** As a person types it, such as `tea.example` or `Plan!B4`. Null takes it away. */
  link?: string | null;
}

/** What a cell holds, as typed: `=B4*2`, `1200`, `Revenue`, or an empty string to clear it. */
export interface CellInput extends Cell {
  input: string;
  /** The text piece by piece, without its `'`, when some words have a look of their own. Left out, none has. */
  words?: readonly Run[];
}

export type SheetEdit =
  /** Types into cells. `fill` says they came from filling `source`, so a fill run can stay one line. */
  | { type: 'set'; cells: CellInput[]; fill?: { source: Range; target: Range } }
  /**
   * Makes each range one cell, which keeps what its first cell holds and how it looks. The others are
   * emptied, and merged cells that a range touches are split first.
   */
  | { type: 'merge'; ranges: Range[] }
  /** Splits every merged cell that the ranges touch. What it holds stays in the first cell. */
  | { type: 'unmerge'; ranges: Range[] }
  /** Empties every cell of the ranges. */
  | { type: 'clear'; ranges: Range[] }
  /** Cut and paste: the cells move, and formulas that read them follow. */
  | { type: 'move'; from: Range; to: Cell }
  /** With `all`, also in the rows that a filter hides, for cells that are pasted there too. */
  | ({ type: 'look'; ranges: Range[]; all?: boolean } & LookChange)
  /** New rows or columns before the one at `at`. Formulas that read the ones after it follow. */
  | { type: 'insert'; axis: 'row' | 'col'; at: number; count: number }
  /** Takes rows or columns away, both ends included. */
  | { type: 'remove'; axis: 'row' | 'col'; from: number; to: number }
  /** Without a size, rows have the height of their contents again. */
  | { type: 'resize'; axis: 'row' | 'col'; from: number; to: number; size: number | null }
  /** Hides rows or columns, or shows them again in the size they had. */
  | { type: 'hide'; axis: 'row' | 'col'; from: number; to: number; hidden: boolean }
  /** Puts a conditional format in the place of the one at `at`, or before it with `add`. Null takes it away. */
  | { type: 'rule'; at: number; rule: Pick<SheetRule, 'range' | 'rule'> | null; add?: boolean }
  /** Moves a conditional format to another place in the list. */
  | { type: 'rank'; from: number; to: number }
  /**
   * Says what cells accept, in place of what they had, or lets them take anything with null. `at` is the
   * place of the one that this was. Formulas are written for the first cell of the first range.
   */
  | { type: 'limit'; at?: number; ranges: Range[]; limit: Limit | null }
  /**
   * Copies conditional formats and what cells accept, along with the cells that are pasted. `sheet` has
   * them when it is another one, and `rows` are those that came along when a filter hides some.
   */
  | {
      type: 'carry';
      from: Range;
      to: Range;
      rows?: number[];
      /** Other blocks that go at the same time, each read as it was before. */
      more?: { from: Range; to: Range; rows?: number[] }[];
      sheet?: string;
      /** Leaves the rows of `to` alone that a filter hides. */
      seen?: boolean;
      /** Only what cells look like, and not what they accept. */
      look?: boolean;
    }
  /** Makes a table of cells. Without `headers`, a row for them is put above. */
  | { type: 'table'; range: Range; headers: boolean }
  /** Changes a table. What is left out stays. */
  | ({ type: 'retable'; table: string } & Partial<
      Pick<SheetTable, 'name' | 'range' | 'totals' | 'banded'>
    >)
  /**
   * Chooses which rows of a table show by one of its columns. Without a filter all of them do, and
   * without a column that is so for every column.
   */
  | { type: 'filter'; table: string; column?: string; filter?: Omit<TableFilter, 'column'> }
  /** Puts the rows of a table in the order of a column. */
  | { type: 'sort'; table: string; column: string; descending: boolean }
  /** Puts the rows of plain cells in the order of a column of the sheet. */
  | { type: 'sortCells'; range: Range; col: number; descending: boolean }
  /** Leaves the cells of a table, which is one no more. What read it by name reads the same cells. */
  | { type: 'untable'; table: string }
  /** Puts rows or columns at these levels of the outline. Level 0 is outside every group. */
  | { type: 'outline'; axis: 'row' | 'col'; runs: OutlineRun[] }
  /** Keeps the first rows and columns in sight while the rest scrolls. With none, all of it scrolls. */
  | { type: 'freeze'; rows: number; cols: number }
  /** Makes a chart of cells and puts it beside them. Of a single cell, it takes those around it. */
  /** Any `more` blocks go in it too. */
  | { type: 'chart'; range: Range; more?: Range[]; kind: ChartKind }
  /** Makes a small chart of each row of numbers, in the cells beside them. */
  | { type: 'sparks'; range: Range; kind: 'line' | 'column' | 'winloss' }
  /** Changes how a chart that floats looks, or which cells it draws. */
  | { type: 'rechart'; float: string; to: ChartChange }
  /** Puts a chart that was copied on the sheet, as `floatFile` gave it. */
  | { type: 'putChart'; chart: unknown; cell: Cell }
  /** Moves something that floats over the cells, or gives it another size. */
  | ({ type: 'place'; float: string } & Placed)
  /** Takes something that floats away from the sheet. */
  | { type: 'lift'; float: string };

/** The kinds of chart, as the files name them. */
export type ChartKind =
  | 'column'
  | 'column-stacked'
  | 'column-stacked-100'
  | 'bar'
  | 'bar-stacked'
  | 'bar-stacked-100'
  | 'line'
  | 'area'
  | 'area-stacked'
  | 'combo'
  | 'scatter'
  | 'pie'
  | 'doughnut'
  | 'waterfall';

/** What of a chart changes. What is left out stays. */
export interface ChartChange {
  kind?: ChartKind;
  /** Without any words, it has none. */
  title?: string;
  /** Of one series, counted from 0. Null for the kit's. */
  color?: { series: number; color: string | null };
  /** Whether the values are written beside what is drawn. */
  labels?: boolean;
  /** The cells it draws instead, on the sheet that it is on. */
  range?: Range;
  /** Other blocks of cells that it draws beside `range`. */
  more?: Range[];
  /** How a series is drawn, counted from 0, and whether it has a scale of its own on the right. */
  series?: { at: number; as?: SeriesKind; right?: boolean };
  /** Makes the series of the rows where they were of the columns, and the other way around. */
  flip?: boolean;
  /** Of one slice of a pie, counted from 0. Null for the kit's. */
  slice?: { at: number; color: string | null };
  legend?: 'automatic' | 'none' | 'top' | 'right' | 'bottom';
  /** Whether a bar of a waterfall, counted from 0, is a total and not a step. */
  total?: { at: number; on: boolean };
  /** The direction that is good. With `none`, columns have one color again. */
  good?: 'up' | 'down' | 'none';
  /** An end that is null is the chart's to choose. */
  axis?: {
    which: 'category' | 'value' | 'right';
    title?: string;
    min?: number | null;
    max?: number | null;
  };
}

/** What a series of a combo chart is drawn as. */
export type SeriesKind = 'column' | 'line' | 'area';

export interface ChartAxis {
  title: string | null;
  min: number | null;
  max: number | null;
}

/** What a chart is made of, beside its picture. */
export interface ChartInfo {
  kind: ChartKind;
  title: string | null;
  /** Whether all of its values show, and whether some do. */
  labels: boolean;
  someLabels?: boolean;
  series: readonly {
    name: string;
    color: string | null;
    /** Of a combo chart. */
    as?: SeriesKind;
    /** Whether it has a scale of its own on the right. */
    right?: boolean;
  }[];
  /** The slices of a pie with a color of their own, by their place from 1. */
  slices?: Readonly<Record<string, string>>;
  /** The bars of a waterfall by their names. Left out when there are very many. */
  steps?: readonly { name: string; total: boolean }[];
  /** The direction that is good. A waterfall without one takes up, and columns have one color. */
  good?: 'up' | 'down';
  /** Without one, the look of the workbook says where it is. */
  legend?: 'none' | 'top' | 'right' | 'bottom';
  category?: ChartAxis;
  value?: ChartAxis;
  right?: ChartAxis;
  /** Whether the values are read as percentages, where 1 is 100%. */
  percent?: boolean;
  /** The cells it draws, with its names. Null when they are gone. */
  /** `parts` are the blocks it draws, when they stand apart. */
  reads: { sheet: string; range: Range; parts?: readonly Range[] } | null;
}

/** Where something floats: the cell its top left corner is on, and its size in pixels. */
export interface Placed {
  cell: Cell;
  width: number;
  height: number;
}

/** Something that floats over the cells, such as a chart. The page draws what is in it. */
export interface Float extends Placed {
  id: string;
  /** What it is called for assistive technology. */
  label: string;
  /** Null for a chart that cannot be read. */
  chart?: ChartInfo | null;
}

/** What changed. Leave `ranges` out when anything may have. */
export interface SheetChange {
  ranges?: Range[];
}

/** A name that formulas can use, such as a named range or a table. */
export interface SheetName {
  name: string;
  /** What it stands for, in a few words, such as `Inputs!B4`. */
  refersTo?: string;
  /** Its cells, when they are on this sheet. */
  range?: Range | null;
}

/** What the numbers in a selection come to, as text in the sheet's own formats. */
export interface Summary {
  /** How many cells hold something. */
  count: number;
  /** The rest, when any of them are numbers. Days are none, as they do not add up. */
  numbers?: { sum: string; average: string; min: string; max: string };
  /** When all the numbers are days. */
  days?: { first: string; last: string };
}

export type RuleOp =
  | 'between'
  | 'notBetween'
  | 'equal'
  | 'notEqual'
  | 'greater'
  | 'less'
  | 'greaterOrEqual'
  | 'lessOrEqual';

/** When and how cells look different, as the workbook files have it, with the style spelled out. */
export type Rule =
  | { rule: 'cell'; op: RuleOp; value: number | string; to?: number | string; style: CellStyle }
  | { rule: 'formula'; formula: string; style: CellStyle }
  | { rule: 'colorScale'; stops: RuleStop[] }
  | { rule: 'dataBar'; color: string }
  | { rule: 'icons'; set: IconSet; reverse?: boolean };

export interface RuleStop {
  at: 'min' | 'max' | number | { percentile: number };
  color: string;
}

/** A conditional format of a sheet. Its formulas are written for the first cell of the range. */
export interface SheetRule {
  /** Its place in the sheet's list, which has gaps where a rule cannot be read. */
  at: number;
  range: Range;
  rule: Rule;
}

/** What a cell accepts, as the workbook files have it. */
export type Limit = (
  | {
      type: 'list';
      values?: (string | number)[];
      source?: string;
      /** The choices that show on a color. */
      colors?: Readonly<Record<string, Hue>>;
    }
  | { type: 'checkbox' }
  | {
      type: 'integer' | 'decimal' | 'date' | 'textLength';
      op: RuleOp;
      value: number | string;
      to?: number | string;
    }
  | { type: 'formula'; formula: string }
) & {
  /** What a person is told who types something else. */
  message?: string;
  /** False for a cell that has to hold something. */
  allowBlank?: boolean;
};

/** The data validation of some cells. Its formulas are written for the first cell of the range. */
export interface SheetLimit {
  /** Its place in the sheet's list, which has gaps where one cannot be read. */
  at: number;
  range: Range;
  limit: Limit;
  /** What it lets in, such as `a whole number between 0 and 24`. */
  words: string;
}

/** A structured table: a row of headers, the rows under it, and maybe a row of totals. */
export interface SheetTable {
  id: string;
  /** What formulas call it, as in `Trips[Fare]`. */
  name: string;
  /** All of it, with the headers and the totals. */
  range: Range;
  columns: readonly string[];
  totals: boolean;
  /** Whether every other row is shaded. */
  banded: boolean;
  /** What chooses the rows that show. The rows that it hides have no height. */
  filters: readonly TableFilter[];
}

/** A value to compare with. An empty text stands for empty cells. */
export type FilterValue = number | string | boolean | { date: string };

export interface TableFilter {
  column: string;
  op: RuleOp;
  /** Any of a list, for `equal`; none of them, for `notEqual`. */
  value: FilterValue | FilterValue[];
  /** The upper end, for `between` and `notBetween`. */
  to?: FilterValue;
}

/** What a column of a table holds, for the menu of its header. */
export interface ColumnValues {
  /** Each value once, in order, of the rows that the other columns' filters let show. */
  values: { text: string; value: FilterValue; on: boolean }[];
  /** Whether there are more values than the list has. */
  more: boolean;
  /** How many of those the column's own filter lets show. */
  moreOn: number;
  kind: 'number' | 'date' | 'text';
  /** The column's own filter. */
  filter: TableFilter | null;
  /** What that filter names and `values` leaves out. */
  unlisted: FilterValue[];
}

/** One entry of the list that a cell takes its value from. */
export interface Choice {
  /** As the list shows it. */
  text: string;
  /** As a person would type it. */
  input: string;
  color?: Hue;
}

/** One sheet, as the grid reads and edits it. */
/** A sheet as it is printed. */
export interface Printed {
  pages: readonly string[];
  /** Whether the pages are wider than high. */
  wide: boolean;
  /** How many rows are too many to print at once, and left out. */
  left: number;
}

/** A day or a time in a cell. */
export interface Moment {
  /** As it shows. Null when typing just that would give another one, as with a month alone. */
  text: string | null;
}

export interface SheetSource {
  readonly name: string;
  /** What tells it from the other sheets, for cells that are copied from one to another. */
  readonly id?: string;
  rows(): AxisSizes;
  cols(): AxisSizes;
  /** How many rows and columns stay in place while the rest scrolls. */
  frozen(): { rows: number; cols: number };
  /** The merged cells, which never overlap. The same array until they change. */
  merges?(): readonly Range[];
  /** What floats over the cells, the last one on top. */
  floats?(): readonly Float[];
  /** All of a chart that floats, for `putChart`. Without it, charts cannot be copied. */
  floatFile?(id: string): unknown;
  /** Whether lines are drawn between the cells. Left out, they are. */
  gridlines?(): boolean;
  /** The cell as it shows, or null for an empty one with no look of its own. Called for every visible cell of every frame. */
  cell(row: number, col: number): CellView | null;
  /** The cell as typed; an empty string for an empty cell. */
  input(row: number, col: number): string;
  /** A day or a time in a cell, for replacing a part of what it shows. Null for any other cell. */
  moment?(cell: Cell): Moment | null;
  /** The input for a cell with a day or a time once this is typed there. Null when that is neither. */
  momentTyped?(cell: Cell, text: string): string | null;
  /** The smallest range holding every cell with content, or null for an empty sheet. */
  used(): Range | null;
  /** The range a name stands for on this sheet, so the grid can show it while a formula is edited. */
  resolveName?(name: string): Range | null;
  /** The names a formula on this sheet can use, to offer them while one is typed. */
  names?(): readonly SheetName[];
  /** What the cells of the ranges come to; a cell in two of them counts once. */
  summary?(ranges: readonly Range[]): Summary;
  /** What a cell would show in some number formats, given by their codes, or an example of each. */
  /** The sheet on paper, or only a part of it. Each page is an SVG. */
  printed?(range?: Range): Printed | null;
  examples?(cell: Cell, codes: readonly string[], own?: boolean): readonly string[];
  /** Every cell that matches, row by row. Left out, the grid looks through the cells itself. */
  find?(query: FindQuery): readonly Cell[];
  /** The conditional formats, the first of which wins where two disagree. Left out, there can be none. */
  rules?(): readonly SheetRule[];
  /** What cells accept: at most one for each cell. Left out, every cell takes anything. */
  limits?(): readonly SheetLimit[];
  /** The tables, which never overlap. Left out, there can be none. */
  tables?(): readonly SheetTable[];
  /** What can be chosen in a cell whose limit is a list, or in the total row of a table. */
  choices?(cell: Cell): readonly Choice[];
  /** What a table's column holds. With this, headers of tables have a button for their menu. */
  /** With `words`, only the values that show them. */
  column?(table: string, column: string, words?: string): ColumnValues | null;
  /** What is typed in a cell, as the formula it stands for when it is one without a `=`, such as `+A1*2`. */
  entered?(cell: Cell, input: string): string;
  /** Why a cell does not take what is typed in it, in words for the person, or null when it does. */
  refusal?(cell: Cell, input: string): string | null;
  /** Applies the edits as one step that undo takes back whole. False when they are refused. */
  apply(edits: SheetEdit[]): boolean | void;
  undo(): void;
  redo(): void;
  subscribe(listener: (change: SheetChange) => void): () => void;
}

export interface Header {
  table: SheetTable;
  column: string;
  /** Whether the column has a filter. */
  filtered: boolean;
}

/** The column of a table that a cell is the header of, when headers have a menu here. */
export function headerAt(sheet: SheetSource, { row, col }: Cell): Header | null {
  if (!sheet.column) return null;
  const on = ({ range }: SheetTable) =>
    row === range.top && range.left <= col && col <= range.right;
  const table = sheet.tables?.().find(on);
  const column = table?.columns[col - table.range.left];
  if (!table || column === undefined) return null;
  const own = column.toLowerCase();
  return { table, column, filtered: table.filters.some((f) => f.column.toLowerCase() === own) };
}

/** Whether a cell is in the total row of a table. */
export const inTotals = (sheet: SheetSource, { row, col }: Cell): boolean =>
  !!sheet
    .tables?.()
    .some(
      ({ totals, range }) =>
        totals && row === range.bottom && range.left <= col && col <= range.right,
    );
