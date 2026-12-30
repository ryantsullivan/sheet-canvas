// One dashboard of the live workbook. The module works out what it shows and draws its charts.
import type {
  Asked,
  Board,
  ChartSource,
  DashboardSource,
  Drawing,
  FilterValue,
  Theme,
} from '@sheet-canvas/dashboard';

/** What a dashboard asks of its workbook. */
export interface Book {
  /** Null when the module stopped. It throws what the workbook refuses. */
  ask<T>(op: string, request: object): T | null;
  /** It throws what the workbook refuses. */
  choose(values: [filter: string, value: FilterValue][], more: boolean): void;
}

/** What the workbook answers. It throws where there is no answer. */
export function answerOf<T>(book: Pick<Book, 'ask'>, op: string, request: object): T {
  const answer = book.ask<T>(op, request);
  // The page starts the module again, and then everything is read once more.
  if (answer === null) throw new Error('The calculation stopped and is starting again.');
  return answer;
}

/** The charts of a workbook, wherever they show. */
export const chartsOf = (book: Pick<Book, 'ask'>): ChartSource => ({
  chart: (chart, theme, width, height) =>
    answerOf<Drawing>(book, 'chart', { chart, theme, frame: { width, height } }),
});

export class LiveDashboard implements DashboardSource {
  private at = 0;
  private readonly listeners = new Set<() => void>();

  constructor(
    private readonly sheet: string,
    private readonly book: Book,
    /** Whether nothing that is set here lasts. */
    readonly passing = false,
  ) {}

  /** Tells the dashboard to read the workbook again. */
  changed(): void {
    this.at++;
    for (const listener of [...this.listeners]) listener();
  }

  private ask<T>(op: string, request: object): T {
    return answerOf(this.book, op, request);
  }

  version = (): number => this.at;
  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => void this.listeners.delete(listener);
  };
  board = (asked: Asked): Board => this.ask('dashboard', { sheet: this.sheet, asked });
  choose = (values: readonly { filter: string; value: FilterValue }[], more = false): void =>
    this.book.choose(
      values.map(({ filter, value }) => [filter, value]),
      more,
    );
  chart = (chart: string, theme: Theme, width: number, height: number): Drawing =>
    chartsOf(this.book).chart(chart, theme, width, height);
  spark = (values: readonly unknown[], theme: Theme, width: number, height: number) =>
    this.book.ask<string>('spark', { values, theme, width, height });
  csv = (tile: string, asked: Asked): string => this.ask('csv', { sheet: this.sheet, tile, asked });
}
