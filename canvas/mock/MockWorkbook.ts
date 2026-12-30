import { NEUTRAL_LOOK, type SheetSource } from '@sheet-canvas/grid';
import { MockSheet, bookingsSheet, planSheet, stylesSheet } from '@sheet-canvas/grid/mock';
import type { Place, SheetInfo, SheetsEdit, WorkbookSource, WorkbookState } from '../src/workbook';

const FORMATS = { staff: '#,##0" staff"' };

type Step = { id: string; on: MockSheet[] } | { sheets: readonly SheetInfo[] } | { name: string };

/** A workbook in memory, to build and test the page on. Sheets do not read from each other. */
export class MockWorkbook implements WorkbookSource {
  private readonly held = new Map<string, SheetSource>();
  private readonly listeners = new Set<() => void>();
  private done: Step[] = [];
  private undone: Step[] = [];
  /** What the page last said about where the person is. */
  place: Place | null = null;
  private state: WorkbookState = {
    connection: 'connected',
    ready: true,
    name: 'Harbour Kayaks',
    sheets: [],
    look: NEUTRAL_LOOK,
    formats: FORMATS,
    notice: null,
    claude: null,
    canUndo: false,
    canRedo: false,
  };

  constructor(rows = 5000) {
    const sheets = [
      { id: 'plan', name: 'Plan', sheet: planSheet() },
      { id: 'bookings', name: 'Bookings', sheet: bookingsSheet(rows) },
      { id: 'styles', name: 'Styles', sheet: stylesSheet() },
    ];
    for (const { id, sheet } of sheets) this.hold(id, sheet);
    this.set({ sheets: sheets.map(({ id, name }) => ({ id, name })) });
  }

  getState = () => this.state;
  subscribe = (listener: () => void) => {
    this.listeners.add(listener);
    return () => void this.listeners.delete(listener);
  };
  /** Stands in for the engine and for Claude. */
  set = (change: Partial<WorkbookState>) => {
    this.state = { ...this.state, ...change };
    // On the sheet itself, not on what `hold` puts in front of it: its formulas may name it.
    for (const { id, name } of change.sheets ?? [])
      (Object.getPrototypeOf(this.sheet(id)) as MockSheet).name = name;
    for (const listener of [...this.listeners]) listener();
  };

  sheet = (id: string): SheetSource => {
    if (!this.held.has(id)) this.hold(id, new MockSheet());
    return this.held.get(id)!;
  };
  share = (place: Place) => void (this.place = place);

  /** Undo runs through the workbook, over all its sheets. */
  private hold(id: string, sheet: MockSheet): void {
    sheet.formats = FORMATS;
    const source = Object.create(sheet) as MockSheet;
    source.apply = (edits) => {
      sheet.apply(edits);
      this.did({ id, on: [sheet] });
    };
    source.undo = this.undo;
    source.redo = this.redo;
    this.held.set(id, source);
  }

  private did(step: Step): void {
    this.done.push(step);
    this.undone = [];
    this.set({ canUndo: true, canRedo: false });
  }

  apply = (edit: SheetsEdit) => {
    const { sheets, name } = this.state;
    if (edit.type === 'title') {
      this.did({ name });
      return this.set({ name: edit.name });
    }
    // The mock has no names to change.
    if (edit.type === 'name') return;
    this.did({ sheets });
    const change = (id: string, to: Partial<SheetInfo>) =>
      sheets.map((s) => (s.id === id ? { ...s, ...to } : s));
    let next: SheetInfo[];
    if (edit.type === 'add')
      next = sheets.toSpliced(edit.at ?? sheets.length, 0, { id: edit.id, name: edit.name }); // prettier-ignore
    else if (edit.type === 'duplicate')
      next = sheets.toSpliced(sheets.findIndex((s) => s.id === edit.from) + 1, 0, { id: edit.id, name: edit.name }); // prettier-ignore
    else if (edit.type === 'rename') next = change(edit.id, { name: edit.name });
    else if (edit.type === 'hide') next = change(edit.id, { hidden: edit.hidden });
    else {
      next = sheets.filter((s) => s.id !== edit.id);
      if (edit.type === 'move')
        next.splice(
          edit.to,
          0,
          sheets.find((s) => s.id === edit.id)!,
        );
    }
    this.set({ sheets: next });
  };

  applyTogether: WorkbookSource['applyTogether'] = (changes) => {
    const on = changes.map(({ sheet, edits }) => {
      const mock = Object.getPrototypeOf(this.sheet(sheet)) as MockSheet;
      mock.apply(edits);
      return mock;
    });
    if (changes[0]) this.did({ id: changes[0].sheet, on });
  };

  private turn(from: Step[], to: Step[], way: 'undo' | 'redo'): string | undefined {
    const step = from.pop();
    if (!step) return undefined;
    let changed: string | undefined;
    if ('on' in step) {
      changed = step.id;
      to.push(step);
      for (const sheet of step.on) sheet[way]();
    } else if ('name' in step) {
      to.push({ name: this.state.name });
      this.set({ name: step.name });
    } else {
      const { sheets } = this.state;
      changed = step.sheets.find((s) => !sheets.includes(s))?.id;
      to.push({ sheets });
      this.set({ sheets: step.sheets });
    }
    this.set({ canUndo: this.done.length > 0, canRedo: this.undone.length > 0 });
    return changed;
  }
  undo = () => this.turn(this.done, this.undone, 'undo');
  redo = () => this.turn(this.undone, this.done, 'redo');
}
