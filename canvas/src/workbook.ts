// What the page needs from an open workbook. The live one (the page's own engine, fed by the server)
// and the mock both implement it.
import type { ConnectionState } from '@canvas/design';
import type { ChartSource, DashboardSource } from '@sheet-canvas/dashboard';
import type { CheckSource } from './check';
import type { ExplainSource } from './explain';
import type { ReviewSource, ReviewState } from './review/source';
import type { ScenarioSource } from './scenarios/source';
import type { Range, SheetEdit, SheetLook, SheetSource } from '@sheet-canvas/grid';
import type { Walks } from './walk';
import type { DraftAsk } from './live/drafts';
import type { Keeper } from './words';

export interface SheetInfo {
  /** Stays the same when the sheet is renamed or moved. */
  id: string;
  name: string;
  hidden?: boolean;
  /** Whether it can also show as a dashboard. */
  dashboard?: boolean;
}

/** Claude at work in the workbook. */
export interface ClaudeAtWork {
  /** One short line, such as "Filling the forecast". */
  status?: string;
  /** The sheet and cells Claude is working on. */
  sheet?: string;
  range?: Range;
}

export interface WorkbookState {
  connection: ConnectionState;
  /** False until the workbook has arrived. */
  ready: boolean;
  /** Whether the page failed inside and can change nothing any more. */
  stopped?: boolean;
  /** Whether the person changed something that the engine does not have, because the connection is gone. */
  unsent?: boolean;
  name: string;
  /** In order, hidden ones included. */
  sheets: readonly SheetInfo[];
  /** The brand kit's sheet styles, as `crates/sheet-kit` writes them. */
  look: SheetLook;
  /** The workbook's own number formats, by name, as Excel codes. They replace built-in ones of the same name. */
  formats?: Readonly<Record<string, string>>;
  /** The names of cells, by the alphabet. Left out where they cannot be changed. */
  names?: readonly BookName[];
  /** What to tell the person about the kit, such as that it is not installed here. */
  notice: string | null;
  /** Why the last thing the person did was not done, for a while. */
  refused?: string | null;
  /** Why the workbook does not open, when it does not, and what to ask Claude about it. */
  problem?: { why: string; ask?: string } | null;
  claude: ClaudeAtWork | null;
  /** Whether Claude listens for what is asked on the page. Left out while that is not known. */
  hears?: boolean | undefined;
  /** The comment threads whose question Claude has read. */
  seen?: readonly string[] | undefined;
  /** The open suggestions and the comments, where the workbook has `review`. */
  review?: ReviewState;
  /** What Claude walks the person through, where the workbook can show it. */
  walks?: Walks;
  /** The person's own edits, on any sheet. */
  canUndo: boolean;
  canRedo: boolean;
  /** Whether there is a change that Claude made itself to take back. */
  canUndoClaude?: boolean;
}

/** Changes to the workbook's title and to the sheets themselves. Each is one step for undo, and formulas follow a rename. */
export type SheetsEdit =
  /** Goes before the sheet at `at` in the order, or last. */
  | { type: 'add'; id: string; name: string; at?: number }
  /** Puts a copy of the sheet `from` after it, with its charts, tables and settings. */
  | { type: 'duplicate'; from: string; id: string; name: string }
  | { type: 'rename'; id: string; name: string }
  | { type: 'move'; id: string; to: number }
  | { type: 'hide'; id: string; hidden: boolean }
  | { type: 'remove'; id: string }
  /** Takes away a walkthrough that the workbook keeps. */
  | { type: 'dropwalk'; id: string }
  /** Calls the workbook something else. Its folder keeps its name. */
  | { type: 'title'; name: string }
  /**
   * Makes a name for cells or a formula, or changes the one that `was` is. Without `name` it goes, and
   * the formulas that read it read what it stood for.
   */
  /** `scope` is the sheet that `was` belongs to, when it is not for all. */
  | { type: 'name'; was?: string; scope?: string; name?: string; to?: string };

/** A name that formulas on every sheet can use. */
export interface BookName {
  name: string;
  /** Its cells, such as `Inputs!B2`, or its formula. */
  refersTo: string;
  /** The id of the sheet that its cells are on, or null for a formula. */
  sheet: string | null;
  note: string | null;
  /** The one sheet whose formulas can use it, when it is not for all. */
  only: string | null;
  /** Its id. */
  scope: string | null;
}

/** Where the person is, for Claude to look at. */
export type Place =
  | { sheet: string; ranges: readonly Range[]; cell: { row: number; col: number } }
  /** On a dashboard: the tile the person is in, or null when they are in none. */
  | { sheet: string; tile: string | null };

/** A file that was made of the workbook. */
export interface Exported {
  /** Where it is in the project. */
  file: string;
  content: Blob;
  /** What the audit finds serious, by cell. */
  warnings: { address: string; message: string }[];
  /** What the file cannot hold, and what was done instead. */
  notes: string[];
}

export interface ClaudeUndone {
  /** The sheet that shows it, if one does. */
  sheet: string | null;
  /** How much of it was left as it is, since it was changed after that. */
  left: 'none' | 'some' | 'all';
}

export interface WorkbookSource {
  /** The same object until something in it changes. */
  getState(): WorkbookState;
  /** Calls the listener when the state changes. Changes to cells are told by each sheet. */
  subscribe(listener: () => void): () => void;
  /** The sheet with this id: the same object each time, for as long as the sheet exists. */
  sheet(id: string): SheetSource;
  /** The dashboard of the sheet with this id: the same object each time as well. */
  dashboard?(id: string): DashboardSource;
  /** Draws the charts that float on the sheets. Without it they do not show. */
  readonly charts?: ChartSource;
  /** Named sets of input values, and what they come to. Without it the page has no panel for them. */
  readonly scenarios?: ScenarioSource;
  /** Says how figures came to be. Without it the page does not offer to. */
  readonly explainer?: ExplainSource;
  /** What did not come along from the Excel file that it was made of, until the person closes it. */
  readonly leftBehind?: { read(): readonly string[]; forget(): void };
  /** Keeps typed words that are in no document yet. */
  readonly words?: Keeper;
  /** Suggestions and comments: the same object each time. */
  review?: ReviewSource;
  /**
   * Asks Claude to write the whole workbook. `say` is told what is being done. It throws why Claude was not
   * asked, in words for the person.
   */
  askForDraft?(ask: DraftAsk, say: (doing: string) => void): Promise<void>;
  /** This empty workbook shows. Where Claude was asked to write it, what is typed first stays. */
  expectDraft?(): void;
  /**
   * Makes an Excel file of it, or a web page of one dashboard, by the name of its sheet. It throws why it
   * could not, in words for the person.
   */
  exportFile?(stop: AbortSignal, dashboard?: string): Promise<Exported>;
  /** Looks for mistakes. Without it the page has no panel for them. */
  readonly checker?: CheckSource;
  /** False when it is refused, and then the state says why. */
  apply(edit: SheetsEdit): boolean | void;
  /** Edits the cells of several sheets, as one step for undo, which then shows the first of them. */
  applyTogether(changes: readonly { sheet: string; edits: SheetEdit[] }[]): void;
  /** Both say which sheet they changed, if one, so that the page can show it. */
  undo(): string | undefined;
  redo(): string | undefined;
  /** Takes back Claude's last change as a step of the person's. What was changed since stays. */
  undoClaude?(): ClaudeUndone | null;
  /** Tells Claude where the person is. */
  share(place: Place): void;
}
