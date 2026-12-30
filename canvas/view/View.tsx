import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
  type KeyboardEvent,
  type ReactNode,
  type RefObject,
} from 'react';
import { Button, THE_AI } from '@canvas/design';
import type { Host } from '@canvas/design/view';
import { ExternalLink } from '@canvas/design/icons';
import { ChartCard, Dashboard, type Explained } from '@sheet-canvas/dashboard';
import {
  FormulaBar,
  Grid,
  useGrid,
  useSheetVersion,
  type GridController,
  type GridHandle,
  type Range,
  type SheetLook,
} from '@sheet-canvas/grid';
import type { SheetInfo } from '../src/workbook';
import { RemoteBook } from './RemoteBook';
import { useFar } from './useFar';
import { RemoteDashboard, chartsOf, remoteSheet } from './sources';

/** What `show_workbook` answered. */
interface Opened {
  path: string;
  name?: string | null;
  sheet: string;
  sheetId: string;
  dashboard: boolean;
  /** Where on the sheet to go. */
  at?: Range;
}

interface BookAnswer {
  name: string;
  sheets: SheetInfo[];
  problem: string | null;
}
type Look = SheetLook & { note: string | null };

/** How long the engine may take to answer what shows, in ms. */
const PATIENCE = 30_000;
/** The most of a view that stands in the conversation, in pixels. */
const MOST = 620;
/** The most of a sheet's cells there. */
const MOST_CELLS = 420;
/** What is this little more than the most is not worth a button. */
const SLACK = 80;

const Said = ({ children }: { children: ReactNode }) => (
  <p className="cv-said" role="status">
    {children}
  </p>
);

/** A page for the inside of a conversation: one workbook, as the app around it has room. */
export function View({ host }: { host: Host }) {
  const { context, opened, cancelled } = useSyncExternalStore(host.subscribe, host.getState);
  const root = useRef<HTMLElement>(null);
  const full = context.displayMode === 'fullscreen';
  // In the conversation the frame is as high as the view, and on the full screen the other way around.
  useLayoutEffect(() => (full ? undefined : host.fit(root.current!)), [host, full]);

  const place = opened?.structuredContent as Opened | undefined;
  let what: ReactNode;
  if (opened?.isError || (opened && !place?.path))
    what = <Said>{opened.content?.find((part) => part.text)?.text ?? 'There is no workbook to show.'}</Said>; // prettier-ignore
  else if (place && !host.callsTools)
    what = <Said>This app cannot show a workbook here. Ask {THE_AI} for a picture of it instead.</Said>; // prettier-ignore
  else if (place) what = <Workbook host={host} place={place} full={full} />;
  else what = <Said>{cancelled ? 'The workbook was not opened.' : 'Opening the workbook'}</Said>;
  return (
    <main className="cv" data-full={full || undefined} ref={root}>
      {what}
    </main>
  );
}

function Workbook({ host, place, full }: { host: Host; place: Opened; full: boolean }) {
  const { path } = place;
  const book = useMemo(
    () =>
      new RemoteBook(path, <T,>(tool: string, args: object) =>
        // The app may ask the person before it sets a filter, but what only reads is asked again.
        host.call<T>(tool, args, tool === 'workbook_view' ? PATIENCE : undefined),
      ),
    [host, path],
  );
  const root = useRef<HTMLDivElement>(null);
  useWatched(book, root);
  useEffect(() => host.onEnd(() => book.close()), [host, book]);

  const state = useSyncExternalStore(book.subscribe, book.getState);
  const [sheet, setSheet] = useState(place.sheetId);
  /** What could not be done just now. */
  const [failed, setFailed] = useState<string | null>(null);
  const attempt = useCallback((doing: Promise<void>) => {
    setFailed(null);
    doing.catch((why: Error) => setFailed(why.message));
  }, []);

  const about = book.ask<BookAnswer>('workbook', {});
  const look = book.ask<Look>('look', {});
  const sheets = about?.sheets.filter((one) => !one.hidden || one.id === place.sheetId) ?? [];
  const open = sheets.find((one) => one.id === sheet);
  const canGrow = !full && host.shows('fullscreen');
  const grow = () => attempt(host.show('fullscreen'));
  const { canvas } = state;
  const explain =
    host.takesMessages &&
    ((what: Explained) => {
      const from = 'cell' in what ? what.cell : `the tile ${what.tile} of ${open?.name}`;
      attempt(host.say(`Explain where the number in ${from} comes from, in ${path}.`));
    });
  const notes = [
    state.problem && `${state.problem} What you see may be out of date.`,
    failed,
    state.said,
    about?.problem,
    look?.note,
  ].filter(Boolean);

  let body: ReactNode;
  if (!about || !look)
    body = state.problem ? (
      <div className="cv-said">
        <p role="alert">{state.problem}</p>
        <Button size="sm" onClick={() => book.again()}>
          Try again
        </Button>
      </div>
    ) : (
      <Said>Opening the workbook</Said>
    );
  else if (!open) body = <Said>This sheet is not in the workbook any more.</Said>;
  else if (open.dashboard && !(place.at && open.id === place.sheetId))
    body = <Board key={open.id} id={open.id} book={book} onExplain={explain || undefined} />;
  else
    body = (
      <Sheet
        key={open.id}
        id={open.id}
        name={open.name}
        book={book}
        look={look}
        full={full}
        canGrow={canGrow}
        onSay={setFailed}
        at={open.id === place.sheetId ? place.at : undefined}
      />
    );
  return (
    <div className="cv-book" ref={root}>
      <header className="cv-bar">
        <p className="cv-name">
          <strong>{about?.name || place.name || path.split('/').at(-1)}</strong>
          {open && !open.dashboard && !(full && sheets.length > 1) && <span>{open.name}</span>}
        </p>
        {canGrow && (
          <Button size="sm" onClick={grow}>
            Full screen
          </Button>
        )}
        {canvas && host.opensLinks && (
          <Button size="sm" variant="ghost" onClick={() => attempt(host.openLink(canvas))}>
            <ExternalLink size={14} aria-hidden />
            Open in canvas
          </Button>
        )}
      </header>
      <div className="cv-notes" role="status">
        {notes.map((note) => (
          <p key={note}>{note}</p>
        ))}
      </div>
      <Room full={full} most={roomFor(host)} onAll={canGrow ? grow : undefined}>
        {body}
      </Room>
      {(full || !host.shows('fullscreen')) && sheets.length > 1 && (
        <Tabs sheets={sheets} open={sheet} onOpen={setSheet} />
      )}
    </div>
  );
}

/** How high the app lets the view be, less what is around the workbook. */
const roomFor = (host: Host) =>
  Math.max(Math.min(MOST, (host.getState().context.containerDimensions?.maxHeight ?? Infinity) - 90), 200); // prettier-ignore

/** Asks for nothing while nobody can see the view, and often while somebody uses it. */
function useWatched(book: RemoteBook, root: RefObject<HTMLElement | null>) {
  useEffect(() => {
    let inView = true;
    const look = () => book.watch(inView && document.visibilityState === 'visible');
    const observer = new IntersectionObserver((all) => {
      inView = all.at(-1)!.isIntersecting;
      look();
    });
    observer.observe(root.current!);
    document.addEventListener('visibilitychange', look);
    const touch = () => book.touch();
    const uses = ['pointerdown', 'keydown', 'focusin'];
    for (const use of uses) addEventListener(use, touch);
    return () => {
      observer.disconnect();
      document.removeEventListener('visibilitychange', look);
      for (const use of uses) removeEventListener(use, touch);
    };
  }, [book, root]);
}

/** Shows no more than fits a conversation, and a way to the rest. On the full screen it scrolls. */
function Room({
  full,
  most,
  onAll,
  children,
}: {
  full: boolean;
  most: number;
  /** Shows it all somewhere else. Without it, it grows here. */
  onAll?: (() => void) | undefined;
  children: ReactNode;
}) {
  const inner = useRef<HTMLDivElement>(null);
  const [high, setHigh] = useState(0);
  const [all, setAll] = useState(false);
  useLayoutEffect(() => {
    const take = () => setHigh(inner.current!.offsetHeight);
    const observer = new ResizeObserver(take);
    observer.observe(inner.current!);
    take();
    return () => observer.disconnect();
  }, []);
  const short = !full && !all;
  const cut = short && high > most + SLACK;
  return (
    <div className="cv-room" data-short={short || undefined} data-cut={cut || undefined}>
      <div
        className="cv-part"
        // Before it is measured too, or the conversation would jump.
        style={short ? { maxHeight: cut ? most : most + SLACK } : undefined}
        // Whoever gets to what is cut off with the keyboard sees it. The browser may have scrolled there.
        onFocus={({ target, currentTarget: part }) => {
          const below = target.getBoundingClientRect().bottom - part.getBoundingClientRect().bottom;
          if (cut && (part.scrollTop > 0 || below > 0)) setAll(true);
        }}
      >
        <div ref={inner}>{children}</div>
      </div>
      {cut && (
        <div className="cv-rest">
          <Button size="sm" onClick={onAll ?? (() => setAll(true))}>
            Show the rest
          </Button>
        </div>
      )}
    </div>
  );
}

function Board(props: {
  id: string;
  book: RemoteBook;
  onExplain?: ((what: Explained) => void) | undefined;
}) {
  const { id, book, onExplain } = props;
  const source = useMemo(() => new RemoteDashboard(id, book), [id, book]);
  useSyncExternalStore(source.subscribe, source.version);
  let ready = true;
  try {
    ready = !!source.first();
  } catch {
    // The dashboard says why.
  }
  if (!ready) return <Said>Opening the dashboard</Said>;
  return <Dashboard source={source} {...(onExplain && { onExplain })} />;
}

function Sheet(props: {
  id: string;
  name: string;
  book: RemoteBook;
  look: SheetLook;
  full: boolean;
  /** Whether there is a full screen for the rest of the cells. */
  canGrow: boolean;
  /** Says why something could not be done. */
  onSay: (what: string | null) => void;
  at?: Range | undefined;
}) {
  const { id, name, book, look, full, canGrow, onSay, at } = props;
  const sheet = useMemo(() => remoteSheet(id, book), [id, book]);
  useEffect(() => book.subscribe(() => sheet.changed()), [book, sheet]);
  const grid = useGrid(sheet, true);
  const version = useSheetVersion(sheet);
  const far = useFar(grid, sheet, id, book, onSay);
  const charts = useMemo(() => chartsOf(book), [book]);
  const ready = !!sheet.name;
  const handle = useRef<GridHandle>(null);
  const height = full || !ready ? undefined : heightFor(grid, at);
  useEffect(() => {
    if (ready && at) grid.selectRange(at);
  }, [ready, grid, at]);
  // Its end first and then its start, so that as much of it shows as there is room for.
  useEffect(() => {
    if (!ready || !at) return;
    const frame = requestAnimationFrame(() => {
      handle.current!.scrollTo({ row: at.bottom, col: at.right });
      handle.current!.scrollTo({ row: at.top, col: at.left });
    });
    return () => cancelAnimationFrame(frame);
  }, [ready, at, height]);
  if (!ready) return <Said>Opening the sheet</Said>;
  return (
    <div
      className="cv-sheet"
      // A frame that scrolls inside a conversation catches the wheel of whoever only passes by.
      data-still={(!full && canGrow) || undefined}
      style={{ height }}
    >
      {full && <FormulaBar grid={grid} />}
      <div className="cv-grid" {...far}>
        <Grid
          ref={handle}
          grid={grid}
          label={name}
          look={look}
          renderFloat={(float) => (
            <ChartCard source={charts} version={version} chart={float.id} label={float.label} />
          )}
        />
      </div>
    </div>
  );
}

/** As high as the cells there are, or those it goes to. */
function heightFor(grid: GridController, at: Range | undefined): number {
  const { rows, frozen } = grid.state;
  const { sheet } = grid;
  const floats = sheet.floats?.() ?? [];
  const cells = at
    ? rows.start(frozen.rows + 1) + rows.end(at.bottom) - rows.start(at.top) + 48
    : Math.max(
        rows.start((sheet.used()?.bottom ?? 0) + 3),
        ...floats.map((float) => rows.start(float.cell.row) + float.height + 24),
      );
  return Math.min(Math.max(cells + 40, 180), MOST_CELLS);
}

/** The sheets along the bottom, as on the canvas, only to go to. */
function Tabs(props: { sheets: SheetInfo[]; open: string; onOpen: (id: string) => void }) {
  const { sheets, open, onOpen } = props;
  const list = useRef<HTMLDivElement>(null);
  const at = sheets.findIndex((sheet) => sheet.id === open);
  const keys = (e: KeyboardEvent) => {
    const { length } = sheets;
    const to = { ArrowLeft: (at - 1 + length) % length, ArrowRight: (at + 1) % length, Home: 0, End: length - 1 }[e.key]; // prettier-ignore
    if (to === undefined || e.altKey || e.ctrlKey || e.metaKey) return;
    e.preventDefault();
    onOpen(sheets[to]!.id);
    (list.current!.children[to] as HTMLElement).focus();
  };
  return (
    <div className="cv-tabs" role="tablist" aria-label="Sheets" ref={list} onKeyDown={keys}>
      {sheets.map(({ id, name }, i) => (
        <button
          key={id}
          type="button"
          role="tab"
          aria-selected={id === open}
          tabIndex={i === Math.max(at, 0) ? 0 : -1}
          onClick={() => onOpen(id)}
        >
          {name}
        </button>
      ))}
    </div>
  );
}
