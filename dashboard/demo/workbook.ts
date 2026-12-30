// An open workbook for the demo: the real one, as WebAssembly, on the document of an example.
import type { Asked, Board, DashboardSource, Drawing, FilterValue, Theme } from '../src';

interface Calls {
  memory: WebAssembly.Memory;
  alloc(len: number): number;
  dealloc(ptr: number, len: number): void;
  call(ptr: number, len: number): bigint;
  receive(ptr: number, len: number, restart: number): bigint;
}

/** The few system calls that the module makes: the clock, random numbers and its last words. */
function system(memory: () => ArrayBuffer): WebAssembly.ModuleImports {
  const view = () => new DataView(memory());
  return {
    clock_time_get(_id: number, _precision: bigint, out: number) {
      view().setBigUint64(out, BigInt(Date.now()) * 1_000_000n, true);
      return 0;
    },
    random_get(ptr: number, len: number) {
      crypto.getRandomValues(new Uint8Array(memory(), ptr, len));
      return 0;
    },
    environ_sizes_get(count: number, size: number) {
      view().setUint32(count, 0, true);
      view().setUint32(size, 0, true);
      return 0;
    },
    environ_get: () => 0,
    fd_write(_fd: number, parts: number, count: number, written: number) {
      let total = 0;
      for (let i = 0; i < count; i++) {
        const ptr = view().getUint32(parts + i * 8, true);
        const len = view().getUint32(parts + i * 8 + 4, true);
        console.error(new TextDecoder().decode(new Uint8Array(memory(), ptr, len)));
        total += len;
      }
      view().setUint32(written, total, true);
      return 0;
    },
    proc_exit() {
      throw new Error('The workbook stopped.');
    },
  };
}

export class DemoWorkbook implements DashboardSource {
  private at = 0;
  private listeners = new Set<() => void>();

  private constructor(
    private calls: Calls,
    private sheet: string,
  ) {}

  static async open(sheet: string, name = 'kayaks'): Promise<DemoWorkbook> {
    const bytes = async (path: string) => (await fetch(path)).arrayBuffer();
    const [module, document] = await Promise.all([bytes('/sheet.wasm'), bytes(`/${name}.bin`)]);
    let calls: Calls | null = null;
    const imports = { wasi_snapshot_preview1: system(() => calls!.memory.buffer) };
    const { instance } = await WebAssembly.instantiate(module, imports);
    calls = instance.exports as unknown as Calls;
    (instance.exports as { _initialize?: () => void })._initialize?.();
    const book = new DemoWorkbook(calls, sheet);
    book.ask({ op: 'open', year: 2026, dayFirst: false, chance: 7, calculate: true });
    book.send(new Uint8Array(document), (ptr, len) => calls.receive(ptr, len, 1));
    return book;
  }

  private send<T>(request: Uint8Array, call: (ptr: number, len: number) => bigint): T {
    const { alloc, dealloc, memory } = this.calls;
    const ptr = alloc(request.length);
    new Uint8Array(memory.buffer, ptr, request.length).set(request);
    const packed = call(ptr, request.length);
    dealloc(ptr, request.length);
    const [at, len] = [Number(packed >> 32n), Number(packed & 0xffffffffn)];
    const text = new TextDecoder().decode(new Uint8Array(memory.buffer, at, len));
    dealloc(at, len);
    const answer = JSON.parse(text) as { ok: T } | { error: string };
    if ('error' in answer) throw new Error(answer.error);
    return answer.ok;
  }

  ask<T>(request: object): T {
    return this.send(new TextEncoder().encode(JSON.stringify(request)), this.calls.call);
  }

  private changed() {
    this.at++;
    this.listeners.forEach((listener) => listener());
  }

  /** Types into cells, as someone else at work in the workbook would. */
  type(sheet: string, cells: { row: number; col: number; input: string }[]) {
    this.ask({ op: 'apply', sheet, edits: [{ type: 'set', cells }] });
    this.changed();
  }

  undo() {
    this.ask({ op: 'undo' });
    this.changed();
  }

  version = () => this.at;
  subscribe = (listener: () => void) => {
    this.listeners.add(listener);
    return () => void this.listeners.delete(listener);
  };
  board = (asked: Asked) => this.ask<Board>({ op: 'dashboard', sheet: this.sheet, asked });
  choose = (values: readonly { filter: string; value: FilterValue }[], more = false) => {
    const pairs = values.map(({ filter, value }) => [filter, value]);
    this.ask({ op: 'filter', sheet: this.sheet, values: pairs, more });
    this.changed();
  };
  chart = (chart: string, theme: Theme, width: number, height: number) =>
    this.ask<Drawing>({ op: 'chart', chart, theme, frame: { width, height } });
  spark = (values: readonly unknown[], theme: Theme, width: number, height: number) =>
    this.ask<string | null>({ op: 'spark', values, theme, width, height });
  csv = (tile: string, asked: Asked) =>
    this.ask<string>({ op: 'csv', sheet: this.sheet, tile, asked });
}
