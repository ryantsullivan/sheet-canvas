// @canvas/design/calc: spreadsheet calculation in the page. It loads the WebAssembly build of
// engine/crates/canvas-calc, the code the engine itself runs, so both compute the same values. Only a
// canvas that imports this carries it. See the "Calculation" section of engine/ARCHITECTURE.md.

/** A sheet's position from 0; a row and a column from 1 (A1 is 1, 1). */
export interface CalcCell {
  sheet: number;
  row: number;
  col: number;
}

/** A rectangle of cells, corners included. */
export interface CalcRange {
  sheet: number;
  top: number;
  left: number;
  bottom: number;
  right: number;
}

/**
 * An error a cell can show. `#CIRC!` is a cell that depends on itself, `#UNSUPPORTED!` a formula that
 * uses something Excel has and the engine lacks, and `#ERROR!` a formula that cannot be read.
 */
export type CalcErrorCode =
  | '#NULL!'
  | '#DIV/0!'
  | '#VALUE!'
  | '#REF!'
  | '#NAME?'
  | '#NUM!'
  | '#N/A'
  | '#SPILL!'
  | '#CALC!'
  | '#CIRC!'
  | '#UNSUPPORTED!'
  | '#ERROR!';

/** What a cell shows; `null` is blank. */
export type CalcValue = null | number | string | boolean | { error: CalcErrorCode };

/** What goes in a cell. Text is never read as anything else; a date is its 1900-system serial number. */
export type CalcInput = CalcValue | { formula: string };

export interface CalcWorkbook {
  sheets: {
    name: string;
    cells?: [row: number, col: number, input: CalcInput][];
    /** The rows a person hid. `SUBTOTAL(109,…)` leaves them out and `SUBTOTAL(9,…)` does not. */
    hidden_rows?: number[];
    /** The rows a filter hides. Every `SUBTOTAL` leaves them out. */
    filtered_rows?: number[];
  }[];
  names?: { name: string; refers_to: string; sheet?: number | null }[];
  tables?: {
    name: string;
    range: CalcRange;
    columns: string[];
    header_row?: boolean;
    totals_row?: boolean;
  }[];
  /** Ranges whose values could not be read: every formula that depends on one shows `#ERROR!`. */
  unknown?: CalcRange[];
  /** The IANA time zone of `NOW()` and `TODAY()`; UTC when left out. */
  timezone?: string | null;
}

export interface CalcEdit {
  cell: CalcCell;
  input: CalcInput;
}

export interface CalcResult {
  /** Every cell whose value moved, edited cells included, in order. */
  changed: { cell: CalcCell; before: CalcValue; after: CalcValue }[];
  /** Every formula in the workbook that cannot be computed, and why. */
  failed: {
    cell: CalcCell;
    error: '#UNSUPPORTED!' | '#ERROR!' | '#CIRC!';
    /** The functions, names and tables the engine does not cover, when that is the reason. */
    uses?: string[];
    why: string;
  }[];
}

export interface CalcPrecedents {
  references: { range: CalcRange; name?: string }[];
  /** True when the formula also picks cells as it runs, so `references` may not be all of them. */
  dynamic: boolean;
}

/** One workbook that calculates in the page. */
export interface PageCalc {
  /** Load a workbook in place of the one there, and compute it. */
  load(workbook: CalcWorkbook): CalcResult;
  /** Make edits and compute everything. */
  apply(edits: CalcEdit[]): CalcResult;
  /** Compute again, for `NOW()`, `RAND()` and the like. */
  recalculate(): CalcResult;
  /** What the edits would move, without making them. */
  preview(edits: CalcEdit[]): CalcResult;
  /** The cells of a range that are not blank, in order. */
  read(range: CalcRange): [row: number, col: number, value: CalcValue][];
  precedents(cell: CalcCell): CalcPrecedents;
  dependents(cell: CalcCell): CalcCell[];
}

/** A request the module could not do; the workbook is as it was unless `fatal` is true. */
export class CalcError extends Error {
  /** The module failed and cannot go on. Make a new one and load the workbook again. */
  readonly fatal: boolean;

  constructor(message: string, fatal = false) {
    super(message);
    this.name = 'CalcError';
    this.fatal = fatal;
  }
}

interface Exports {
  memory: WebAssembly.Memory;
  _initialize?: () => void;
  alloc(len: number): number;
  dealloc(ptr: number, len: number): void;
  call(ptr: number, len: number): bigint;
}

/**
 * Start the calculation module. Compile it once (`WebAssembly.compileStreaming`) and make one instance
 * for each open workbook.
 */
export async function createCalc(module: WebAssembly.Module): Promise<PageCalc> {
  const instance = await WebAssembly.instantiate(module, {
    wasi_snapshot_preview1: wasi(() => exports.memory.buffer),
  });
  const exports = instance.exports as unknown as Exports;
  exports._initialize?.();

  let dead = false;
  const ask = <T>(request: object): T => {
    if (dead) throw new CalcError('The calculation stopped. Load the workbook again.', true);
    let text: string;
    try {
      const bytes = new TextEncoder().encode(JSON.stringify(request, finite));
      const ptr = exports.alloc(bytes.length);
      new Uint8Array(exports.memory.buffer, ptr, bytes.length).set(bytes);
      const packed = BigInt.asUintN(64, exports.call(ptr, bytes.length));
      exports.dealloc(ptr, bytes.length);
      const at = Number(packed >> 32n);
      const len = Number(packed & 0xffffffffn);
      text = new TextDecoder().decode(new Uint8Array(exports.memory.buffer, at, len));
      exports.dealloc(at, len);
    } catch {
      // A failure inside the module ends the instance: its memory can no longer be trusted.
      dead = true;
      throw new CalcError('The calculation stopped. Load the workbook again.', true);
    }
    const answer = JSON.parse(text) as { ok: T } | { error: string };
    if ('error' in answer) throw new CalcError(answer.error);
    return answer.ok;
  };

  return {
    load: (workbook) => ask({ op: 'load', workbook }),
    apply: (edits) => ask({ op: 'apply', edits }),
    recalculate: () => ask({ op: 'recalculate' }),
    preview: (edits) => ask({ op: 'preview', edits }),
    read: (range) => ask({ op: 'read', range }),
    precedents: (cell) => ask({ op: 'precedents', cell }),
    dependents: (cell) => ask({ op: 'dependents', cell }),
  };
}

/** JSON has no NaN or infinity and would write them as null, a blank cell. In a sheet they are #NUM!. */
const finite = (_key: string, value: unknown) =>
  typeof value === 'number' && !Number.isFinite(value) ? { error: '#NUM!' } : value;

const OK = 0;
const BAD_DESCRIPTOR = 8;

class ModuleStopped extends Error {}

/**
 * The few WASI calls the module makes: a clock, randomness, and somewhere to put the message when it
 * fails. There are no files, no environment and no arguments.
 */
function wasi(memory: () => ArrayBuffer): WebAssembly.ModuleImports {
  const view = () => new DataView(memory());
  let line = '';
  return {
    clock_time_get(id: number, _precision: bigint, out: number) {
      // 0 is the wall clock; the others only have to run forwards.
      const ms = id === 0 ? Date.now() : performance.now();
      view().setBigUint64(out, BigInt(Math.round(ms * 1000)) * 1000n, true);
      return OK;
    },
    random_get(ptr: number, len: number) {
      // One call may ask for at most 65,536 bytes.
      for (let at = 0; at < len; at += 65536) {
        crypto.getRandomValues(new Uint8Array(memory(), ptr + at, Math.min(65536, len - at)));
      }
      return OK;
    },
    environ_sizes_get(count: number, size: number) {
      view().setUint32(count, 0, true);
      view().setUint32(size, 0, true);
      return OK;
    },
    environ_get: () => OK,
    fd_write(fd: number, parts: number, count: number, written: number) {
      if (fd !== 1 && fd !== 2) return BAD_DESCRIPTOR;
      let total = 0;
      for (let i = 0; i < count; i++) {
        const ptr = view().getUint32(parts + i * 8, true);
        const len = view().getUint32(parts + i * 8 + 4, true);
        line += new TextDecoder().decode(new Uint8Array(memory(), ptr, len));
        total += len;
      }
      view().setUint32(written, total, true);
      const lines = line.split('\n');
      line = lines.pop() ?? '';
      for (const text of lines) if (text) console.error(text);
      return OK;
    },
    proc_exit(code: number) {
      throw new ModuleStopped(`The calculation module stopped (${code}).`);
    },
  };
}
