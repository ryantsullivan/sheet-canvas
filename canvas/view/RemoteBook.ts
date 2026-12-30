// The workbook behind a view inside a conversation. The engine holds it, and each question to it goes
// through the app, so nothing answers at once. The parts of the canvas ask as they always do and get
// the last answer meanwhile; what is new comes in one batch, all of one moment, and then they ask again.
import { CallFailed } from '@canvas/design/view';
import { DECIMAL_COMMA } from '../src/numbers';

/** Calls a tool of the engine, and gives its structured answer. */
export type Call = <T>(tool: string, args: object) => Promise<T>;

type Answer = { ok: unknown } | { error: string };

/** What `crates/sheet-canvas/src/view.rs` answers. */
interface Reply {
  version: string;
  ask: (Answer | null)[];
  /** Only when the workbook is not as it was. */
  have?: (Answer | null)[];
  /** The address of the canvas, when its page is there. */
  canvas?: string;
  notSaved?: string;
}

interface Entry {
  /** What it is about, however it was asked. */
  family: string;
  request: object;
  answer: Answer | null;
  /** The version that the answer is of. */
  version: string | null;
  /** The round it was last asked for in. */
  round: number;
  /** The drawing of the page it was last asked for in. */
  turn: number;
}

export interface BookState {
  /** Why nothing new comes in. What shows may be out of date. */
  problem: string | null;
  /** What became of the last filter, when it is not simply set. */
  said: string | null;
  canvas: string | null;
}

interface Filter {
  sheet: string;
  values: readonly [filter: string, value: unknown][];
}

/** How often it asks whether something changed, in ms: while something happens, and later on. */
const SOON = 2_000;
const LATER = 10_000;
/** How long after the last change or the person's last move it goes on asking often. */
const QUIET = 60_000;
/** The longest it waits after a failure. */
const LONGEST = 30_000;
/** The longest that a timer can wait: until something else sets it. */
const NEVER = 2 ** 31 - 1;
/** How many answers it keeps, such as those for cells that were scrolled away. */
const MOST = 300;

export class RemoteBook {
  private readonly entries = new Map<string, Entry>();
  /** The last entry of each family that has an answer, to show until a newer one has. */
  private readonly last = new Map<string, Entry>();
  private readonly listeners = new Set<() => void>();
  private readonly filters: Filter[] = [];
  private state: BookState = { problem: null, said: null, canvas: null };
  private version: string | null = null;
  private round = 0;
  private turn = 0;
  private turning = false;
  private failures = 0;
  private active = Date.now();
  private busy = false;
  /** Whether a filter is on its way. */
  private setting = false;
  private closed = false;
  private seen = true;
  private timer: ReturnType<typeof setTimeout> | undefined;

  constructor(
    private readonly path: string,
    private readonly call: Call,
  ) {}

  getState = (): BookState => this.state;
  /** Hears of new answers and of a new state. */
  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => void this.listeners.delete(listener);
  };

  /**
   * What the engine last said to this, or to the same of the family, and `undefined` when it said
   * nothing yet. It throws what the workbook refuses.
   */
  ask<T>(op: string, request: object, family?: string): T | undefined {
    const asked = { op, ...request };
    const key = JSON.stringify(asked);
    let entry = this.entries.get(key);
    if (!entry) {
      entry = {
        family: family ?? key,
        request: asked,
        answer: null,
        version: null,
        round: 0,
        turn: 0,
      };
      this.entries.set(key, entry);
    }
    // Of a family, only what the page asks for as it is drawn now goes on being answered: a tile that
    // got wider needs its old picture no more, and two tiles of one chart need both of theirs.
    this.turns();
    entry.turn = this.turn;
    if (family)
      for (const other of this.of(family)) if (other.turn !== this.turn) other.round = -Infinity;
    entry.round = this.round;
    if (this.isOld(entry)) this.soon();
    const answer = entry.answer ?? this.last.get(entry.family)?.answer;
    if (!answer) return undefined;
    if ('error' in answer) throw new Error(answer.error);
    return answer.ok as T;
  }

  /**
   * Sets filters and controls of a dashboard, as one step. With `more` it goes on with the last one, as
   * while a slider is dragged: of what still waits, only where it is now counts.
   */
  choose(sheet: string, values: Filter['values'], more = false): void {
    // What became of an earlier one stays until all that were picked with it are set.
    if (this.state.said && !this.filters.length && !this.setting) this.set({ said: null });
    const last = more ? this.filters.at(-1) : undefined;
    const cells = (values: Filter['values']) => values.map(([cell]) => cell).join();
    if (last?.sheet === sheet && cells(last.values) === cells(values)) this.filters.pop();
    this.filters.push({ sheet, values });
    this.touch();
    // Also after a failure: the person should not wait for the next try.
    this.next(0);
  }

  /** The person is doing something here, so what they see should be fresh. */
  touch(): void {
    this.active = Date.now();
  }

  /** Whether anybody can see the view. Nothing is asked while nobody can. */
  watch(seen: boolean): void {
    if (seen === this.seen) return;
    this.seen = seen;
    if (seen) this.next(0);
  }

  /** Asks again now, as after a failure. */
  again(): void {
    this.touch();
    this.next(0);
  }

  close(): void {
    this.closed = true;
    clearTimeout(this.timer);
  }

  /** What is asked before the page is done with what it does now is of one drawing. */
  private turns(): void {
    if (this.turning) return;
    this.turning = true;
    this.turn++;
    queueMicrotask(() => (this.turning = false));
  }

  private *of(family: string) {
    for (const entry of this.entries.values()) if (entry.family === family) yield entry;
  }

  private isOld = (entry: Entry) => !entry.answer || entry.version !== this.version;
  /** Whether it shows now. What asks again after an answer may take a moment to do so. */
  private isUsed = (entry: Entry) => entry.round >= this.round - 1;

  /** Asks as soon as everything that is about to ask has done so. */
  private soon(): void {
    // After a failure the next try has its time already.
    if (!this.failures) this.next(0);
  }

  private next(wait: number): void {
    clearTimeout(this.timer);
    if (!this.closed) this.timer = setTimeout(() => void this.work(), wait);
  }

  private async work(): Promise<void> {
    if (this.busy || this.closed) return;
    this.busy = true;
    const filter = this.filters.shift();
    this.setting = !!filter;
    const used = [...this.entries.values()].filter(this.isUsed);
    const ask = used.filter(this.isOld);
    const have = used.filter((entry) => !this.isOld(entry));
    const args = {
      path: this.path,
      ...(this.version !== null && { version: this.version }),
      ask: ask.map(({ request }) => request),
      have: have.map(({ request }) => request),
    };
    try {
      const reply = filter
        ? await this.call<Reply>('workbook_view_filter', {
            ...args,
            ...filter,
            ...(DECIMAL_COMMA && { decimalComma: true }),
          })
        : await this.call<Reply>('workbook_view', args);
      this.failures = 0;
      if (!this.closed) this.take(reply, ask, have, !!filter);
    } catch (why) {
      const refused = why instanceof CallFailed && why.byTool;
      // A refused filter is an answer too.
      this.failures = filter && refused ? 0 : this.failures + 1;
      const words = refused
        ? why.message
        : filter
          ? 'The workbook does not answer, so the filter may not be set.'
          : 'The workbook does not answer.';
      // Nobody knows whether a filter was set, so the workbook is asked and not told again.
      if (filter && !refused) this.filters.length = 0;
      this.set(filter ? { said: words } : { problem: words });
    } finally {
      this.busy = false;
      this.setting = false;
      this.next(this.wait());
    }
  }

  private wait(): number {
    if (this.filters.length) return 0;
    if (this.failures && this.seen) return Math.min(SOON * 2 ** (this.failures - 1), LONGEST);
    const old = [...this.entries.values()].some((entry) => this.isUsed(entry) && this.isOld(entry));
    if (!this.failures && old) return 0;
    if (!this.seen) return NEVER;
    return Date.now() - this.active < QUIET ? SOON : LATER;
  }

  private take(reply: Reply, ask: Entry[], have: Entry[], filtered: boolean): void {
    const isNew = reply.version !== this.version;
    if (isNew) this.touch();
    this.version = reply.version;
    const put = (entries: Entry[], answers: (Answer | null)[]) =>
      entries.forEach((entry, at) => {
        const answer = answers[at];
        // Left out for its size. It is asked for again.
        if (!answer) return;
        entry.answer = answer;
        entry.version = reply.version;
        this.last.set(entry.family, entry);
      });
    put(ask, reply.ask);
    if (reply.have) put(have, reply.have);
    if (isNew || ask.length) this.round++;
    this.forget();
    const canvas = reply.canvas ?? null;
    const { problem, said } = this.state;
    const state = { problem: null, said: (filtered && reply.notSaved) || said, canvas };
    if (isNew || ask.length || problem || said !== state.said || canvas !== this.state.canvas)
      this.set(state);
  }

  /** Lets go of what was not asked for the longest. */
  private forget(): void {
    if (this.entries.size <= MOST) return;
    const oldest = [...this.entries].sort(([, a], [, b]) => a.round - b.round);
    for (const [key, entry] of oldest.slice(0, this.entries.size - MOST)) {
      if (this.isUsed(entry)) return;
      this.entries.delete(key);
      if (this.last.get(entry.family) === entry) this.last.delete(entry.family);
    }
  }

  private set(change: Partial<BookState>): void {
    this.state = { ...this.state, ...change };
    for (const listener of [...this.listeners]) listener();
  }
}
