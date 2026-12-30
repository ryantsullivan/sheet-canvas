// How a figure came to be, as `crates/sheet-live/src/explain.rs` writes it, and what the panel needs
// from an open workbook to show it.
import type { Asked } from '@sheet-canvas/dashboard';
import type { TypedOver } from './typedOver';

/** A cell or a range, by where it is, what it is called and what it shows. */
export interface Cited {
  /** `Plan!B4` */
  address: string;
  /** Its defined name. */
  name?: string;
  /** The text beside it. */
  label?: string;
  /** The header above it. */
  column?: string;
  /** For a range, cell by cell while there are few. An empty text is a value that does not show. */
  shows?: readonly string[];
  /** For a range, how many of its cells hold something. */
  filled?: number;
}

/** A cell by its sheet, row and column, which stay when its address changes. */
export type Spot = readonly [sheet: string, row: string, col: string];

/** Where an error began, why, and what to do about it. */
export interface ErrorFrom extends Cited {
  formula?: string;
  why: string;
  detail?: string;
  /** `instead` is the formula with a misspelled name put right. */
  fix?: { how: string; instead?: { name: string; formula: string } };
}

export interface Explanation {
  cell: Cited;
  kind: 'formula' | 'typed' | 'filled' | 'result' | 'blank';
  formula?: string;
  /** The formula with the values in place of the cells it reads. */
  withValues?: string;
  reads?: readonly Cited[];
  /** The typed values it rests on in the end, nearest first. */
  inputs?: readonly (Cited & { source?: string })[];
  moreInputs?: number;
  /** For a typed value, where the workbook says it comes from. */
  source?: string;
  /** Where the error that the cell shows began. */
  error?: ErrorFrom;
  /** How many formulas read it. */
  readBy: number;
  feeds?: readonly Cited[];
  moreFeeds?: number;
  notes?: readonly string[];
  notCalculated?: string;
  /** The cell itself, wherever it goes. */
  spot: Spot;
}

export interface Figure {
  cell: string;
  name: string;
  shows: string;
}

/** The figures on a tile. */
export interface Figures {
  title?: string;
  /** The cell of the one value that the tile is about. */
  main?: string;
  /** What the tile shows of it. */
  shows?: string;
  groups: readonly { name: string; figures: readonly Figure[]; more?: number }[];
}

/** Explains the figures of a workbook. A call that cannot be done throws an error with a sentence. */
export interface ExplainSource {
  /** Changes whenever an explanation may have. */
  version(): number;
  subscribe(listener: () => void): () => void;
  /** With `spot`, the cell that was at `cell` when it was first explained. */
  explain(cell: string, spot?: Spot): Explanation;
  figures(sheet: string, tile: string, asked: Asked): Figures;
  /** The values that stand where a formula was. It reads the whole workbook. */
  typedOver(): readonly TypedOver[];
}

/** What the panel explains: a cell, or the figures of a tile. */
export type Step =
  /** `name` is what the figure was called where the person came from. */
  | { cell: string; name?: string }
  | { sheet: string; tile: string; asked: Asked; /** Another number each time. */ request: number };

/** What a cell or range is called: its own name, or the texts around it. */
export const nameOf = ({ name, label, column, address }: Cited): string =>
  name ?? ([label, column].filter(Boolean).join(', ') || address);

/** What it shows, in few words. */
export function valueOf({ shows = [], filled }: Cited): string {
  if (filled === undefined) return shows.length ? shows[0] || 'Shows nothing' : 'Empty';
  return filled === 1 ? '1 filled cell' : `${filled.toLocaleString()} filled cells`;
}

/** What an error is in plain words, by the code that the cell shows. */
export const titleOf = (code: string): string => TITLES[code] ?? 'This formula has an error';

const TITLES: Readonly<Record<string, string>> = {
  '#DIV/0!': 'Divided by zero',
  '#VALUE!': 'Wrong kind of value',
  '#REF!': 'Cells are missing',
  '#NAME?': 'Name not found',
  '#NUM!': 'Number out of reach',
  '#N/A': 'Nothing found',
  '#SPILL!': 'No room for the results',
  '#CIRC!': 'Goes around in a circle',
  '#UNSUPPORTED!': 'Cannot be calculated here',
  '#ERROR!': 'Cannot be read',
};
