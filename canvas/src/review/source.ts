// What the page needs from a workbook to show suggestions and comments, and to act on them. The live
// workbook answers it from `crates/sheet-live/src/page/review.rs`.
import type { Cell, Range } from '@sheet-canvas/grid';

export interface Author {
  name: string;
  claude: boolean;
}

/** A cell before and after, as a person would type it. */
export interface CellChange {
  row: number;
  col: number;
  /** Its address without the sheet, such as "B4". */
  at: string;
  before: string;
  after: string;
  /** Only how the cell looks is another one. */
  look: boolean;
  /** What of that, in words such as "bold". */
  looks?: string[];
}

export interface Change {
  /** Names the change within its suggestion. */
  key: string;
  /** The place it changes, as a person reads it. */
  place: string;
  /** Why it can no longer be taken. */
  stale?: string;
  /** For cells: where they are, the first few of them, and how many more there are. */
  sheet?: string;
  ranges?: Range[];
  cells?: CellChange[];
  more?: number;
  /** The cells with new content, up to some hundreds: row, column, what it shows, whether a number. */
  drawn?: [row: number, col: number, text: string, number: boolean][];
  /** It is taken or left as one, as `ranges` only say where it is: rows that move, or a sorted table. */
  whole?: boolean;
  /** For a new sheet or new rows: how many cells they have. */
  adds?: number;
  /** For deleted rows, columns or a sheet: how many cells go with them. */
  removes?: number;
  /** For anything else: its words before and after, or what happens to it. */
  before?: string | null;
  after?: string | null;
  what?: string;
  title?: string | null;
}

export interface Suggestion {
  id: string;
  author: Author;
  createdAt: string;
  reason: string;
  batch: string | null;
  changes: Change[];
}

/** One place that a thread is on. Without a range, its cells are gone. */
export interface Spot {
  name: string;
  sheet?: string;
  range?: Range;
}

export interface Comment {
  id: string;
  author: Author;
  body: string;
  createdAt: string;
  toClaude: boolean;
}

export interface Thread {
  id: string;
  resolved: boolean;
  /** Whether it waits for Claude. */
  waits: boolean;
  /** None for a thread on the whole workbook. */
  spots: Spot[];
  comments: Comment[];
}

/** How Claude's changes land. */
export type Mode = 'auto' | 'suggest' | 'direct';

export interface ReviewState {
  /** Another number after every change to the workbook, for numbers that depend on all of it. */
  version: number;
  mode: Mode;
  suggestions: readonly Suggestion[];
  threads: readonly Thread[];
}

/** Cells of a sheet, by its id. */
export interface On {
  sheet: string;
  range: Range;
}

/** Cells by the ids of the rows and columns at their corners, which stay with them when others move. */
export interface Pin {
  sheet: string;
  /** A row and a column. */
  from: [string, string];
  to: [string, string];
  /** How many rows and columns there are. */
  size: [number, number];
}

/** A suggestion, one change of it, or those of its cells that are in a range. */
export interface Pick {
  id: string;
  key?: string;
  range?: On;
}

export interface Moved {
  name: string;
  before: string;
  after: string;
}

/** What suggestions do to the numbers. */
export interface Impact {
  /** The watched outputs that move, of how many there are. */
  watched: Moved[];
  of: number;
  /** With nothing watched, the outputs that move. */
  outputs: Moved[];
  /** With no output that moves, the first totals or results that do, and how many formulas change. */
  results: { first: Moved[]; count: number };
  /** Checks that would start to fail, and cells that would start to show an error. */
  checks: Named;
  errors: Named;
  /** Why the numbers could not be calculated. */
  problem: string | null;
  /** How many changes would be taken, and why the others would stay for now. */
  takes: number;
  stay: string[];
}
export interface Named {
  first: string[];
  count: number;
}

export interface Settled {
  /** How many changes were taken or left. */
  done: number;
  /** Those that stay, and why. */
  skipped: { id: string; why: string }[];
  moved: Moved[];
}

/** What a suggestion would do to one cell. */
export interface SuggestedCell extends CellChange {
  id: string;
  key: string;
  reason: string;
  author: Author;
  stale: string | null;
}

export type Say =
  | { type: 'start'; on: Pin[]; text: string; toClaude: boolean }
  | { type: 'reply'; id: string; text: string }
  | { type: 'resolve'; id: string; resolved: boolean };

/** What the page asks. Null when it could not be done; the workbook's state then says why. */
export interface ReviewSource {
  at(sheet: string, cell: Cell): SuggestedCell[];
  /** Calculates a copy of the workbook, so it takes longer than the others. */
  impact(picks: Pick[]): Impact | null;
  /** One step for undo. */
  settle(picks: Pick[], take: boolean): Settled | null;
  /** Keeps hold of cells for a comment that is still being written. */
  pin(on: On[]): Pin[] | null;
  /** Gives the thread's id. */
  say(say: Say): string | null;
  setMode(mode: Mode): void;
}
