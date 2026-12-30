// The page's own workbook: `crates/sheet-wasm`, the code the server runs too, as WebAssembly.
import type { BookName } from '../workbook';
import type {
  Float,
  OutlineRun,
  Range,
  SheetLimit,
  SheetRule,
  SheetTable,
} from '@sheet-canvas/grid';

/** What the module refused, in words for the person. The workbook is as it was. */
export class Refused extends Error {}

/** The module failed inside and cannot go on: its memory can no longer be trusted. */
export class Stopped extends Error {}

export interface OpenRequest {
  kit?: unknown;
  timezone?: string;
  /** This year, for a date typed without one. */
  year: number;
  dayFirst: boolean;
  /** Whether 3,5 is three and a half. */
  decimalComma?: boolean;
  /** A random whole number. */
  chance: number;
  /** False after the calculation failed: then every formula shows an error. */
  calculate: boolean;
}

/** What of the person's was not done again, because someone else changed the same meanwhile. */
export interface LeftOut {
  /** As `Plan!B4`. */
  cells: string[];
  /** Whether there is something that is no cell. */
  others: boolean;
  /** How many cells were typed in rows or columns that did not come back either. */
  unplaced: number;
}

/** One open workbook. Every call answers at once. */
export interface Workbook {
  ask<T>(op: string, request?: object): T;
  /** Takes in a document update, and says whether anything changed. */
  receive(update: Uint8Array): boolean;
  /** Takes in the whole document of a new connection, and does again what the person did without one. */
  restart(update: Uint8Array): LeftOut;
  /** The person's next change for the server, as a document update. */
  send(): Uint8Array<ArrayBuffer> | null;
}

interface Exports {
  memory: WebAssembly.Memory;
  _initialize?: () => void;
  alloc(len: number): number;
  dealloc(ptr: number, len: number): void;
  call(ptr: number, len: number): bigint;
  receive(ptr: number, len: number, restart: number): bigint;
  send(): bigint;
}

/** One instance of the module, that no workbook is open in yet. */
export type Instance = Exports;

/**
 * Chromium makes an instance of a module over 8 MB only this way, and not at once. `NOW` and `TODAY`
 * stand still at `moment`, when there is one.
 */
export async function instantiate(module: WebAssembly.Module, moment?: number): Promise<Instance> {
  const memory = () => (made.exports as unknown as Exports).memory.buffer;
  const made: WebAssembly.Instance = await WebAssembly.instantiate(module, {
    wasi_snapshot_preview1: wasi(memory, moment === undefined ? Date.now : () => moment),
  });
  return made.exports as unknown as Exports;
}

/** Instances kept ready, since a workbook that stops needs another one in the same moment. */
export class Spares {
  private readonly ready: Instance[] = [];
  /** How many are being made. */
  private making = 0;

  private constructor(private readonly module: WebAssembly.Module) {}

  /** With all of them made, so that a workbook that stops while it first opens has them too. */
  static async of(module: WebAssembly.Module): Promise<Spares> {
    const spares = new Spares(module);
    // The one for the workbook itself is all that it cannot open without.
    const own = await instantiate(module);
    await spares.fill();
    spares.ready.unshift(own);
    return spares;
  }

  take(): Instance {
    const instance = this.ready.shift();
    void this.fill();
    if (!instance) throw new Stopped('No other instance is ready.');
    return instance;
  }

  /** Whether there is one to try something on, and enough left for the workbook itself. */
  get hasExtra(): boolean {
    return this.ready.length >= SPARES;
  }

  /** Has as many ready as there should be. One that cannot be made is tried again after a while. */
  private async fill(): Promise<void> {
    const missing = SPARES - this.ready.length - this.making;
    await Promise.all(Array.from({ length: Math.max(missing, 0) }, () => this.make()));
  }

  private async make(): Promise<void> {
    this.making++;
    try {
      this.ready.push(await instantiate(this.module));
    } catch {
      // For want of memory, perhaps.
      setTimeout(() => void this.fill(), RETRY);
    } finally {
      this.making--;
    }
  }
}
/**
 * For a stop, one that calculates and one that does not, and one for another stop right after. The last
 * is to try suggestions on.
 */
const SPARES = 4;
/** How long after a failure another instance is tried. */
const RETRY = 10_000;

/** Opens a workbook in an instance, which is for that one alone. */
export function start(exports: Instance, open: OpenRequest): Workbook {
  let dead = false;

  const run = (work: () => bigint): Uint8Array<ArrayBuffer> => {
    if (dead) throw new Stopped('The workbook stopped in this page.');
    try {
      const packed = BigInt.asUintN(64, work());
      const ptr = Number(packed >> 32n);
      const len = Number(packed & 0xffffffffn);
      const answer = new Uint8Array(exports.memory.buffer, ptr, len).slice();
      exports.dealloc(ptr, len);
      return answer as Uint8Array<ArrayBuffer>;
    } catch {
      dead = true;
      throw new Stopped('The workbook stopped in this page.');
    }
  };
  const give = (bytes: Uint8Array, to: (ptr: number, len: number) => bigint) =>
    run(() => {
      const ptr = exports.alloc(bytes.length);
      new Uint8Array(exports.memory.buffer, ptr, bytes.length).set(bytes);
      const packed = to(ptr, bytes.length);
      exports.dealloc(ptr, bytes.length);
      return packed;
    });
  const read = <T>(answer: Uint8Array): T => {
    const said = JSON.parse(new TextDecoder().decode(answer)) as { ok: T } | { error: string };
    if ('error' in said) throw new Refused(said.error);
    return said.ok;
  };

  const workbook: Workbook = {
    ask: <T>(op: string, request: object = {}) => {
      const bytes = new TextEncoder().encode(JSON.stringify({ ...request, op }));
      return read<T>(give(bytes, (ptr, len) => exports.call(ptr, len)));
    },
    receive: (update) => read<boolean>(give(update, (ptr, len) => exports.receive(ptr, len, 0))),
    restart: (update) => read<LeftOut>(give(update, (ptr, len) => exports.receive(ptr, len, 1))),
    send: () => {
      const update = run(() => exports.send());
      return update.length ? update : null;
    },
  };
  exports._initialize?.();
  workbook.ask('open', open);
  return workbook;
}

/** Rows or columns as the module gives them: a size of 0 is hidden. */
export interface Sizes {
  count: number;
  size: number;
  bands: [from: number, to: number, size: number][];
  /** The groups, whose closed ones have their usual sizes in `bands`. */
  outline: OutlineRun[];
  /** The rows that a filter of a table hides. */
  filtered: [from: number, to: number][];
  /** The rows that are higher than usual only because their text is. */
  grown?: [from: number, to: number, size: number][];
}

/** What the module says about the workbook. */
export interface BookAnswer {
  name: string;
  sheets: { id: string; name: string; hidden?: boolean; dashboard?: boolean }[];
  formats: Record<string, string>;
  kit: { name?: string; version?: string } | null;
  problem: string | null;
  names: BookName[];
  canUndo: boolean;
  canUndoClaude: boolean;
  canRedo: boolean;
}

/** What it says about one sheet. */
export interface SheetAnswer {
  name: string;
  rows: Sizes;
  cols: Sizes;
  frozen: { rows: number; cols: number };
  gridlines: boolean;
  used: Range | null;
  merges: Range[];
  names: { name: string; refersTo: string; range: Range | null }[];
  rules: SheetRule[];
  limits: SheetLimit[];
  tables: SheetTable[];
  floats: Float[];
}

const OK = 0;
const BAD_DESCRIPTOR = 8;

/**
 * The few WASI calls the module makes: a clock, randomness, and somewhere to put the message when it
 * fails. There are no files, no environment and no arguments. `@canvas/design/calc` has the same.
 */
function wasi(memory: () => ArrayBuffer, now: () => number): WebAssembly.ModuleImports {
  const view = () => new DataView(memory());
  let line = '';
  return {
    clock_time_get(id: number, _precision: bigint, out: number) {
      // 0 is the wall clock; the others only have to run forwards.
      const ms = id === 0 ? now() : performance.now();
      view().setBigUint64(out, BigInt(Math.round(ms * 1000)) * 1000n, true);
      return OK;
    },
    random_get(ptr: number, len: number) {
      // One call may ask for at most 65,536 bytes.
      for (let at = 0; at < len; at += 65536)
        crypto.getRandomValues(new Uint8Array(memory(), ptr + at, Math.min(65536, len - at)));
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
      throw new Error(`The module stopped (${code}).`);
    },
  };
}
