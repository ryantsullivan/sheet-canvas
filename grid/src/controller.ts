import { MAX_COLS, contains, height, intersect, rangeName, sameRange, single, span, width } from './address'; // prettier-ignore
import { Axis } from './axis';
import { Merges } from './merges';
import { afterRemoving, between, fold, foldTo, regroup, type Group } from './outline';
import {
  together,
  copiedRows,
  copyCells,
  copyChart,
  pasteFrom,
  pasteTarget,
  type Pasted,
  inPercent,
} from './clipboard';
import { replaced, type FindQuery } from './find';
import { fillCells, fillTarget, type FillMode } from './fill';
import {
  cycleAbsolute,
  isFormula,
  sheetPrefix,
  shiftFormula,
  takesReference,
  tokenize,
} from './formula';
import { suggest, suggestChoices, type Suggestions } from './suggest';
import {
  filteredRows,
  removableRows,
  headerAt,
  inTotals,
  isFilled,
  type AxisSizes,
  type Cell,
  type CellInput,
  type CellStyle,
  type CellView,
  type Edge,
  type Float,
  type LookChange,
  type OutlineRun,
  type Placed,
  type Range,
  type SheetEdit,
  type SheetSource,
  type StyleChange,
} from './model';
import {
  addRange,
  coversCols,
  coversRows,
  cycle,
  extendTo,
  isOneCell,
  jump,
  last,
  region,
  selectCell,
  selectRange,
  withinUsed,
  type Bounds,
  type Selection,
} from './selection';
import { Viewport } from './viewport';
import {
  MARKS,
  addressIn,
  carried,
  common,
  forWords,
  hasWords,
  isMarked,
  lookAt,
  lookOf,
  marked,
  plain,
  runsFor,
  sameRuns,
  sliced,
  textOf,
  typedOver,
  wordStyle,
  wordsFor,
  type Mark,
  type Run,
  type WordLook,
} from './words';
import { NEUTRAL_LOOK, PAD_Y, lineOf, pixelsOf, styleOf, type SheetLook } from './theme';

/** A cell being typed in, whether in the cell itself or in the formula bar. */
export interface Edit {
  cell: Cell;
  text: string;
  /** The text it opened with, or null once something was typed over the cell. */
  original: string | null;
  /** The text piece by piece, as its words look. */
  runs: Run[];
  /** The pieces it opened with. */
  was: readonly Run[];
  /** How the next letter looks, when that was chosen at the caret. */
  next: WordLook | null;
  /** What the whole cell stops being, such as bold, for some of its words not to be. */
  strip: StyleChange;
  start: number;
  end: number;
  /** `enter` after typing over a cell, when arrows leave it; `edit` after F2, when they move the caret. */
  mode: 'enter' | 'edit';
  place: 'cell' | 'bar';
  /** The reference being pointed at with the mouse or arrows, and where it sits in the text. */
  point: { start: number; end: number; anchor: Cell; head: Cell; on: GridController } | null;
  /** The functions and names that fit the word being typed. */
  suggestions: Suggestions | null;
  /** Why the cell did not take the text, until it changes. */
  refused: string | null;
  /** Counts the times the caret was placed from here rather than by the text field itself. */
  placed: number;
}

export interface GridState extends Bounds {
  frozen: { rows: number; cols: number };
  selection: Selection;
  edit: Edit | null;
  /** The cells last copied or cut, outlined until they are pasted or Escape is pressed. */
  copied: { ranges: readonly Range[]; cut: boolean; text: string } | null;
  /** The cells whose look goes to the next ones selected, or with `stays` to all until Escape. */
  painting: { range: Range; stays: boolean } | null;
  /** Where the fill handle has been dragged to. */
  filling: Range | null;
  /** Where the selected cells are being dragged to. */
  moving: Range | null;
  /** The grid of another sheet whose formula takes references from this one, while it is typed. */
  asker: GridController | null;
  /** The header of a table whose menu is open. */
  header: Cell | null;
  /** Counts the times the focus should come back to the grid, or to the field being typed in. */
  focus: number;
  /** Counts the times the active end of the selection should be scrolled into sight. */
  reveal: number;
  /** What to keep in sight: the end of the selection that is being moved, or its active cell. */
  sought: 'head' | 'active';
}

type Block = Pick<Extract<SheetEdit, { type: 'carry' }>, 'from' | 'to' | 'rows'>;

/** Blocks of cells that stand apart carry their rules to this many places. */
const MOST_CARRIED = 200;

/** Why cells that were cut are not pasted in another way. */
export const CUT_WHOLE = 'Cells that were cut move whole. Use Paste for them.';

/** The cells that were copied last, for a paste on another sheet to find how they look. */
let latest: { sheet: SheetSource; ranges: readonly Range[]; text: string } | null = null;

/** Of more cells than this, taken at once, only the first are checked. */
const MOST_CHECKED = 100;

/** What has to be left for the rest of a sheet beside frozen rows and columns: a few cells. */
const LEAST_SCROLLING = { width: 120, height: 72 };

/** More lines than this, up to the sheet's edge, were not picked one by one. */
const MANY = 5000;

/** Where to put borders. `total` is a thin line above and a double one below, as under a column of numbers. */
export type Borders = Edge | 'all' | 'outside' | 'thick' | 'total' | 'none';
const EDGES: Edge[] = ['top', 'right', 'bottom', 'left'];
const FACING: Record<Edge, Edge> = { top: 'bottom', bottom: 'top', left: 'right', right: 'left' };

export type Direction = 'up' | 'down' | 'left' | 'right';
const STEP: Record<Direction, [-1 | 0 | 1, -1 | 0 | 1]> = {
  up: [-1, 0],
  down: [1, 0],
  left: [0, -1],
  right: [0, 1],
};

/** The line itself, or the one with the button of the closed group that hides it. */
function outOfClosed(axis: Axis, at: number): number {
  const group = axis.groups.find((g) => g.closed && at >= g.from && at <= g.to);
  return (group && axis.buttonOf(group)) ?? at;
}

/** Whether an Excel number format shows percentages: a % that is no quoted or escaped text. */
const isPercent = (format = '') => /%/.test(format.split(';')[0]!.replace(/"[^"]*"|\\./g, ''));

/**
 * Everything the grid can do, without the DOM: the selection, the cell being edited and the commands
 * that change the sheet. The grid and the formula bar both draw from one controller.
 */
export class GridController {
  private listeners = new Set<() => void>();
  private stop: (() => void) | null = null;
  /** The grid that shows while a formula is typed here: this one, or another sheet's. */
  private guest: GridController = this;
  private sizes: { rows: AxisSizes; cols: AxisSizes };
  private merged: readonly Range[] | undefined;
  /** The column a run of Tabs began in, where Enter goes back to. */
  private tabFrom: number | null = null;
  /** Where in a merged cell the arrows came in, so that they go on in that row or column. */
  private through: Cell | null = null;
  /** Set by Escape: the next Tab leaves the grid, so the keyboard is never caught in it. */
  leaving = false;
  private current: GridState;

  /** The brand kit's styles, which decide what a cell without direct formatting looks like. */
  look: SheetLook = NEUTRAL_LOOK;
  /** The height that a cell of a width needs. The grid that is shown knows how text wraps. */
  heightOf = (view: CellView, _width: number): number =>
    lineOf(pixelsOf(styleOf(view, this.look), this.look)) + PAD_Y * 2;

  constructor(
    readonly sheet: SheetSource,
    private locked = false,
  ) {
    this.sizes = { rows: sheet.rows(), cols: sheet.cols() };
    this.merged = sheet.merges?.();
    this.current = {
      merges: new Merges(this.merged ?? []),
      rows: new Axis(this.sizes.rows),
      cols: new Axis(this.sizes.cols),
      frozen: sheet.frozen(),
      selection: selectCell({ row: 1, col: 1 }),
      edit: null,
      copied: null,
      painting: null,
      header: null,
      filling: null,
      moving: null,
      asker: null,
      focus: 0,
      reveal: 0,
      sought: 'head',
    };
    // The first cell can be a merged one.
    this.current.selection = whole(this.current.selection, this.current);
  }

  /** Whether edits are refused, such as while the connection is down. */
  get readOnly(): boolean {
    // While another sheet's formula is typed, this one is only there to point at.
    return this.locked || !!this.current.asker;
  }

  setReadOnly(locked: boolean): void {
    if (locked === this.locked) return;
    this.locked = locked;
    this.set({});
  }

  get state(): GridState {
    return this.current;
  }

  subscribe = (listener: () => void): (() => void) => {
    this.stop ??= this.sheet.subscribe(() => this.measure());
    if (!this.listeners.size) this.measure();
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
      if (this.listeners.size) return;
      this.stop?.();
      this.stop = null;
    };
  };

  getState = (): GridState => this.current;

  private set(change: Partial<GridState>): void {
    this.current = { ...this.current, ...change };
    for (const listener of [...this.listeners]) listener();
    // The other sheet shows the formula's references to it.
    if (this.guest !== this) this.guest.set({});
  }

  /** Takes in new sizes and frozen panes; sheets return the same object until sizes change. */
  private measure(): void {
    const [rows, cols, frozen] = [this.sheet.rows(), this.sheet.cols(), this.sheet.frozen()];
    const change: Partial<GridState> = {};
    if (rows !== this.sizes.rows) change.rows = new Axis(rows);
    if (cols !== this.sizes.cols) change.cols = new Axis(cols);
    const was = this.current.frozen;
    if (frozen.rows !== was.rows || frozen.cols !== was.cols) change.frozen = frozen;
    this.sizes = { rows, cols };
    const { active } = this.current.selection;
    if (active.row > rows.count || active.col > cols.count)
      change.selection = selectCell({
        row: Math.min(active.row, rows.count),
        col: Math.min(active.col, cols.count),
      });
    else if ((change.rows || change.cols) && !this.current.edit) {
      // Closing a group, here, by undo or by someone else, takes the active cell to its button.
      const to = {
        row: outOfClosed(change.rows ?? this.current.rows, active.row),
        col: outOfClosed(change.cols ?? this.current.cols, active.col),
      };
      if (to.row !== active.row || to.col !== active.col) {
        change.selection = whole(selectCell(to), { ...this.current, ...change });
        // Enter must not go back to a column that is in the group.
        this.tabFrom = null;
        this.leaving = false;
      }
    }
    const merged = this.sheet.merges?.();
    if (merged !== this.merged) {
      this.merged = merged;
      change.merges = new Merges(merged ?? []);
      change.selection = whole(change.selection ?? this.current.selection, {
        ...this.current,
        ...change,
      });
      // What is typed goes into the cell that shows, not under it.
      const { edit } = this.current;
      if (edit) change.edit = { ...edit, cell: change.merges.first(edit.cell) };
    }
    if (change.selection || change.merges) this.through = null;
    if (Object.keys(change).length) this.set(change);
  }

  // Selection

  select(selection: Selection, reveal = true, sought: GridState['sought'] = 'head'): void {
    this.tabFrom = null;
    this.through = null;
    this.leaving = false;
    this.set({
      selection: whole(selection, this.current),
      ...(reveal ? { reveal: this.current.reveal + 1, sought } : {}),
    });
  }

  selectCell(cell: Cell): void {
    this.select(selectCell(cell));
  }

  /** Goes to a cell of what is selected, which stays selected. */
  goWithin(cell: Cell): void {
    this.select({ ...this.current.selection, active: cell }, true, 'active');
  }

  selectRange(range: Range): void {
    if (this.current.merges.isOne(range))
      return this.selectCell({ row: range.top, col: range.left });
    // Its start, since whole rows end far out of sight.
    this.select(selectRange(range), true, 'active');
  }

  extendTo(cell: Cell, reveal = true): void {
    this.select(extendTo(this.current.selection, cell), reveal);
  }

  addCell(cell: Cell): void {
    this.select(addRange(this.current.selection, single(cell), cell));
  }

  /** Stretches the last whole rows or columns to another, keeping the ranges before them. */
  stretchLines(axis: 'row' | 'col', from: number, to: number): void {
    const before = this.current.selection.ranges.slice(0, -1);
    this.selectLines(axis, from, to);
    const { selection } = this.current;
    if (before.length)
      this.set({ selection: { ...selection, ranges: [...before, ...selection.ranges] } });
  }

  /** Whole rows or columns, from a click on the headers. */
  selectLines(axis: 'row' | 'col', from: number, to: number, add = false): void {
    const { rows, cols, selection } = this.current;
    const range =
      axis === 'row'
        ? span({ row: from, col: 1 }, { row: to, col: cols.count })
        : span({ row: 1, col: from }, { row: rows.count, col: to });
    const active = axis === 'row' ? { row: from, col: 1 } : { row: 1, col: from };
    this.select(add ? addRange(selection, range, active) : selectRange(range, active), false);
  }

  selectAll(): void {
    const { rows, cols, selection, merges } = this.current;
    const all = { top: 1, left: 1, bottom: rows.count, right: cols.count };
    const near = merges.grow(region(this.sheet, this.current, selection.active));
    const step = merges.isOne(near) || sameRange(near, last(selection)) ? all : near;
    this.select({ ...selectRange(step), active: selection.active }, false);
  }

  /** What a person who selected one cell means by it for a table: the filled cells around it. */
  get block(): Range {
    const { selection, merges } = this.current;
    const own = last(selection);
    return merges.isOne(own) ? region(this.sheet, this.current, selection.active) : own;
  }

  /** The filled cells around the active one, whatever is selected. */
  get around(): Range {
    return this.regionAt(this.current.selection.active);
  }

  /** The filled cells around another one. */
  regionAt(cell: Cell): Range {
    return region(this.sheet, this.current, cell);
  }

  /** The whole sheet at once, from a click on the corner. */
  selectSheet(): void {
    const { rows, cols, selection } = this.current;
    const all = { top: 1, left: 1, bottom: rows.count, right: cols.count };
    this.select({ ...selection, ranges: [all] }, false);
  }

  /** Stretches the selection to whole rows (Shift+Space) or columns (Ctrl+Space). */
  widen(axis: 'row' | 'col'): void {
    const r = last(this.current.selection);
    const { active } = this.current.selection;
    if (axis === 'row') this.selectLines('row', r.top, r.bottom);
    else this.selectLines('col', r.left, r.right);
    this.set({ selection: { ...this.current.selection, active } });
  }

  private moved(from: Cell, dir: Direction, far: boolean, by = 1): Cell {
    const [dRow, dCol] = STEP[dir];
    // The next cell to a merged one is past its edge.
    const { top, left, bottom, right } = this.current.merges.area(from);
    from = {
      row: dRow ? (dRow > 0 ? bottom : top) : from.row,
      col: dCol ? (dCol > 0 ? right : left) : from.col,
    };
    if (far) return jump(this.sheet, this.current, from, dRow, dCol);
    return {
      row: dRow ? this.current.rows.step(from.row, dRow * by) : from.row,
      col: dCol ? this.current.cols.step(from.col, dCol * by) : from.col,
    };
  }

  move(dir: Direction, { extend = false, far = false, by = 1 } = {}): void {
    const { active, head } = this.current.selection;
    if (extend) return this.extendTo(this.moved(head, dir, far, by));
    const to = this.moved(this.through ?? active, dir, far, by);
    this.selectCell(to);
    this.through = to;
  }

  /** Home, Ctrl+Home and Ctrl+End. */
  goTo(where: 'row-start' | 'start' | 'end', extend = false): void {
    const { rows, cols, frozen, selection } = this.current;
    const used = this.sheet.used();
    const from = extend ? selection.head : selection.active;
    const firstCol = cols.visible(Math.min(frozen.cols + 1, cols.count), 1) ?? 1;
    const cell =
      where === 'row-start'
        ? { row: from.row, col: from.col <= frozen.cols ? 1 : firstCol }
        : where === 'start'
          ? { row: rows.visible(Math.min(frozen.rows + 1, rows.count), 1) ?? 1, col: firstCol }
          : { row: used?.bottom ?? 1, col: used?.right ?? 1 };
    if (extend) this.extendTo(cell);
    else this.selectCell(cell);
  }

  /** Enter or Tab outside a cell, or once its text is taken. */
  advance(dir: Direction): void {
    const { selection } = this.current;
    const across = dir === 'left' || dir === 'right';
    if (!isOneCell(selection, this.current)) {
      const by = dir === 'down' || dir === 'right' ? 1 : -1;
      const { merges } = this.current;
      let next = cycle(selection, this.current, by, across);
      for (let i = 0; i < MANY && merges.covers(next.active.row, next.active.col); i++)
        next = cycle(next, this.current, by, across);
      this.set({
        selection: next,
        reveal: this.current.reveal + 1,
        sought: 'active',
      });
      return;
    }
    const from = this.tabFrom ?? selection.active.col;
    if (dir === 'down' && this.tabFrom !== null)
      this.selectCell(this.moved({ ...selection.active, col: from }, dir, false));
    else this.move(dir);
    if (across) this.tabFrom = from;
  }

  // Editing a cell

  /** Starts typing in the active cell: over what it holds when `text` is given, or into it. */
  startEdit({
    text,
    mode = text === undefined ? 'edit' : 'enter',
    place = 'cell',
    caret,
  }: { text?: string; mode?: Edit['mode']; place?: Edit['place']; caret?: number } = {}): boolean {
    if (this.readOnly) return false;
    const cell = this.current.selection.active;
    const input = text ?? this.sheet.input(cell.row, cell.col);
    const at = caret ?? input.length;
    const runs = text === undefined ? runsFor(input, this.sheet.cell(cell.row, cell.col)) : plain(input); // prettier-ignore
    this.set({
      edit: {
        cell,
        text: input,
        original: text === undefined ? input : null,
        runs,
        was: runs,
        next: null,
        strip: {},
        start: at,
        end: at,
        mode,
        place,
        point: null,
        suggestions: text === undefined ? null : this.suggest(input, at),
        refused: null,
        // Text that nobody types in the field leaves the caret where it was.
        placed: text !== undefined && mode === 'edit' ? 1 : 0,
      },
      copied: null,
      reveal: this.current.reveal + 1,
    });
    return true;
  }

  /** Any change to the text or the caret closes the suggestions, unless it brings its own. */
  private setEdit(change: Partial<Edit>): void {
    const { edit } = this.current;
    if (!edit) return;
    const { text = edit.text, start = edit.start } = change;
    const runs = carried(edit.runs, text, start, edit.next ?? undefined);
    this.set({
      edit: { ...edit, suggestions: null, refused: null, runs, next: null, ...change },
    });
  }

  private suggest(text: string, caret: number): Suggestions | null {
    const { active } = this.current.selection;
    // While another sheet shows, the cell keeps its list to itself.
    if (this.isLimited && this.guest === this) {
      const found = suggestChoices(text, this.sheet.choices!(active));
      if (found) return found;
    }
    return suggest(text, caret, this.sheet.names?.());
  }

  /** Whether the active cell takes only what a list has. */
  private get isLimited(): boolean {
    const { row, col } = this.current.selection.active;
    const own = this.sheet.limits?.().find(({ range }) => contains(range, row, col));
    return own?.limit.type === 'list' && !!this.sheet.choices;
  }

  /** Whether there is a list for the active cell. One of a total row can hold anything else too. */
  get hasList(): boolean {
    return this.isLimited || (inTotals(this.sheet, this.current.selection.active) && !!this.sheet.choices); // prettier-ignore
  }

  /** Opens the menu of a table's header. False when the cell is none. */
  openHeader(cell: Cell): boolean {
    if (this.readOnly || this.current.edit || this.guest !== this || !headerAt(this.sheet, cell))
      return false;
    this.selectCell(cell);
    this.set({ header: cell });
    return true;
  }

  closeHeader(): void {
    if (this.current.header) this.set({ header: null });
  }

  /**
   * Ticks the checkboxes of these cells, or unticks them all when the first is ticked. False when there
   * is none that can be changed. What a formula says stays.
   */
  tick(ranges: Range[] = this.current.selection.ranges): boolean {
    if (this.readOnly) return false;
    const hidden = filteredRows(this.sheet);
    const boxes = this.each(ranges, (row, col) => ({ row, col })).filter(
      ({ row, col }) => this.isBox({ row, col }) && !hidden(row),
    );
    if (!boxes.length) return false;
    const { active } = this.current.selection;
    const first = boxes.find(({ row, col }) => row === active.row && col === active.col) ?? boxes[0]!; // prettier-ignore
    const input = this.sheet.cell(first.row, first.col)!.mark!.check ? 'FALSE' : 'TRUE';
    this.apply([{ type: 'set', cells: boxes.map((cell) => ({ ...cell, input })) }]);
    return true;
  }

  /** Whether a cell is a checkbox that can be ticked, and not one that a formula fills. */
  isBox({ row, col }: Cell): boolean {
    const view = this.sheet.cell(row, col);
    if (this.readOnly || view?.mark?.check === undefined) return false;
    const input = this.sheet.input(row, col);
    return input ? !isFormula(input) : view.kind === 'empty';
  }

  /** Gives the selected cells checkboxes. */
  insertChecks(): void {
    if (this.readOnly || !this.commit({ focus: false })) return;
    const { ranges } = this.current.selection;
    this.apply([{ type: 'limit', ranges: [...ranges], limit: { type: 'checkbox' } }]);
  }

  /** Shows what the active cell can hold. False when it has no list, or cannot be changed. */
  openList(): boolean {
    if (this.openHeader(this.current.selection.active)) return true;
    // Its own cell is out of sight while a formula points at another sheet.
    if (!this.hasList || this.guest !== this || (!this.current.edit && !this.startEdit()))
      return false;
    const { edit, selection } = this.current;
    const choices = this.sheet.choices!(selection.active);
    this.setEdit({ point: null, suggestions: suggestChoices(edit!.text, choices, true) });
    this.takeFocus();
    return true;
  }

  /** Moves through the suggestions, around from the last to the first. */
  moveSuggestion(by: 1 | -1): void {
    const suggestions = this.current.edit?.suggestions;
    if (!suggestions) return;
    const { length } = suggestions.items;
    const from = suggestions.index < 0 && by < 0 ? 0 : suggestions.index;
    const index = (from + by + length) % length;
    this.setEdit({ suggestions: { ...suggestions, index, picked: true } });
  }

  /** Puts a suggestion in place of the word being typed, with the bracket a function needs. */
  takeSuggestion(index = this.current.edit?.suggestions?.index ?? -1): void {
    const { edit } = this.current;
    const item = edit?.suggestions?.items[index];
    if (!edit?.suggestions || !item) return;
    if (item.kind === 'choice') {
      const text = item.input ?? item.name;
      this.setEdit({ text, start: text.length, end: text.length, placed: edit.placed + 1 });
      this.commit();
      return;
    }
    const { start, end } = edit.suggestions;
    const text = item.name + (item.kind === 'function' ? '(' : '');
    const at = start + text.length;
    this.setEdit({
      text: edit.text.slice(0, start) + text + edit.text.slice(end),
      start: at,
      end: at,
      point: null,
      placed: edit.placed + 1,
    });
    this.takeFocus();
  }

  closeSuggestions(): void {
    this.setEdit({});
  }

  /** The text field changed. */
  type(text: string, start: number, end: number): void {
    const suggestions = start === end ? this.suggest(text, start) : null;
    this.setEdit({ text, start, end, point: null, suggestions });
  }

  setCaret(start: number, end: number): void {
    const { edit } = this.current;
    if (!edit || (edit.start === start && edit.end === end)) return;
    this.setEdit({ start, end, point: null });
  }

  setMode(mode: Edit['mode'], place?: Edit['place']): void {
    this.setEdit({ mode, point: null, ...(place ? { place } : {}) });
  }

  insert(text: string): void {
    const { edit } = this.current;
    if (!edit) return;
    const at = edit.start + text.length;
    this.setEdit({
      text: edit.text.slice(0, edit.start) + text + edit.text.slice(edit.end),
      start: at,
      end: at,
      point: null,
      placed: edit.placed + 1,
    });
  }

  cycleAbsolute(): void {
    const { edit } = this.current;
    const next = edit && cycleAbsolute(edit.text, edit.start);
    if (!edit || !next) return;
    this.setEdit({
      text: next.text,
      start: next.caret,
      end: next.caret,
      point: null,
      placed: edit.placed + 1,
    });
  }

  /** Whether a click or an arrow should put a reference in the formula rather than leave the cell. */
  get canPoint(): boolean {
    const { edit } = this.current;
    return !!edit && (!!edit.point || (edit.start === edit.end && takesReference(edit.text, edit.start))); // prettier-ignore
  }

  /** Whether another sheet can be shown now without ending the typing, to point at its cells. */
  get canVisit(): boolean {
    return !!this.current.edit?.text.startsWith('=');
  }

  /** Takes references from another sheet's grid from now on, or from this one again. */
  visit(guest: GridController = this): void {
    if (guest === this.guest) return;
    const was = this.guest;
    this.guest = guest;
    if (was !== this) was.set({ asker: null });
    if (guest !== this) guest.set({ asker: this });
    const { edit } = this.current;
    // The cell being typed in is out of sight, and the formula bar is not.
    if (edit)
      this.set({
        edit: { ...edit, place: 'bar', placed: edit.placed + 1 },
        focus: this.current.focus + 1,
      });
  }

  /** Points the formula at a cell of the sheet that shows, or stretches the reference to it. */
  pointAt(cell: Cell, extend = false): void {
    const { edit } = this.current;
    if (!edit) return;
    const on = this.guest;
    const { rows, cols, merges } = on.current;
    const from = edit.point ?? { start: edit.start, end: edit.start, anchor: cell, on };
    const anchor = extend && from.on === on ? from.anchor : cell;
    const range = merges.grow(span(anchor, cell));
    // A merged cell is read by its first.
    const read = merges.isOne(range) ? single({ row: range.top, col: range.left }) : range;
    const text =
      (on === this ? '' : sheetPrefix(on.sheet.name)) + rangeName(read, rows.count, cols.count);
    const end = from.start + text.length;
    const whole = edit.text.slice(0, from.start) + text + edit.text.slice(from.end);
    this.set({
      edit: {
        ...edit,
        text: whole,
        runs: plain(whole),
        start: end,
        end,
        point: { start: from.start, end, anchor, head: cell, on },
        suggestions: null,
        placed: edit.placed + 1,
      },
      ...(on === this ? { reveal: this.current.reveal + 1 } : {}),
    });
    if (on !== this) on.set({ reveal: on.current.reveal + 1 });
  }

  movePoint(dir: Direction, { extend = false, far = false } = {}): void {
    const { edit } = this.current;
    if (!edit) return;
    const on = this.guest;
    const from =
      edit.point?.on === on
        ? edit.point.head
        : on === this
          ? edit.cell
          : on.current.selection.active;
    this.pointAt(on.moved(from, dir, far), extend && !!edit.point);
  }

  /** Gives the focus to the field being typed in, or to the active cell when none is. */
  takeFocus(): void {
    this.set({ focus: this.current.focus + 1 });
  }

  cancelEdit(): void {
    if (this.current.edit) this.set({ edit: null, focus: this.current.focus + 1 });
  }

  /**
   * Takes the text into the cell, or into every selected cell for Ctrl+Enter. While edits are refused it
   * keeps a changed cell open and returns false, so nothing typed is lost.
   */
  commit({ all = false, focus = true } = {}): boolean {
    const { edit, selection } = this.current;
    if (!edit) return true;
    const stripped = Object.keys(edit.strip).length > 0;
    const isChanged = edit.text !== edit.original || stripped || !sameRuns(edit.runs, edit.was);
    if (this.readOnly && isChanged) return false;
    const { cell } = edit;
    const typed = closeBrackets(edit.text);
    const input = /^\s*[+-]|^\s*\d{1,3}\.\d{3}/.test(typed)
      ? (this.sheet.entered?.(cell, typed) ?? typed)
      : typed;
    const checked = all
      ? this.each(selection.ranges, (row, col) => ({ row, col }))
      : edit.text !== edit.original
        ? [cell]
        : [];
    const refused = this.refusal(checked, input, cell);
    if (refused) {
      this.setEdit({
        refused,
        mode: 'edit',
        point: null,
        start: 0,
        end: edit.text.length,
        placed: edit.placed + 1,
      });
      this.takeFocus();
      return false;
    }
    const held = this.sheet.input(cell.row, cell.col);
    const had = runsFor(held, this.sheet.cell(cell.row, cell.col));
    const relooked = (isMarked(edit.runs) || isMarked(had)) && !sameRuns(edit.runs, had);
    this.set({ edit: null, ...(focus ? { focus: this.current.focus + 1 } : {}) });
    // What all of the words have is the look of the cell. It goes first, as it would take theirs away.
    const { link: _, ...shared } = common(edit.runs);
    const none = Object.fromEntries(Object.keys(shared).map((what) => [what, null]));
    const style = { ...edit.strip, ...shared };
    const { words } = wordsFor(input, marked(edit.runs, 0, edit.text.length, none));
    const look = (ranges: Range[]): SheetEdit[] =>
      Object.keys(style).length ? [{ type: 'look', ranges, style }] : [];
    if (all) {
      const hidden = filteredRows(this.sheet);
      const cells = this.each(selection.ranges, (row, col) => ({
        row,
        col,
        input: shiftFormula(input, row - cell.row, col - cell.col),
        ...(words && { words }),
      })).filter(({ row }) => !hidden(row));
      this.apply([...look(cells.map((at) => single(at))), { type: 'set', cells }]);
    } else if (
      // Text that was only looked at is not written back, over what someone else may have changed.
      isChanged &&
      (stripped || relooked || input !== held)
    )
      this.apply([
        ...look([this.current.merges.area(cell)]),
        { type: 'set', cells: [{ ...cell, input, ...(words && { words }) }] },
      ]);
    return true;
  }

  /** Why one of the cells does not take what is typed for the cell at `from`. */
  private refusal(cells: Cell[], input: string, from: Cell): string | null {
    const limits = this.sheet.limits?.() ?? [];
    if (!limits.length || !this.sheet.refusal) return null;
    const checked = cells.filter(({ row, col }) => limits.some((l) => contains(l.range, row, col)));
    for (const cell of checked.slice(0, MOST_CHECKED)) {
      const own = shiftFormula(input, cell.row - from.row, cell.col - from.col);
      const why = this.sheet.refusal(cell, own);
      if (why) return why;
    }
    return null;
  }

  // Commands that change the sheet

  /** Whether the sheet turned down the last edit, such as a row that a pivot needs. */
  refused = false;

  apply(edits: SheetEdit[]): void {
    if (this.readOnly) return;
    const real = edits.filter((e) => e.type !== 'set' || e.cells.length);
    if (real.length) this.refused = this.sheet.apply(real) === false;
  }

  /** The words that a look goes to: those selected in the text that is typed, or the next ones. */
  private get words(): { edit: Edit; from: number; to: number } | null {
    const { edit } = this.current;
    if (!edit || this.readOnly || !hasWords(edit.text)) return null;
    return { edit, from: edit.start, to: edit.end };
  }

  /**
   * How the words look that are selected while typing, and what of it is their own. Null when a look goes to
   * whole cells.
   */
  get wordsLook(): { style: CellStyle; own: WordLook } | null {
    const at = this.words;
    if (!at) return null;
    const { edit, from, to } = at;
    const own = from < to ? common(sliced(edit.runs, from, to)) : (edit.next ?? lookAt(edit.runs, from)); // prettier-ignore
    return { style: wordStyle(this.typedStyle(edit), own), own };
  }

  /** How the cell that is typed in looks, without what its words have. */
  typedStyle({ cell, strip }: Edit): CellStyle {
    const view = this.sheet.cell(cell.row, cell.col);
    const gone = Object.entries(strip).map(([what, value]) => [what, value ?? undefined]);
    return { ...(view && styleOf(view, this.look)), ...Object.fromEntries(gone) };
  }

  /** Whether some of the text that is typed is selected, for a link to go on just that. */
  get canLinkWords(): boolean {
    const at = this.words;
    if (!at || at.from >= at.to) return false;
    const { edit, from, to } = at;
    // All of the text is the cell, which has a link of its own.
    return to - from < edit.text.length || !!common(edit.runs).link;
  }

  /** Links the selected words, or takes their link away. */
  linkWords(link: string | null): void {
    if (this.canLinkWords) this.dressWords({ link });
  }

  /** An address pasted over some words is where they lead. False when it is only text to type. */
  pasteAddress(to: string): boolean {
    const { edit } = this.current;
    if (!edit || !this.canLinkWords) return false;
    const { start, end } = edit;
    // One that takes the place of another is read too, and leads to itself where that one led anywhere.
    if (addressIn(edit.text.slice(start, end)) === null) this.linkWords(to);
    else {
      const { link, ...look } = lookAt(edit.runs, start, end);
      const runs = typedOver(edit.runs, start, end, to, { ...look, ...(link && { link: to }) });
      const at = start + to.length;
      this.setEdit({ text: textOf(runs), runs, start: at, end: at, placed: edit.placed + 1 });
    }
    return true;
  }

  /** Gives the selected words a look, or the ones that are typed next. False when it is for whole cells. */
  private dressWords(change: ReturnType<typeof forWords> & { link?: string | null }): boolean {
    const at = this.words;
    if (!at) return false;
    let { runs, strip } = at.edit;
    const { from, to, edit } = at;
    const cell = this.typedStyle(edit);
    for (const what of MARKS)
      if (change[what] === false && cell[what]) {
        // The cell is not bold any more, but all its other words still are.
        runs = marked(runs, 0, edit.text.length, { [what]: true });
        strip = { ...strip, [what]: false };
      }
    const hasLink = sliced(runs, from, to).some((run) => run.link);
    const kept = Object.fromEntries(
      // What the cell has already, its words need not have, but a link brings a color over the cell's.
      Object.entries(change).map(([what, to]) => [
        what,
        to !== cell[what as Mark] || (what === 'color' && hasLink) ? to : null,
      ]),
    );
    let next: WordLook | null = null;
    if (from < to) runs = marked(runs, from, to, kept);
    else {
      const now = edit.next ?? lookAt(runs, from);
      [next = null] = marked([{ ...now, text: ' ' }], 0, 1, kept).map(lookOf);
    }
    this.set({
      edit: { ...edit, runs, strip, next, suggestions: null },
      focus: this.current.focus + 1,
    });
    return true;
  }

  /** Changes how the selected cells look, or the words that are selected while typing in one. */
  dress(change: LookChange): void {
    const { style, ...rest } = change;
    const own = style && Object.values(rest).every((v) => v === undefined) && forWords(style);
    if (own && this.dressWords(own)) return;
    // The formula bar would keep the focus with nothing open in it, so the sheet takes it.
    if (this.commit({ focus: this.current.edit?.place === 'bar' }))
      this.apply([{ type: 'look', ranges: this.current.selection.ranges, ...change }]);
  }

  /** Turns bold and the like on for the selected cells, or off when the active cell has it. */
  toggle(what: Mark): void {
    const { row, col } = this.current.selection.active;
    const view = this.sheet.cell(row, col);
    const now = this.wordsLook?.style ?? (view && styleOf(view, this.look));
    this.dress({ style: { [what]: !now?.[what] } });
  }

  /** The color that the next lines are drawn in; null for the kit's own. */
  lines: string | null = null;

  /** Gives the lines of the selected cells a color, and those that are drawn next. */
  lineColor(color: string | null): void {
    if (this.readOnly || !this.commit({ focus: this.current.edit?.place === 'bar' })) return;
    this.lines = color;
    const kinds = new Map<
      string,
      { border: NonNullable<StyleChange['border']>; ranges: Range[] }
    >();
    for (const range of this.current.selection.ranges) {
      const r = this.practical(range);
      for (let row = r.top; row <= r.bottom; row++)
        for (let col = r.left; col <= r.right; col++) {
          const own = this.sheet.cell(row, col)?.style?.border;
          const key = own && JSON.stringify(own);
          if (!key || key === '{}') continue;
          const lined = Object.entries(own).map(([edge, { line }]) => [
            edge,
            { line, ...(color && { color }) },
          ]);
          const kind = kinds.get(key) ?? {
            border: Object.fromEntries(lined),
            ranges: [] as Range[],
          };
          kinds.set(key, kind);
          kind.ranges.push(single({ row, col }));
        }
    }
    this.apply([...kinds.values()].map((k) => ({ type: 'look', ranges: k.ranges, style: { border: k.border } }))); // prettier-ignore
  }

  /** Draws lines around or between the selected cells, or takes their own lines away. */
  border(where: Borders): void {
    if (this.readOnly || !this.commit({ focus: this.current.edit?.place === 'bar' })) return;
    const edits: SheetEdit[] = [];
    const draw = (ranges: Range[], border: StyleChange['border']) => {
      if (ranges.length) edits.push({ type: 'look', ranges, style: { border } });
    };
    for (const r of this.current.selection.ranges) {
      const ink = this.lines ? { color: this.lines } : {};
      const thin = { line: 'thin', ...ink } as const;
      if (where === 'all') draw([r], { top: thin, right: thin, bottom: thin, left: thin });
      else if (where === 'none') {
        draw([r], null);
        // The lines around it may belong to the cells beside it.
        for (const edge of EDGES) draw(this.linedBeside(r, edge), { [FACING[edge]]: null });
      } else if (where === 'total') {
        draw(this.along(r, 'top'), { top: thin });
        draw(this.along(r, 'bottom'), { bottom: { line: 'double', ...ink } });
      } else if (where === 'outside' || where === 'thick') {
        const line = where === 'thick' ? 'medium' : 'thin';
        for (const edge of EDGES) draw(this.along(r, edge), { [edge]: { line, ...ink } });
      } else draw(this.along(r, where), { [where]: thin });
    }
    this.apply(edits);
  }

  /** The cells of a range along one of its edges. A merged cell there shows the lines of its first. */
  private along(r: Range, edge: Edge): Range[] {
    // The last row or column of the sheet is not where a whole column or row is seen to end.
    if (edge === 'bottom' && this.reaches(r, 'row')) return [];
    if (edge === 'right' && this.reaches(r, 'col')) return [];
    const facing = FACING[edge];
    const strip = { ...r, [facing]: r[edge] };
    const { ranges } = this.current.merges.touching(strip);
    return [
      strip,
      ...ranges
        .filter((m) => m[facing] !== m[edge] && m[edge] === r[edge])
        .map((m) => single({ row: m.top, col: m.left })),
    ];
  }

  /** The cells beside a range that have a line of their own on the side towards it. */
  private linedBeside(r: Range, edge: Edge): Range[] {
    const at = r[edge] + (edge === 'top' || edge === 'left' ? -1 : 1);
    const { rows, cols, merges } = this.current;
    if (at < 1 || at > (edge === 'top' || edge === 'bottom' ? rows : cols).count) return [];
    const all = { ...r, [edge]: at, [FACING[edge]]: at };
    const strip = this.practical(all);
    // Empty cells further down can have lines too.
    if (!sameRange(all, strip)) return [all];
    const found: Range[] = [];
    for (let row = strip.top; row <= strip.bottom; row++)
      for (let col = strip.left; col <= strip.right; col++) {
        const cell = merges.first({ row, col });
        const lined = this.sheet.cell(cell.row, cell.col)?.style?.border?.[FACING[edge]];
        if (lined) found.push(single(cell));
      }
    return found;
  }

  /** Sets the size of the text, in points, or gives it back to the cell style. Rows grow to fit it. */
  textSize(size: number | null): void {
    if (this.readOnly || !this.commit({ focus: this.current.edit?.place === 'bar' })) return;
    const { ranges } = this.current.selection;
    const edits: SheetEdit[] = [{ type: 'look', ranges, style: { size } }];
    for (const [row, height] of this.heightsFor(size)) {
      const run = edits.at(-1);
      if (run?.type === 'resize' && run.to === row - 1 && run.size === height) run.to = row;
      else edits.push({ type: 'resize', axis: 'row', from: row, to: row, size: height });
    }
    this.apply(edits);
  }

  /** The selected rows that are too low for text of a size, and the height they need. */
  private heightsFor(size: number | null): [row: number, height: number][] {
    const { rows, cols, merges, selection } = this.current;
    const used = this.sheet.used();
    const empty: CellView = { text: '', kind: 'empty' };
    const needs = new Map<number, number>();
    let left = MANY * 10;
    for (const whole of selection.ranges) {
      const r = this.practical(whole);
      const right = Math.min(r.right, Math.max(r.left, used?.right ?? 1));
      for (let row = r.top; row <= r.bottom && left > 0; row++) {
        // Those that follow their contents do so by themselves.
        if (!rows.sizeOf(row) || this.sizes.rows.fits?.(row)) continue;
        for (let col = r.left; col <= right; col++, left--) {
          const m = merges.at({ row, col });
          // One over several rows has the room of them all.
          if (m && (m.bottom > m.top || col > m.left)) continue;
          const view = this.sheet.cell(row, col) ?? empty;
          let width = 0;
          for (let c = col; c <= (m?.right ?? col); c++) width += cols.sizeOf(c);
          const { size: _, ...style } = view.style ?? {};
          const need = this.heightOf({ ...view, style: size ? { ...style, size } : style }, width);
          if (need > (needs.get(row) ?? rows.sizeOf(row))) needs.set(row, need);
        }
      }
    }
    return [...needs].sort(([a], [b]) => a - b);
  }

  /** The ranges to merge: those selected, or each of their rows. A long run of rows ends where the sheet does. */
  private toMerge(eachRow: boolean): Range[] {
    const { ranges } = this.current.selection;
    const parts = eachRow
      ? ranges
          .map((r) => this.practical(r))
          .flatMap((r) =>
            Array.from({ length: height(r) }, (_, i) => ({
              ...r,
              top: r.top + i,
              bottom: r.top + i,
            })),
          )
      : ranges;
    return parts.filter((r) => !this.current.merges.isOne(r));
  }

  /** Whether the selected cells can become one, in each range. Whole rows and columns stay as they are. */
  get canMerge(): boolean {
    const { ranges } = this.current.selection;
    return (
      !this.readOnly &&
      ranges.some((r) => !this.current.merges.isOne(r)) &&
      ranges.every(
        (r, i) =>
          !coversRows(r, this.current) &&
          !coversCols(r, this.current) &&
          !ranges.slice(0, i).some((o) => intersect(o, r)),
      )
    );
  }

  /** Whether merging would leave out something, as only one of the cells can keep what it holds. */
  mergeLoses(eachRow = false): boolean {
    return this.toMerge(eachRow).some((r) => this.filledIn(r, 2).length > 1);
  }

  private filledIn(range: Range, most: number): Cell[] {
    const used = this.sheet.used();
    const r = used && intersect(range, used);
    const found: Cell[] = [];
    for (let row = r?.top ?? 1; r && row <= r.bottom; row++)
      for (let col = r.left; col <= r.right; col++)
        if (isFilled(this.sheet.cell(row, col)) && found.push({ row, col }) >= most) return found;
    return found;
  }

  /** Makes one cell of each selected range, or of each row in them. It keeps the first thing they hold. */
  merge({ eachRow = false, centre = false } = {}): void {
    if (!this.canMerge || !this.commit({ focus: this.current.edit?.place === 'bar' })) return;
    const ranges = this.toMerge(eachRow);
    const edits: SheetEdit[] = [];
    for (const r of ranges) {
      const [cell] = this.filledIn(r, 1);
      const to = { row: r.top, col: r.left };
      if (!cell || (cell.row === to.row && cell.col === to.col)) continue;
      if (this.current.merges.touching(r).ranges.length)
        edits.push({ type: 'unmerge', ranges: [r] });
      // Moved rather than typed again, so that the formulas that read it follow.
      edits.push({ type: 'move', from: single(cell), to });
      const look = this.sheet.cell(to.row, to.col);
      if (look?.role || look?.style) {
        const first = { type: 'look' as const, ranges: [single(to)] };
        edits.push({ ...first, role: look.role ?? null, style: null });
        if (look.style) edits.push({ ...first, style: look.style });
      }
    }
    if (ranges.length) edits.push({ type: 'merge', ranges });
    if (centre) edits.push({ type: 'look', ranges, style: { align: 'center' } });
    this.apply(edits);
    if (ranges.length === 1) this.selectRange(ranges[0]!);
  }

  get hasMerged(): boolean {
    const { merges, selection } = this.current;
    return merges.ranges.some((m) => selection.ranges.some((r) => intersect(m, r)));
  }

  unmerge(): void {
    if (this.hasMerged && this.commit({ focus: this.current.edit?.place === 'bar' }))
      this.apply([{ type: 'unmerge', ranges: this.current.selection.ranges }]);
  }

  /** The rows or columns the selection touches, as runs from the first to the last. */
  linesSelected(axis: 'row' | 'col'): { from: number; to: number }[] {
    const runs: { from: number; to: number }[] = [];
    const all = this.current.selection.ranges
      .map((r) => (axis === 'row' ? { from: r.top, to: r.bottom } : { from: r.left, to: r.right }))
      .sort((a, b) => a.from - b.from);
    for (const { from, to } of all) {
      const before = runs.at(-1);
      if (before && from <= before.to + 1) before.to = Math.max(before.to, to);
      else runs.push({ from, to });
    }
    return runs;
  }

  /** Whether whole rows or whole columns are selected, and nothing else. */
  get wholeLines(): 'row' | 'col' | null {
    const { ranges } = this.current.selection;
    // With the whole sheet selected it could be either.
    if (ranges.every((r) => coversRows(r, this.current) && !coversCols(r, this.current)))
      return 'row';
    if (ranges.every((r) => coversCols(r, this.current) && !coversRows(r, this.current)))
      return 'col';
    return null;
  }

  /** All the rows or columns there are: none can be added, deleted or hidden. */
  private allLines(axis: 'row' | 'col'): boolean {
    const [run] = this.linesSelected(axis);
    return run!.from === 1 && run!.to >= this.current[axis === 'row' ? 'rows' : 'cols'].count;
  }

  /** Whether the selected rows or columns can be deleted or hidden: some must stay. */
  canRemoveLines(axis: 'row' | 'col'): boolean {
    return !this.readOnly && !this.allLines(axis);
  }

  /** Whether there is room for as many more as are selected, without pushing cells off the sheet. */
  canInsertLines(axis: 'row' | 'col', side: 'before' | 'after' = 'before'): boolean {
    if (!this.canRemoveLines(axis)) return false;
    const runs = this.linesSelected(axis);
    const { count } = this.current[axis === 'row' ? 'rows' : 'cols'];
    const more = runs.reduce((n, { from, to }) => n + to - from + 1, 0);
    const used = this.sheet.used();
    const end = (axis === 'row' ? used?.bottom : used?.right) ?? 0;
    const lastNew = runs.at(-1)![side === 'before' ? 'from' : 'to'] + (side === 'after' ? 1 : 0);
    return lastNew <= count && (end < runs[0]!.from ? true : end + more <= count);
  }

  /** Puts as many new rows or columns as are selected before or after them, and selects the new ones. */
  insertLines(axis: 'row' | 'col', side: 'before' | 'after' = 'before'): void {
    if (!this.canInsertLines(axis, side) || !this.commit({ focus: false })) return;
    const added = this.linesSelected(axis).map(({ from, to }) => ({
      at: side === 'before' ? from : to + 1,
      count: to - from + 1,
    }));
    this.forget();
    const outline = this.outlineOf(axis);
    // From the last to the first, so that the numbers of the ones to come still hold.
    this.apply(
      added.toReversed().flatMap((run): SheetEdit[] => {
        const runs = between(outline, run.at, run.count);
        const insert = { type: 'insert' as const, axis, ...run };
        return runs.length ? [insert, { type: 'outline', axis, runs }] : [insert];
      }),
    );
    if (this.refused) return;
    let before = 0;
    for (const { at, count } of added) {
      this.selectLines(axis, at + before, at + before + count - 1, before > 0);
      before += count;
    }
  }

  removeLines(axis: 'row' | 'col'): void {
    if (!this.canRemoveLines(axis) || !this.commit({ focus: false })) return;
    const runs = this.linesSelected(axis);
    const whole = this.wholeLines === axis;
    this.forget();
    const gone = axis === 'row' ? removableRows(this.sheet, runs) : runs;
    const outline = afterRemoving(this.outlineOf(axis), gone);
    this.apply([
      ...runs.toReversed().map((run) => ({ type: 'remove' as const, axis, ...run })),
      ...(outline.length ? [{ type: 'outline' as const, axis, runs: outline }] : []),
    ]);
    if (this.refused) return;
    const { active } = this.current.selection;
    const lines = this.current[axis === 'row' ? 'rows' : 'cols'];
    const first = Math.min(runs[0]!.from, lines.count);
    // One that shows: the key must not delete what nobody sees.
    const next = lines.visible(first, 1) ?? lines.visible(first, -1) ?? first;
    // What moved into their place, so that the key can be pressed again.
    if (whole) this.selectLines(axis, next, next);
    else this.selectCell({ ...active, [axis]: next });
  }

  /** Whether any of the selected rows or columns are hidden. */
  hasHidden(axis: 'row' | 'col'): boolean {
    const runs = this.linesSelected(axis);
    const { exceptions } = axis === 'row' ? this.sizes.rows : this.sizes.cols;
    for (const [i, size] of exceptions)
      if (size === 0 && runs.some((r) => i >= r.from && i <= r.to)) return true;
    return false;
  }

  hideLines(axis: 'row' | 'col', hidden = true): void {
    if (hidden && !this.canRemoveLines(axis)) return;
    this.apply(this.linesSelected(axis).map((run) => ({ type: 'hide', axis, ...run, hidden })));
  }

  /** How large the grid is on the screen, once it is there. */
  room: { width: number; height: number } | null = null;

  /** Whether some of the sheet still scrolls in sight with so many rows and columns frozen. */
  canFreeze(rows: number, cols: number): boolean {
    if (!this.room) return true;
    const { rows: down, cols: across } = this.state;
    const { width, height } = this.room;
    const { left, top } = new Viewport(down, across, { rows, cols }, width, height, 0, 0);
    return top <= height - LEAST_SCROLLING.height && left <= width - LEAST_SCROLLING.width;
  }

  /** Keeps this many rows and columns in sight while the rest scrolls. */
  freeze(rows: number, cols: number): void {
    if (this.commit({ focus: false })) this.apply([{ type: 'freeze', rows, cols }]);
  }

  private outline(axis: 'row' | 'col', runs: OutlineRun[]): void {
    if (runs.length) this.apply([{ type: 'outline', axis, runs }]);
  }

  private outlineOf(axis: 'row' | 'col'): readonly OutlineRun[] {
    return this.sizes[axis === 'row' ? 'rows' : 'cols'].outline ?? [];
  }

  /** Whether the selected rows or columns can go into a group, or out of one. */
  canGroup(axis: 'row' | 'col', by: 1 | -1): boolean {
    if (this.readOnly || this.allLines(axis)) return false;
    return regroup(this.outlineOf(axis), this.linesSelected(axis), by).length > 0;
  }

  /** Puts the selected rows or columns in a group, or takes them out of one. */
  group(axis: 'row' | 'col' | null, by: 1 | -1): void {
    // Cells alone do not say which. Rows are grouped far more often.
    const lines = axis ?? this.wholeLines ?? 'row';
    if (!this.canGroup(lines, by) || !this.commit({ focus: false })) return;
    this.outline(lines, regroup(this.outlineOf(lines), this.linesSelected(lines), by));
  }

  /** Closes an open group, or opens a closed one. */
  fold(axis: 'row' | 'col', group: Group): void {
    if (this.readOnly || !this.commit({ focus: false })) return;
    this.folded(axis, fold(this.outlineOf(axis), group, !group.closed));
  }

  /** Shows only so many levels of the outline. */
  foldTo(axis: 'row' | 'col', levels: number): void {
    if (this.readOnly || !this.commit({ focus: false })) return;
    this.folded(axis, foldTo(this.outlineOf(axis), levels));
  }

  private folded(axis: 'row' | 'col', runs: OutlineRun[]): void {
    const { active } = this.current.selection;
    this.outline(axis, runs);
    // It may have been taken out of the group, to a place further on.
    if (this.current.selection.active !== active) this.set({ reveal: this.current.reveal + 1 });
  }

  /** The innermost group that the active cell is in, or whose button is in its row or column. */
  groupHere(axis: 'row' | 'col', closed: boolean): Group | undefined {
    const lines = axis === 'row' ? this.current.rows : this.current.cols;
    const at = this.current.selection.active[axis];
    const here = lines.groups.filter((g) => g.closed === closed);
    return (
      here.findLast((g) => at >= g.from && at <= g.to) ??
      here.findLast((g) => lines.buttonOf(g) === at)
    );
  }

  foldHere(close: boolean): void {
    const axes = this.wholeLines ? [this.wholeLines] : (['row', 'col'] as const);
    for (const axis of axes) {
      const group = this.groupHere(axis, !close);
      if (group) return this.fold(axis, group);
    }
  }

  undo(): void {
    if (this.readOnly) return;
    this.dropCopied();
    this.sheet.undo();
  }

  redo(): void {
    if (this.readOnly) return;
    this.dropCopied();
    this.sheet.redo();
  }

  clear(): void {
    this.apply([{ type: 'clear', ranges: this.current.selection.ranges }]);
  }

  /** Whether a range goes on to the last row or column only because that is where the sheet ends. */
  private reaches(r: Range, axis: 'row' | 'col'): boolean {
    const { rows, cols } = this.current;
    // Ctrl+Shift+Down from a later row reaches the end too, and means the same.
    return axis === 'row'
      ? coversCols(r, this.current) || (r.bottom >= rows.count && height(r) > MANY)
      : coversRows(r, this.current) || (r.right >= cols.count && width(r) > MANY);
  }

  /** Whole rows and columns are taken only as far as the sheet is used, or as far as a cell to keep. */
  private practical(range: Range, keep?: Cell): Range {
    const used = this.sheet.used();
    const kept = keep && contains(range, keep.row, keep.col) ? keep : { row: 1, col: 1 };
    const { merges } = this.current;
    const r = { ...range };
    const [down, across] = [this.reaches(range, 'row'), this.reaches(range, 'col')];
    if (down) r.bottom = Math.max(r.top, used?.bottom ?? 1, kept.row);
    if (across) r.right = Math.max(r.left, used?.right ?? 1, kept.col);
    // A merged cell may reach past the last cell that holds something.
    return down || across ? intersect(merges.grow(r), range)! : r;
  }

  private each<T>(ranges: Range[], of: (row: number, col: number) => T): T[] {
    const out: T[] = [];
    const { merges } = this.current;
    ranges.map((r) => this.practical(r, this.current.selection.active)).forEach((r, i, all) => {
      for (let row = r.top; row <= r.bottom; row++)
        for (let col = r.left; col <= r.right; col++)
          if (!merges.covers(row, col) && !all.slice(0, i).some((o) => contains(o, row, col)))
            out.push(of(row, col));
    }); // prettier-ignore
    return out;
  }

  /** Ctrl+D and Ctrl+R: the first row or column over the rest, or the cells before over one line. */
  fillFrom(dir: 'down' | 'right'): void {
    const range = this.practical(last(this.current.selection));
    const down = dir === 'down';
    let source: Range = down ? { ...range, bottom: range.top } : { ...range, right: range.left };
    let target = range;
    const one = this.current.merges.isOne(range);
    if (one || (down ? height(range) : width(range)) === 1) {
      if ((down ? range.top : range.left) === 1) return;
      if (one) return this.fillOne({ row: range.top, col: range.left }, down);
      source = down
        ? { ...range, top: range.top - 1, bottom: range.top - 1 }
        : { ...range, left: range.left - 1, right: range.left - 1 };
      target = down ? { ...range, top: source.top } : { ...range, left: source.left };
    }
    this.fill(source, target, 'copy');
  }

  /** One cell takes what the cell before it holds, and either may be a merged one that stays as it is. */
  private fillOne(to: Cell, down: boolean): void {
    const { row, col } = this.current.merges.first(
      down ? { ...to, row: to.row - 1 } : { ...to, col: to.col - 1 },
    );
    const held = this.sheet.input(row, col);
    const input = isFormula(held) ? shiftFormula(held, to.row - row, to.col - col) : held;
    const fill = { source: single({ row, col }), target: single(to) };
    this.apply([{ type: 'set', cells: [{ ...to, input }], fill }]);
  }

  private fill(source: Range, target: Range, mode: FillMode): void {
    const own = this.current.merges.touching(source);
    const [tall, wide] = [height(source), width(source)];
    const from = (at: number, start: number, size: number) =>
      start + ((((at - start) % size) + size) % size);
    // What lies under a merged cell has nothing to carry on.
    const cells = fillCells(this.sheet, source, target, mode).filter(
      ({ row, col }) => !own.covers(from(row, source.top, tall), from(col, source.left, wide)),
    );
    // The part that is filled takes the source's merged cells, or keeps the ones it has.
    const rest = { ...target };
    if (target.top < source.top) rest.bottom = source.top - 1;
    else if (target.bottom > source.bottom) rest.top = source.bottom + 1;
    else if (target.left < source.left) rest.right = source.left - 1;
    else rest.left = source.right + 1;
    const merged: Range[] = [];
    for (const m of own.ranges) {
      if (!sameRange(intersect(m, source)!, m)) continue;
      const down = target.top !== source.top || target.bottom !== source.bottom;
      const size = down ? tall : wide;
      const [low, high] = down ? [rest.top, rest.bottom] : [rest.left, rest.right];
      const [start, end] = down ? [m.top, m.bottom] : [m.left, m.right];
      for (let by = Math.ceil((low - start) / size) * size; end + by <= high; by += size)
        merged.push(
          down
            ? { ...m, top: start + by, bottom: end + by }
            : { ...m, left: start + by, right: end + by },
        );
    }
    const edits: SheetEdit[] = [];
    const there = this.current.merges.touching(rest);
    if (merged.length && there.ranges.length) edits.push({ type: 'unmerge', ranges: [rest] });
    edits.push({
      type: 'set',
      cells: merged.length ? cells : cells.filter(({ row, col }) => !there.covers(row, col)),
      fill: { source, target },
    });
    if (merged.length) edits.push({ type: 'merge', ranges: merged });
    this.apply(edits);
  }

  /** Whether the selected cells can be dragged somewhere else. Whole rows and columns stay in place. */
  get canDrag(): boolean {
    const { edit, selection } = this.current;
    const r = last(selection);
    return (
      !this.readOnly &&
      !edit &&
      selection.ranges.length === 1 &&
      !coversRows(r, this.current) &&
      !coversCols(r, this.current)
    );
  }

  /** The selected cells, as they are dragged from one cell to another; null leaves them where they are. */
  previewMove(from: Cell, to: Cell | null): void {
    if (!to) return this.set({ moving: null });
    const { selection, rows, cols, moving } = this.current;
    const r = last(selection);
    const down = Math.max(1 - r.top, Math.min(to.row - from.row, rows.count - r.bottom));
    const across = Math.max(1 - r.left, Math.min(to.col - from.col, cols.count - r.right));
    const next = moveBy(r, down, across);
    if (!moving || !sameRange(moving, next)) this.set({ moving: next });
  }

  dropMove(copy = false): void {
    const { moving: target, selection } = this.current;
    const source = last(selection);
    this.set({ moving: null });
    if (!target || sameRange(source, target) || !this.canDrag) return;
    const to = { row: target.top, col: target.left };
    if (copy) this.copyTo(source, to);
    else {
      this.set({ copied: null });
      this.apply([{ type: 'move', from: this.practical(source), to }]);
    }
    const [down, across] = [target.top - source.top, target.left - source.left];
    const { row, col } = selection.active;
    this.select({ ...selectRange(target), active: { row: row + down, col: col + across } }, false);
  }

  /** Puts a copy of cells somewhere else, with their looks and merged cells. */
  private copyTo(whole: Range, to: Cell): void {
    const source = this.practical(whole);
    const [down, across] = [to.row - whole.top, to.col - whole.left];
    const { merges } = this.current;
    const target = moveBy(source, down, across);
    const cells: CellInput[] = [];
    for (let row = target.top; row <= target.bottom; row++)
      for (let col = target.left; col <= target.right; col++) {
        const input = this.sheet.input(row - down, col - across);
        const words = wordsFor(input, runsFor(input, this.sheet.cell(row - down, col - across)));
        cells.push({ row, col, input: shiftFormula(input, down, across), ...words });
      }
    const edits: SheetEdit[] = [
      // First, as what is typed is read by the format of its cell.
      ...this.looks(target, (row, col) => ({ row: row - down, col: col - across })),
      { type: 'set', cells },
      { type: 'carry', from: source, to: target },
    ];
    if (merges.touching(target).ranges.length) edits.unshift({ type: 'unmerge', ranges: [target] });
    const merged = merges.touching(source).ranges.map((m) => moveBy(m, down, across));
    if (merged.length) edits.push({ type: 'merge', ranges: merged });
    this.apply(edits);
  }

  /** The edits that make cells look like others, those with one look together. */
  private looks(
    target: Range,
    like: (row: number, col: number) => Cell,
    { all = true, links = true, sheet = this.sheet } = {},
  ): SheetEdit[] {
    const kinds = new Map<string, { view: CellView | null; ranges: Range[] }>();
    for (let row = target.top; row <= target.bottom; row++)
      for (let col = target.left; col <= target.right; col++) {
        const from = like(row, col);
        const view = sheet.cell(from.row, from.col);
        const key = JSON.stringify([
          view?.role,
          view?.formatName,
          view?.style,
          links && view?.ownLink,
        ]);
        const kind = kinds.get(key) ?? { view, ranges: [] };
        kinds.set(key, kind);
        const run = kind.ranges.at(-1);
        if (run?.top === row && run.right === col - 1) run.right = col;
        else kind.ranges.push(single({ row, col }));
      }
    return [...kinds.values()].flatMap(({ view, ranges }): SheetEdit[] => [
      {
        type: 'look',
        ranges,
        ...(all && { all }),
        role: view?.role ?? null,
        format: view?.formatName ?? null,
        style: null,
        ...(links && { link: view?.ownLink ?? null }),
      },
      ...(view?.style
        ? [{ type: 'look' as const, ranges, ...(all && { all }), style: view.style }]
        : []),
    ]);
  }

  /** The fill handle, as it is dragged. */
  previewFill(cell: Cell | null): void {
    const source = last(this.current.selection);
    if (!cell) return this.set({ filling: null });
    // Whole columns fill across and whole rows fill down; they have no other end to drag.
    const row = coversCols(source, this.current) ? source.bottom : cell.row;
    const col = coversRows(source, this.current) ? source.right : cell.col;
    this.set({ filling: fillTarget(source, row, col) });
  }

  dropFill(mode: FillMode = 'series'): void {
    const { filling: target, selection } = this.current;
    const source = last(selection);
    this.set({ filling: null });
    if (!target || sameRange(source, target)) return;
    const kept = intersect(source, target);
    if (kept && sameRange(kept, target)) {
      const cut =
        target.bottom < source.bottom
          ? { ...source, top: target.bottom + 1 }
          : { ...source, left: target.right + 1 };
      this.apply([{ type: 'clear', ranges: [cut] }]);
    } else {
      const [from, to] = [this.practical(source), { ...target }];
      if (coversCols(source, this.current)) to.bottom = from.bottom;
      if (coversRows(source, this.current)) to.right = from.right;
      this.fill(from, to, mode);
    }
    const { active } = selection;
    this.select(
      contains(target, active.row, active.col)
        ? { ...selectRange(target), active }
        : selectRange(target),
      false,
    );
  }

  /** What shows at a place: under a merged cell, that is the merged cell. */
  private shownAt(row: number, col: number): CellView | null {
    const cell = this.current.merges.first({ row, col });
    return this.sheet.cell(cell.row, cell.col);
  }

  /** A double click on the fill handle: down as far as the filled cells beside the selection go. */
  fillDownBeside(): void {
    const source = last(this.current.selection);
    const reach = (col: number) => {
      if (col < 1 || col > this.current.cols.count) return source.bottom;
      let row = source.bottom;
      while (row < this.current.rows.count && isFilled(this.shownAt(row + 1, col))) row++;
      return row;
    };
    const left = reach(source.left - 1);
    const bottom = left > source.bottom ? left : reach(source.right + 1);
    if (bottom === source.bottom) return;
    this.previewFill({ row: bottom, col: source.right });
    this.dropFill();
  }

  copy(cut = false): { text: string; html: string } | null {
    if (this.uncopied(cut)) return null;
    const ranges = this.toCopy();
    const cells = copyCells(this.sheet, ...ranges);
    const kept = cut && !this.readOnly;
    this.set({ copied: { ranges, cut: kept, text: cells.text } });
    latest = { sheet: this.sheet, ranges, text: cells.text };
    return cells;
  }

  /** The selected blocks, each as far as there is something in any of them. */
  private toCopy(): Range[] {
    const { ranges } = this.current.selection;
    const real = ranges.map((range) => this.practical(range));
    if (ranges.length === 1) return real;
    // Whole columns and rows end together.
    const [bottom, right] = [Math.max(...real.map((r) => r.bottom)), Math.max(...real.map((r) => r.right))]; // prettier-ignore
    const { current } = this;
    return ranges.map((range) => ({
      ...range,
      bottom: coversCols(range, current) ? bottom : range.bottom,
      right: coversRows(range, current) ? right : range.right,
    }));
  }

  /** Why the selected cells cannot be copied together, or cut. */
  uncopied(cut = false): string | null {
    const { ranges } = this.current.selection;
    if (ranges.length === 1) return null;
    if (cut && !this.readOnly) return 'Only one block of cells can be cut at a time.';
    return together(this.sheet, this.toCopy())
      ? null
      : 'Blocks of cells are copied together when they have the same rows, or the same columns. Copy these one by one.'; // prettier-ignore
  }

  /**
   * Pastes values only, for a key that brings the plain text alone: numbers stay exact where the cells that
   * were copied are still there. Gives why it cannot.
   */
  pasteValues(text: string): string | null {
    if (this.current.copied?.cut && this.isCopied(text)) return CUT_WHOLE;
    const source = this.origin(text);
    const html = source ? copyCells(source.sheet, ...source.ranges).html : '';
    const pasted = pasteFrom(text, html, 'values');
    if (pasted) this.paste(pasted, text, true);
    return null;
  }

  /** Whether the plain text of the clipboard is that of the cells that are outlined as copied. */
  isCopied(text: string): boolean {
    const same = (a: string) => a.replace(/\r\n/g, '\n').replace(/\n$/, '');
    return !!this.current.copied && same(this.current.copied.text) === same(text);
  }

  /** What was copied is not where it was any more. */
  private forget(): void {
    this.set({ copied: null, painting: null });
    if (latest?.sheet === this.sheet) latest = null;
  }

  dropCopied(): void {
    if (this.current.copied) this.set({ copied: null });
  }

  /**
   * Pastes over the selection. `text` is the clipboard's plain text, to tell our own cut cells by. With
   * `values`, nothing moves and no look comes along.
   */
  paste(pasted: Pasted, text: string, values = false): void {
    if (this.readOnly) return;
    const { copied, selection, rows, cols, merges } = this.current;
    const selected = last(selection);
    // Cells that changed or moved since they were cut are not the ones on the clipboard any more.
    const own =
      !values &&
      !!copied &&
      this.isCopied(text) &&
      copyCells(this.sheet, ...copied.ranges).text === copied.text;
    if (own && copied.cut) {
      const from = copied.ranges[0]!;
      const to = { row: selected.top, col: selected.left };
      const end = { row: to.row + height(from) - 1, col: to.col + width(from) - 1 };
      if (end.row > rows.count || end.col > cols.count) return;
      this.set({ copied: null });
      this.apply([{ type: 'move', from, to }]);
      this.select(selectRange(span(to, end)));
      return;
    }
    // One value goes into merged cells as they are. A block brings its own shape, and lands once.
    const one = pasted.height === 1 && pasted.width === 1;
    const target = pasteTarget(
      pasted,
      !one && merges.isOne(selected)
        ? single({ row: selected.top, col: selected.left })
        : this.practical(selected, selection.active),
    );
    target.bottom = Math.min(target.bottom, rows.count);
    target.right = Math.min(target.right, Math.min(cols.count, MAX_COLS));
    const merged: Range[] = [];
    for (let top = target.top; top <= target.bottom; top += pasted.height)
      for (let left = target.left; left <= target.right; left += pasted.width)
        for (const m of pasted.merges ?? []) {
          const at = { top: top + m.top, left: left + m.left, bottom: top + m.bottom, right: left + m.right }; // prettier-ignore
          if (at.bottom <= rows.count && at.right <= cols.count) merged.push(at);
        }
    const under = merges.touching(target);
    // Values leave merged cells as they are where theirs were merged alike.
    const alike = values && under.ranges.every((r) => merged.some((m) => sameRange(m, r)));
    const cells: CellInput[] = [];
    const links: SheetEdit[] = [];
    const looks = new Map<string, { style: StyleChange; ranges: Range[] }>();
    // What repeats over a selection goes past the rows that a filter hides. A block keeps its shape.
    const repeats = height(target) > pasted.height;
    const hidden = filteredRows(this.sheet);
    for (let row = target.top; row <= target.bottom; row++)
      for (let col = target.left; col <= target.right; col++) {
        if (repeats && hidden(row)) continue;
        if ((one || alike) && under.covers(row, col)) continue;
        const y = (row - target.top) % pasted.height;
        const x = (col - target.left) % pasted.width;
        let input = pasted.at(y, x, row, col);
        if (input && pasted.exact && isPercent(this.sheet.cell(row, col)?.format))
          input = inPercent(input);
        const words = input && pasted.words?.(y, x);
        if (input !== null) cells.push({ row, col, input, ...(words && { words }) });
        const link = pasted.link?.(y, x);
        // The text of a cell that is its own address is a link already.
        if (link && input && link !== input)
          links.push({ type: 'look', ranges: [single({ row, col })], link, all: !repeats });
        const style = pasted.look?.(y, x);
        if (!style) continue;
        const key = JSON.stringify(style);
        const look = looks.get(key) ?? { style, ranges: [] };
        looks.set(key, look);
        const run = look.ranges.at(-1);
        if (run?.top === row && run.right === col - 1) run.right = col;
        else look.ranges.push(single({ row, col }));
      }
    const dressed = [...looks.values()].map((look) => ({
      type: 'look' as const,
      all: !repeats,
      ...look,
    }));
    // The look of a cell takes that of its words away, so it goes first.
    const edits: SheetEdit[] = [...dressed, { type: 'set', cells }, ...links];
    const source = pasted.own ? this.origin(text) : null;
    // First, as what is typed is read by the format of its cell.
    if (source) edits.unshift(...this.likeCopied(source, target, { all: !repeats, turned: !!pasted.turned })); // prettier-ignore
    if (!one && !alike && under.ranges.length) edits.unshift({ type: 'unmerge', ranges: [target] });
    if (merged.length && !values) edits.push({ type: 'merge', ranges: merged });
    this.apply(edits);
    this.select(selectRange(target), false);
  }

  /** Where the cells of a clipboard come from, when they are still as they were copied. */
  private origin(text: string) {
    if (!latest || latest.text.replace(/\n$/, '') !== text.replace(/\r\n/g, '\n').replace(/\n$/, '')) return null; // prettier-ignore
    const { sheet, ranges } = latest;
    if (sheet !== this.sheet && !sheet.id) return null;
    return copyCells(sheet, ...ranges).text === latest.text ? { sheet, ranges } : null;
  }

  /** The edits that give cells the look and the rules of the copied ones, as often as those fit. */
  private likeCopied(
    { sheet, ranges }: { sheet: SheetSource; ranges: readonly Range[] },
    target: Range,
    { all, turned = false, links = true }: { all: boolean; turned?: boolean; links?: boolean },
  ): SheetEdit[] {
    const { rows, cols } = together(sheet, ranges)!;
    const wide = cols.length;
    const from = (row: number, col: number) => {
      const [y, x] = [row - target.top, col - target.left];
      const [down, across] = turned ? [x, y] : [y, x];
      return { row: rows[down % rows.length]!, col: cols[across % wide]! };
    };
    // One look for all of them, also for whole columns.
    const same = rows.length === 1 && wide === 1;
    const first = single({ row: target.top, col: target.left });
    const looks = this.looks(same ? first : target, from, { all, links, sheet });
    if (same) for (const edit of looks) if (edit.type === 'look') edit.ranges = [target];
    if (turned) return looks;
    const other = sheet !== this.sheet && { sheet: sheet.id! };
    const how = { ...(!all && { seen: true }), ...(!links && { look: true }) };
    const block = (from: Range, to: Range): Block => {
      const own = ranges.length > 1 ? copiedRows(sheet, from) : rows;
      const some = own.length < height(from) && { rows: own };
      return { from, to, ...some };
    };
    const carry = (first: Block, more: Block[] = []): SheetEdit => {
      return { type: 'carry', ...first, ...(more.length && { more }), ...other, ...how };
    };
    if (ranges.length === 1) return [...looks, carry(block(ranges[0]!, target))];
    // Each block to its own place, as often as all of them fit.
    const blocks: Block[] = [];
    for (let top = target.top; top <= target.bottom; top += rows.length)
      for (let left = target.left; left <= target.right; left += wide)
        for (const from of ranges) {
          const own = copiedRows(sheet, from);
          const at = { row: top + rows.indexOf(own[0]!), col: left + cols.indexOf(from.left) };
          const end = { row: at.row + own.length - 1, col: at.col + width(from) - 1 };
          const to = intersect(span(at, end), target);
          if (to && blocks.length < MOST_CARRIED) blocks.push(block(from, to));
        }
    const [one, ...more] = blocks;
    return one ? [...looks, carry(one, more)] : looks;
  }

  /** Whether cells were copied whose look can be pasted. */
  get canPasteLook(): boolean {
    return !!latest && !this.readOnly && !!this.origin(latest.text);
  }

  /** Gives the selected cells the look of the copied ones, and leaves what they hold. */
  pasteLook(): boolean {
    if (!latest || !this.canPasteLook) return false;
    this.dressLike(latest);
    return true;
  }

  private dressLike(source: { sheet: SheetSource; ranges: readonly Range[] }): void {
    const { rows, cols } = this.current;
    const own = together(source.sheet, source.ranges)!;
    const size = { height: own.rows.length, width: own.cols.length };
    const of = (selected: Range) => {
      // Whole columns and rows only where there is something, as one cell at a time is looked at.
      const one = size.height === 1 && size.width === 1;
      const target = pasteTarget(size, one ? selected : this.practical(selected));
      target.bottom = Math.min(target.bottom, rows.count);
      target.right = Math.min(target.right, cols.count);
      return target;
    };
    const targets = this.current.selection.ranges.map(of);
    this.apply(targets.flatMap((to) => this.likeCopied(source, to, { all: false, links: false })));
    this.select(selectRange(targets.at(-1)!), false);
  }

  /** Takes the look of the selected cells, for the next ones that are selected. Again, it stops. */
  startPainting(stays = false): void {
    if (this.readOnly) return;
    const range = this.practical(last(this.current.selection));
    this.set({ painting: { range, stays } });
  }

  stopPainting(): void {
    if (this.current.painting) this.set({ painting: null });
  }

  /** Gives the look that was taken to the selected cells. */
  paint(): void {
    const { painting } = this.current;
    if (!painting || this.readOnly) return;
    if (!painting.stays) this.set({ painting: null });
    this.dressLike({ sheet: this.sheet, ranges: [painting.range] });
  }

  /**
   * Alt+=. With several cells selected, their sums at once, under or beside them. With one, a sum of the
   * numbers above it, or else to its left, ready to take or change.
   */
  startSum(): void {
    const { active, ranges } = this.current.selection;
    const one = this.current.merges.at(active) ?? single(active);
    if (ranges.length > 1 || !sameRange(ranges[0]!, one)) {
      if (this.readOnly || !this.commit({ focus: false })) return;
      const sums = ranges.length === 1 ? this.sums(ranges[0]!) : [];
      if (sums.length) return this.apply([{ type: 'set', cells: sums }]);
      // Nothing to add up, and what the cell holds is not for this to replace.
      if (!this.isEmpty(single(active))) return;
    }
    // A merged cell counts where its first cell is in the line, as the sum reads only that one.
    const isNumber = (row: number, col: number, axis: 'row' | 'col') => {
      const first = this.current.merges.first({ row, col });
      return first[axis] === active[axis] && this.shownAt(row, col)?.kind === 'number';
    };
    let top = active.row;
    while (top > 1 && isNumber(top - 1, active.col, 'col')) top--;
    let left = active.col;
    if (top === active.row) while (left > 1 && isNumber(active.row, left - 1, 'row')) left--;
    const range =
      top < active.row
        ? { top, left: active.col, bottom: active.row - 1, right: active.col }
        : left < active.col
          ? { top: active.row, left, bottom: active.row, right: active.col - 1 }
          : null;
    const text = `=SUM(${range ? rangeName(range) : ''})`;
    this.startEdit({ text, mode: 'enter', caret: text.length - (range ? 0 : 1) });
    this.setEdit({ placed: 1 });
  }

  private isEmpty(range: Range): boolean {
    const used = intersect(range, this.sheet.used() ?? { top: 1, left: 1, bottom: 0, right: 0 });
    if (!used) return true;
    for (let row = used.top; row <= used.bottom; row++)
      for (let col = used.left; col <= used.right; col++)
        if (this.sheet.input(row, col)) return false;
    return true;
  }

  /**
   * The sums of a block. They go in the empty row at its end and the empty column on its right, or else in the
   * first empty row under it. The sum of one row goes on its right.
   */
  private sums(picked: Range): CellInput[] {
    const used = this.sheet.used();
    if (!used) return [];
    const { rows, cols } = this.current;
    const { top, left } = picked;
    // Of whole rows and columns, those with something in them.
    const bottom =
      picked.bottom === rows.count ? Math.min(used.bottom, picked.bottom) : picked.bottom;
    const right = picked.right === cols.count ? Math.min(used.right, picked.right) : picked.right;
    if (bottom < top || right < left) return [];
    const isNumber = (row: number, col: number) => this.shownAt(row, col)?.kind === 'number';
    const sum = (range: Range) => `=SUM(${rangeName(range)})`;
    const out: CellInput[] = [];
    if (this.isEmpty({ top, left, bottom, right })) {
      // Totals of what is above, or beside.
      if (top === bottom)
        for (let col = left; col <= right; col++) {
          let from = top;
          while (from > 1 && isNumber(from - 1, col)) from--;
          if (from < top) out.push({ row: top, col, input: sum({ top: from, left: col, bottom: top - 1, right: col }) }); // prettier-ignore
        }
      if (!out.length && (left === right || top === bottom))
        for (let row = top; row <= bottom; row++) {
          let from = left;
          while (from > 1 && isNumber(row, from - 1)) from--;
          if (from < left) out.push({ row, col: left, input: sum({ top: row, left: from, bottom: row, right: left - 1 }) }); // prettier-ignore
        }
      return out;
    }
    const isLine = top === bottom;
    const under = !isLine && this.isEmpty({ top: bottom, left, bottom, right });
    const beside = left < right && this.isEmpty({ top, left: right, bottom, right });
    const last = { row: under ? bottom - 1 : bottom, col: beside ? right - 1 : right };
    const has = (range: Range) => {
      for (let row = range.top; row <= range.bottom; row++)
        for (let col = range.left; col <= range.right; col++) if (isNumber(row, col)) return true;
      return false;
    };
    if (isLine || beside) {
      let to = last.col + 1;
      while (to < cols.count && !this.isEmpty({ top, left: to, bottom: last.row, right: to })) to++;
      for (let row = top; row <= last.row; row++) {
        const line = { top: row, left, bottom: row, right: last.col };
        if (has(line)) out.push({ row, col: to, input: sum(line) });
      }
    }
    if (!isLine) {
      let to = last.row + 1;
      while (to < rows.count && !this.isEmpty({ top: to, left, bottom: to, right: last.col })) to++;
      const added = new Set(out.map(({ col }) => col));
      for (let col = left; col <= last.col; col++) {
        const line = { top, left: col, bottom: last.row, right: col };
        if (has(line)) out.push({ row: to, col, input: sum(line) });
      }
      // The sum of the sums beside.
      for (const col of added)
        out.push({ row: to, col, input: sum({ top, left: col, bottom: last.row, right: col }) });
    }
    return out;
  }

  /** The row or column, with the others when whole ones are selected with it. */
  private linesWith(axis: 'row' | 'col', index: number): [from: number, to: number][] {
    const { selection } = this.current;
    const isRow = axis === 'row';
    const lines = selection.ranges
      .filter((r) => (isRow ? coversRows(r, this.current) : coversCols(r, this.current)))
      .map((r): [number, number] => (isRow ? [r.top, r.bottom] : [r.left, r.right]));
    return lines.some(([from, to]) => index >= from && index <= to) ? lines : [[index, index]];
  }

  /** Sets the size of a row or column, and of the others selected with it. */
  resize(axis: 'row' | 'col', index: number, size: number): void {
    this.apply(
      this.linesWith(axis, index).map(([from, to]) =>
        size
          ? { type: 'resize', axis, from, to, size }
          : { type: 'hide', axis, from, to, hidden: true },
      ),
    );
  }

  /** Gives all selected rows or columns one size, in pixels. */
  resizeSelected(axis: 'row' | 'col', size: number): void {
    const lines = this.linesSelected(axis);
    this.apply(lines.map(({ from, to }) => ({ type: 'resize', axis, from, to, size })));
  }

  /** Moves something that floats, or gives it another size. */
  placeFloat({ id, cell, width, height }: Float, to: Placed): void {
    const moved = to.cell.row !== cell.row || to.cell.col !== cell.col;
    if (moved || to.width !== width || to.height !== height)
      this.apply([{ type: 'place', float: id, ...to }]);
  }

  /** A chart for the clipboard. Null where charts cannot be copied. */
  copyFloat({ id, label }: Float): { text: string; html: string } | null {
    const file = this.sheet.floatFile?.(id);
    return file ? copyChart(file, label) : null;
  }

  /** Puts a copied chart on the sheet, and gives its id. The workbook tells why when it does not. */
  pasteFloat(chart: unknown, cell: Cell): string | null {
    const before = new Set(this.sheet.floats?.().map(({ id }) => id));
    this.apply([{ type: 'putChart', chart, cell }]);
    return this.sheet.floats?.().find(({ id }) => !before.has(id))?.id ?? null;
  }

  removeFloat({ id }: Float): void {
    this.apply([{ type: 'lift', float: id }]);
  }

  /** Gives a row or column the size it needs, and each of the others selected with it its own. */
  fit(axis: 'row' | 'col', index: number, sizeOf: (line: number) => number): void {
    const used = this.sheet.used();
    const end = Math.max(index, (axis === 'row' ? used?.bottom : used?.right) ?? 1);
    const edits: SheetEdit[] = [];
    let left = MANY;
    for (const [from, to] of this.linesWith(axis, index))
      for (let i = from; i <= Math.min(to, end) && left; i++, left--) {
        const size = axis === 'row' && this.sizes.rows.fits ? null : sizeOf(i);
        const run = edits.at(-1);
        if (run?.type === 'resize' && run.to === i - 1 && run.size === size) run.to = i;
        else edits.push({ type: 'resize', axis, from: i, to: i, size });
      }
    this.apply(edits);
  }

  /** Replaces what matches in what the cells hold, as one step. Returns how many cells changed. */
  replace(cells: readonly Cell[], query: FindQuery, by: string): number {
    if (this.readOnly || !this.commit({ focus: false })) return 0;
    const { changes: changed } = replaced(this.sheet, cells, query, by);
    this.apply([{ type: 'set', cells: changed }]);
    return changed.length;
  }

  /** The selected cells that hold something, for a summary such as a sum or a count. */
  selectedCells(): Range[] {
    return withinUsed(this.current.selection.ranges, this.sheet.used());
  }
}

const moveBy = (r: Range, down: number, across: number): Range => ({
  top: r.top + down,
  left: r.left + across,
  bottom: r.bottom + down,
  right: r.right + across,
});

/** The selection with no merged cell cut in two. Whole rows and columns stay as they were picked. */
function whole(selection: Selection, bounds: Bounds): Selection {
  const { merges } = bounds;
  if (!merges.ranges.length) return selection;
  const ranges = selection.ranges.map((r) =>
    coversRows(r, bounds) || coversCols(r, bounds) ? r : merges.grow(r),
  );
  let active = merges.first(selection.active);
  if (!ranges.some((r) => contains(r, active.row, active.col))) {
    // A picked line cuts through a merged cell that starts before it: on to a cell of its own.
    const line = ranges.find((r) => contains(r, selection.active.row, selection.active.col));
    const [down, across] = line && coversCols(line, bounds) ? [1, 0] : [0, 1];
    let { row, col } = selection.active;
    while (row < bounds.rows.count && col < bounds.cols.count && merges.covers(row, col))
      [row, col] = [row + down, col + across];
    active = { row, col };
  }
  return { ...selection, ranges, active };
}

/** Adds the brackets a formula leaves open, as Excel does when it is entered. */
export function closeBrackets(text: string): string {
  if (!isFormula(text)) return text;
  let open = 0;
  for (const t of tokenize(text)) if (t.kind === 'op') open += t.text === '(' ? 1 : t.text === ')' ? -1 : 0; // prettier-ignore
  return open > 0 ? text + ')'.repeat(open) : text;
}
