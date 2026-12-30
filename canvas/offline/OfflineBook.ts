// The workbook behind a dashboard that was saved as a file. It is the page's own module, on the few
// cells that the dashboard needs, with nobody to share changes with.
import type { DashboardSource, FilterValue } from '@sheet-canvas/dashboard';
import { LiveDashboard } from '../src/live/LiveDashboard';
import { DECIMAL_COMMA } from '../src/numbers';
import { Stopped, instantiate, start, type Instance, type Workbook } from '../src/live/module';

/** What `crates/sheet-canvas/src/offline.rs` writes into the file. */
export interface Saved {
  /** The workbook's name. */
  book: string;
  /** The id of the sheet. */
  sheet: string;
  /** When it was saved, in milliseconds since 1970. */
  at: number;
  timezone: string | null;
  kit: unknown;
  /** The document, in base64. */
  document: string;
}

export function bytes(base64: string): Uint8Array<ArrayBuffer> {
  const text = atob(base64);
  const out = new Uint8Array(text.length);
  for (let at = 0; at < text.length; at++) out[at] = text.charCodeAt(at);
  return out;
}

/** What was compressed into an element of the page. */
export function unpacked(id: string): Response {
  const packed = bytes(document.getElementById(id)!.textContent.trim());
  return new Response(new Blob([packed]).stream().pipeThrough(new DecompressionStream('gzip')));
}

/** How often the module may stop before the page gives up on it. */
const MOST_STOPS = 3;

export class OfflineBook {
  private book: Workbook | null;
  private stops = 0;
  private readonly live: LiveDashboard;
  readonly dashboard: DashboardSource;

  private constructor(
    private readonly module: WebAssembly.Module,
    private readonly saved: Saved,
    /** Called when the page cannot calculate any more. */
    private readonly gone: (why: unknown) => void,
    instance: Instance,
  ) {
    this.book = this.open(instance);
    const ask = <T>(op: string, request: object) => this.ask<T>(op, request);
    const choose = (values: [string, FilterValue][]) => this.choose(values);
    this.live = new LiveDashboard(saved.sheet, { ask, choose }, true);
    this.dashboard = this.live;
  }

  static async open(
    module: WebAssembly.Module,
    saved: Saved,
    gone: (why: unknown) => void,
  ): Promise<OfflineBook> {
    return new OfflineBook(module, saved, gone, await instantiate(module, saved.at));
  }

  private open(instance: Instance): Workbook {
    const { kit, timezone, at } = this.saved;
    const book = start(instance, {
      kit,
      ...(timezone && { timezone }),
      year: new Date(at).getFullYear(),
      dayFirst: false,
      decimalComma: DECIMAL_COMMA,
      chance: crypto.getRandomValues(new Uint32Array(1))[0]!,
      calculate: true,
    });
    book.restart(bytes(this.saved.document));
    return book;
  }

  private ask<T>(op: string, request: object): T | null {
    if (!this.book) return null;
    try {
      return this.book.ask<T>(op, request);
    } catch (e) {
      if (!(e instanceof Stopped)) throw e;
      this.book = null;
      void this.again();
      return null;
    }
  }

  /** Opens the workbook as it was saved in a new instance, since the memory of this one is lost. */
  private async again(): Promise<void> {
    try {
      if (++this.stops > MOST_STOPS) throw new Error('The calculation stopped too often.');
      this.book = this.open(await instantiate(this.module, this.saved.at));
    } catch (why) {
      this.gone(why);
      return;
    }
    this.live.changed();
  }

  private choose(values: [filter: string, value: FilterValue][]): void {
    this.ask('filter', { sheet: this.saved.sheet, values });
    this.live.changed();
  }
}
