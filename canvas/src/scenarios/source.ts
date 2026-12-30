// What the page needs from a workbook to show scenarios and to change them, to rank inputs and to find
// the one that reaches a goal. The live workbook answers it from `crates/sheet-whatif` (`overview.rs`,
// `job.rs`) and `crates/sheet-live/src/scenario.rs`.
import type { Range } from '@sheet-canvas/grid';

/** A cell, by the ids of its sheet, row and column: still the same one after others moved. */
export type Key = string;

/** A cell with what says which one it is. */
export interface CitedCell {
  key: Key;
  /** Its name, or its address. */
  cell: string;
  /** Its address, when `cell` is a name. */
  at?: string;
  /** The texts beside and above it. */
  label?: string;
  column?: string;
}

/** A row of the table: an input or an output, with its value in the workbook as it stands. */
export interface TableRow extends CitedCell {
  base: string;
  /** An output that is watched by itself, so it can be taken off the list. */
  watched?: true;
}

export interface Scenario {
  id: string;
  name: string;
  note: string | null;
  /** Why it is not calculated: values that have no place any more. */
  problems: string[];
  /** One for each input of the table, or null where the scenario leaves it as it is. */
  values: ({ text: string; typed: string } | null)[];
}

export interface ScenarioTable {
  scenarios: Scenario[];
  inputs: TableRow[];
  outputs: TableRow[];
  /** False when nobody chose the outputs. They are the last totals or results then. */
  chosen: boolean;
  /** Whether more outputs are watched than the table holds. */
  more: boolean;
  /** Why the workbook cannot be calculated. */
  problem: string | null;
}

export interface Cells {
  cells: string[];
  more?: number;
}

/** What a scenario comes to. */
export interface Outcome {
  /** For the outputs there were when it was calculated. */
  values: { key: Key; text: string; change: string | null; relative: string | null }[];
  /** Checks that begin to fail, and cells that begin to show an error. */
  checksFailing?: Cells;
  errors?: Cells;
  problem?: string;
}

/** What a result shows when an input is a share less or more. */
interface End {
  input: string;
  output: string;
  /** Null when it shows no number. */
  value: number | null;
}

/** The inputs behind a result, by how far they move it. */
export interface Ranked {
  by: number;
  output: CitedCell & { now: string; value: number | null };
  drivers: (CitedCell & { now: string; less: End; more: End })[];
  unmoved?: CitedCell[];
  /** Inputs that a share says nothing about: dates, and those that are 0. */
  skipped?: (CitedCell & { why: string })[];
  notes?: string[];
}

interface Found {
  shows: string;
  /** With all its digits, when it shows fewer. */
  exact?: string;
  /** As a person would type it in the cell. */
  typed: string;
  output: string;
}

export interface GoalFound {
  reached: boolean;
  input: CitedCell & { now: string };
  output: CitedCell & { now: string };
  target: string;
  answer?: Found;
  /** The best there is when the goal is not reached, and why it is not. */
  closest?: Found;
  why?: string;
  /** The whole numbers on either side of an answer that lies between two. */
  nearestWhole?: Found[];
  /** Other results that the panel follows and that move as well. */
  alsoMoved?: (CitedCell & { from: string; to: string })[];
  checksFailing?: Cells;
  errors?: Cells;
}

/** What is worked out one calculation at a time, so that the page goes on in between. */
export interface Jobs {
  rank: { output: Key; by: number };
  /** `target` as typed in the cell of the output. */
  goal: { output: Key; target: string; input: Key };
}
export interface Answers {
  rank: Ranked;
  goal: GoalFound;
}

export type ScenarioEdit =
  | { type: 'add'; name: string; at: Key; text: string }
  | { type: 'rename'; id: string; name: string }
  | { type: 'note'; id: string; note: string }
  /** `text` as typed in the cell. Empty gives the input back the workbook's own value. */
  | { type: 'set'; id: string; at: Key; text: string }
  /** Takes out the values that have no place any more. */
  | { type: 'clean'; id: string }
  | { type: 'copy'; id: string; name: string }
  | { type: 'remove'; id: string }
  /** Watches a result, or no longer. */
  | { type: 'follow'; at: Key; on: boolean };

export interface ScenarioSource {
  /** Calculates nothing. `also` are cells that have a row before any scenario changes them. */
  table(also: readonly Key[]): ScenarioTable | null;
  /** Calculates a copy of the workbook, so it takes longer. Null when there is nothing to show. */
  outcome(id: string): Outcome | null;
  /** The cells of a selection that can be inputs, or why there are none. */
  inputsIn(sheet: string, ranges: readonly Range[]): { keys: Key[] } | { why: string };
  /** The first of the selected cells as a result to look at, or why it is none. */
  figure(sheet: string, range: Range): { row: TableRow } | { why: string };
  /** Begins a job, in the place of one of its kind that was not done. Gives why it cannot. */
  begin<K extends keyof Jobs>(kind: K, job: Jobs[K]): { why: string } | null;
  /** Goes on with it by one calculation. Null until there is an answer. */
  step<K extends keyof Jobs>(kind: K): { answer: Answers[K] } | { why: string } | null;
  /** One step for undo. False when it was refused; the workbook's state then says why. */
  edit(edit: ScenarioEdit): boolean;
}
