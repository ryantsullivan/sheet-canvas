import {
  forwardRef,
  useCallback,
  useEffect,
  useImperativeHandle,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ClipboardEvent,
  type KeyboardEvent,
  type MouseEvent,
  type PointerEvent,
  type ReactNode,
} from 'react';
import { ChevronDown, ICON_SIZE } from '@canvas/design/icons';
import { cellName, single } from './address';
import { chartFrom, pasteFrom } from './clipboard';
import type { GridController } from './controller';
import { Floats, type FloatsHandle } from './Floats';
import { FIELD_PLACED } from './FormulaHelp';
import { FormulaInput } from './FormulaInput';
import { pressKey, type Key } from './keyboard';
import { Mirror, describeCell, describeSelection } from './Mirror';
import { checkRect } from './marks';
import { headerAt, isFilled, type Cell, type Float, type Range } from './model';
import { last } from './selection';
import {
  forgetWidths,
  handleRect,
  onOutline,
  paint,
  neededHeight,
  neededWidth,
  type DrawnLink,
  type GridOverlay,
  headerButton,
} from './paint';
import { FONT_SIZE, NEUTRAL_LOOK, Palette, familyOf, type SheetLook } from './theme';
import { useGridState, useSheetVersion } from './useGrid';
import { LANE, Viewport, type Rect } from './viewport';

const IS_MAC = typeof navigator !== 'undefined' && /Mac|iPhone|iPad/.test(navigator.platform);
/** Browsers stop at about 17 million pixels; past this the scrollbar covers more rows per pixel. */
const MAX_SCROLL = 15_000_000;
const MIN_COL = 24;
const MIN_ROW = 16;

export const keyOf = (e: KeyboardEvent): Key => ({
  key: e.key,
  code: e.code,
  shiftKey: e.shiftKey,
  altKey: e.altKey,
  mod: IS_MAC ? e.metaKey : e.ctrlKey,
});

export interface GridHandle {
  focus(): void;
  /** Scrolls a cell into sight without selecting it or taking the focus. */
  scrollTo(cell: Cell): void;
  /** Selects something that floats, and scrolls it into sight. False when it is not there. */
  focusFloat(id: string): boolean;
  /** Where the visible part of a range is, inside the grid's element, to place a card beside it. */
  rectOf(range: Range): Rect | null;
  /** Makes the selected rows or columns as large as what is in them. */
  fit(axis: 'row' | 'col'): void;
  /** Tells screen readers something, politely, such as what Claude just changed. */
  announce(text: string): void;
}

export interface GridProps {
  grid: GridController;
  /** What the grid is called for assistive technology, such as the sheet's name. */
  label: string;
  /** How cells look, from the brand kit. */
  look?: SheetLook;
  overlays?: readonly GridOverlay[];
  /** The cell under the pointer, for hover cards; null when it leaves the cells. */
  onHover?: (cell: Cell | null) => void;
  /** Ctrl+click on a cell or on words with a link of their own, or Alt+Enter. True when the cell led somewhere, and then it is not selected. */
  onFollow?: (cell: Cell, link?: string) => boolean;
  /** Called when the grid has scrolled or changed size, to move what is placed over it. */
  onView?: () => void;
  /** Draws what floats over the cells, such as a chart. The grid places it, moves it and sizes it. */
  renderFloat?: (float: Float) => ReactNode;
  /** Called for a double click on something that floats. */
  onOpenFloat?: ((float: Float) => void) | undefined;
  /** Called with why the keys for copying did nothing. */
  onRefused?: (why: string) => void;
  /** The menu of a table's header, while it is open. It is drawn in an element that covers the cell. */
  renderHeader?: (cell: Cell) => ReactNode;
  /** Placed over the cells: cards and menus that use `rectOf`. */
  children?: ReactNode;
}

const NO_OVERLAYS: readonly GridOverlay[] = [];
type Drag =
  | { kind: 'cells' | 'point' | 'fill' }
  | { kind: 'move'; from: Cell; add: boolean }
  | { kind: 'lines'; axis: 'row' | 'col'; from: number }
  | { kind: 'resize'; axis: 'row' | 'col'; index: number; start: number };
/** Where a drag began, whether it has gone anywhere, and whether that was in a frozen part. */
interface Press {
  x: number;
  y: number;
  moved: boolean;
  stillX: boolean;
  stillY: boolean;
}
/** A press that moves less than this is a click. */
const SLACK = 3;

/** A spreadsheet grid: cells drawn on a canvas, with real elements for typing and for screen readers. */
export const Grid = forwardRef<GridHandle, GridProps>(function Grid(
  { grid, label, look = NEUTRAL_LOOK, overlays = NO_OVERLAYS, onHover, onFollow, onView, renderFloat, onOpenFloat, onRefused, renderHeader, children },
  outer,
) {
  const { sheet } = grid;
  const state = useGridState(grid);
  const version = useSheetVersion(sheet);
  const root = useRef<HTMLDivElement>(null);
  const scroller = useRef<HTMLDivElement>(null);
  const canvas = useRef<HTMLCanvasElement>(null);
  const field = useRef<HTMLTextAreaElement>(null);
  const editor = useRef<HTMLDivElement>(null);
  const list = useRef<HTMLButtonElement>(null);
  const over = useRef<HTMLDivElement>(null);
  const guide = useRef<HTMLDivElement>(null);
  const floats = useRef<FloatsHandle>(null);
  const palette = useRef<Palette | null>(null);
  const view = useRef<Viewport | null>(null);
  const drawn = useRef<DrawnLink[]>([]);
  const size = useRef({ width: 0, height: 0, ratio: 1 });
  const scroll = useRef({ x: 0, y: 0 });
  const queued = useRef(0);
  const focused = useRef(false);
  const drag = useRef<Drag | null>(null);
  const press = useRef<Press>({ x: 0, y: 0, moved: false, stillX: false, stillY: false });
  const [seen, setSeen] = useState<Range>({ top: 1, left: 1, bottom: 1, right: 1 });
  const [said, setSaid] = useState('');
  useEffect(() => {
    grid.look = look;
    grid.heightOf = (view, width) => {
      const ctx = canvas.current?.getContext('2d');
      return ctx ? neededHeight(ctx, view, look, width) : 0;
    };
  }, [grid, look]);
  const latest = useRef({ look, overlays, onView });
  latest.current = { look, overlays, onView };

  // What floats may reach past the last cell, and is scrolled to as well.
  const floating = renderFloat && sheet.floats?.();
  const { rows, cols } = state;
  const across = Math.max(cols.total, ...(floating ?? []).map((f) => cols.start(f.cell.col) + f.width));
  const down = Math.max(rows.total, ...(floating ?? []).map((f) => rows.start(f.cell.row) + f.height));
  // The sheet can be taller than an element may be. Then the scrollbar is a scale model of it.
  const extent = useMemo(() => {
    const real = { width: across + 80 + LANE * (rows.depth + 1), height: down + 60 + LANE * (cols.depth + 1) };
    return { real, width: Math.min(real.width, MAX_SCROLL), height: Math.min(real.height, MAX_SCROLL) }; // prettier-ignore
  }, [across, down, rows.depth, cols.depth]);
  const scale = useRef({ x: 1, y: 1 });
  // Read when scrolling, so that a new size alone never scrolls back to the selection.
  const real = useRef(extent.real);
  real.current = extent.real;

  const viewNow = useCallback((): Viewport => {
    const s = grid.state;
    const { width, height, ratio } = size.current;
    // On whole pixels, so text and lines stay equally sharp as they move.
    const whole = (v: number) => Math.round(v * ratio) / ratio;
    return new Viewport(s.rows, s.cols, s.frozen, width, height, whole(scroll.current.x), whole(scroll.current.y));
  }, [grid]);

  const draw = useCallback(() => {
    queued.current = 0;
    const el = canvas.current;
    const ctx = el?.getContext('2d', { alpha: false });
    if (!el || !ctx || !size.current.width) return;
    const now = (view.current = viewNow());
    const { ratio } = size.current;
    palette.current ??= new Palette(el);
    drawn.current = [];
    paint({ links: drawn.current, ctx, view: now, state: grid.state, sheet, palette: palette.current, ratio, readOnly: grid.readOnly, focused: focused.current, ...latest.current }); // prettier-ignore
    placeEditor(editor.current, now, grid);
    placeList(list.current, now, grid);
    placeOver(over.current, now, grid);
    floats.current?.place(now);
    latest.current.onView?.();
  }, [grid, sheet, viewNow]);

  const redraw = useCallback(() => {
    queued.current ||= requestAnimationFrame(draw);
  }, [draw]);
  useEffect(() => () => cancelAnimationFrame(queued.current), []);

  // Selecting and typing are drawn in the frame they happen in.
  useLayoutEffect(redraw, [redraw, state, version, look, overlays]);
  // A menu finds its place as it opens, so what it belongs to can't wait for the drawing.
  useLayoutEffect(() => placeOver(over.current, viewNow(), grid), [viewNow, grid, state.header]);

  const scrollTo = useCallback((to: { x: number; y: number }) => {
    const el = scroller.current!;
    const { x, y } = scroll.current;
    if (Math.abs(to.x - x) < 0.5 && Math.abs(to.y - y) < 0.5) return;
    const max = {
        x: Math.max(0, real.current.width - size.current.width),
        y: Math.max(0, real.current.height - size.current.height),
      };
    scroll.current = { x: Math.max(0, Math.min(to.x, max.x)), y: Math.max(0, Math.min(to.y, max.y)) };
    el.scrollLeft = scroll.current.x / scale.current.x;
    el.scrollTop = scroll.current.y / scale.current.y;
    redraw();
  }, [redraw]); // prettier-ignore

  // Size, pixel ratio, theme and fonts.
  useLayoutEffect(() => {
    const el = scroller.current!;
    const measure = () => {
      // The browser rounds these, up as well. A canvas wider than its place would stick out of it.
      const box = el.getBoundingClientRect();
      const width = el.clientWidth - (el.offsetWidth > box.width ? 1 : 0);
      const height = el.clientHeight - (el.offsetHeight > box.height ? 1 : 0);
      const ratio = window.devicePixelRatio || 1;
      size.current = { width, height, ratio };
      grid.room = { width, height };
      const c = canvas.current!;
      const [w, h] = [Math.round(width * ratio), Math.round(height * ratio)];
      if (c.width !== w || c.height !== h) {
        [c.width, c.height] = [w, h];
        c.style.width = `${width}px`;
        c.style.height = `${height}px`;
      }
      const along = (real: number, shown: number, inView: number) =>
        real > shown ? (real - inView) / (shown - inView) : 1;
      scale.current = {
        x: along(extent.real.width, extent.width, width),
        y: along(extent.real.height, extent.height, height),
      };
      // Resizing empties a canvas, so it is drawn again before the browser shows it.
      draw();
    };
    measure();
    const watch = new ResizeObserver(measure);
    watch.observe(el);
    let zoom: MediaQueryList;
    const onZoom = () => {
      measure();
      watchZoom();
    };
    const watchZoom = () => {
      zoom?.removeEventListener('change', onZoom);
      zoom = matchMedia(`(resolution: ${window.devicePixelRatio}dppx)`);
      zoom.addEventListener('change', onZoom);
    };
    watchZoom();
    return () => {
      watch.disconnect();
      zoom.removeEventListener('change', onZoom);
    };
  }, [grid, draw, extent]);

  const family = familyOf(look);
  useEffect(() => {
    const recolor = () => {
      palette.current?.reset();
      redraw();
    };
    recolor();
    const dark = matchMedia('(prefers-color-scheme: dark)');
    dark.addEventListener('change', recolor);
    const contrast = matchMedia('(forced-colors: active)');
    contrast.addEventListener('change', recolor);
    const theme = new MutationObserver(recolor);
    theme.observe(document.documentElement, { attributeFilter: ['data-theme', 'data-kit', 'class', 'style'] });
    // A brand kit's colours arrive as a stylesheet.
    theme.observe(document.head, { childList: true, characterData: true, subtree: true });
    let gone = false;
    const remeasure = () => {
      if (gone) return;
      forgetWidths();
      redraw();
    };
    void Promise.all(
      ['400', '600', 'italic 400'].map((w) => document.fonts.load(`${w} ${FONT_SIZE}px ${family}`, 'A0')), // prettier-ignore
    ).then(remeasure, remeasure);
    // Fonts of a kit may come later, with its stylesheet.
    document.fonts.addEventListener('loadingdone', remeasure);
    return () => {
      gone = true;
      document.fonts.removeEventListener('loadingdone', remeasure);
      dark.removeEventListener('change', recolor);
      contrast.removeEventListener('change', recolor);
      theme.disconnect();
    };
  }, [redraw, family]);

  // What screen readers get follows once scrolling rests, so scrolling itself never waits on elements.
  const settle = useCallback(() => {
    const now = viewNow();
    const cells = now.main.cells;
    if (cells)
      setSeen((was) =>
        was.top === cells.top && was.bottom === cells.bottom && was.left === cells.left && was.right === cells.right // prettier-ignore
          ? was
          : cells,
      );
  }, [viewNow]);
  const resting = useRef(0);
  const onScroll = () => {
    const el = scroller.current!;
    const [x, y] = [el.scrollLeft * scale.current.x, el.scrollTop * scale.current.y];
    // Our own scrolling is kept exact; the element rounds it.
    if (Math.abs(x - scroll.current.x) > scale.current.x) scroll.current.x = x;
    if (Math.abs(y - scroll.current.y) > scale.current.y) scroll.current.y = y;
    redraw();
    clearTimeout(resting.current);
    resting.current = window.setTimeout(settle, 120);
  };
  useEffect(() => {
    settle();
    return () => clearTimeout(resting.current);
  }, [settle, state.rows, state.cols, state.frozen]);
  useEffect(() => {
    const watch = new ResizeObserver(() => settle());
    watch.observe(scroller.current!);
    return () => watch.disconnect();
  }, [settle]);

  // Keep the end being moved in sight.
  useLayoutEffect(() => {
    if (!state.reveal || drag.current) return;
    const { edit, selection, asker, sought } = grid.state;
    const point = (asker ?? grid).state.edit?.point;
    const head = point?.on === grid ? point.head : undefined;
    scrollTo(viewNow().scrollFor(head ?? edit?.cell ?? selection[sought]));
  }, [grid, state.reveal, viewNow, scrollTo]);

  // The focus moves with the active cell, whose text field is a new one each time.
  const had = useRef(false);
  useEffect(
    () =>
      grid.subscribe(() => {
        had.current = !!field.current && document.activeElement === field.current;
      }),
    [grid],
  );
  const { active } = state.selection;
  useLayoutEffect(() => {
    if (had.current) field.current?.focus({ preventScroll: true });
  }, [active.row, active.col]);
  const answered = useRef(state.focus);
  useLayoutEffect(() => {
    // Only a new wish for it: a grid shown again leaves the focus where it is.
    const asked = state.focus !== answered.current;
    answered.current = state.focus;
    if (asked && grid.state.edit?.place !== 'bar')
      field.current?.focus({ preventScroll: true });
  }, [grid, state.focus]);

  const words = describeSelection(state);
  useEffect(() => {
    if (!words) return;
    // A drag or a held key passes many ranges; only where it stops is worth hearing.
    const timer = setTimeout(() => setSaid(words), 400);
    return () => clearTimeout(timer);
  }, [words]);

  useImperativeHandle(outer, () => ({
    focus: () => field.current?.focus({ preventScroll: true }),
    scrollTo: (cell) => scrollTo(viewNow().scrollFor(cell)),
    focusFloat: (id) => !!floats.current?.focus(id),
    rectOf: (range) => viewNow().visibleRect(range),
    fit: (axis) => grid.fit(axis, grid.linesSelected(axis)[0]!.from, (i) => fit(axis, i)),
    announce: setSaid,
  }));

  // The pointer

  const place = (e: { clientX: number; clientY: number }) => {
    const box = scroller.current!.getBoundingClientRect();
    return { x: e.clientX - box.left, y: e.clientY - box.top };
  };
  const onHandle = (x: number, y: number) => {
    const h = !grid.readOnly && view.current && handleRect(view.current, grid.state);
    return !!h && x >= h.x - 3 && x <= h.x + h.width + 3 && y >= h.y - 3 && y <= h.y + h.height + 3;
  };

  const byOutline = (x: number, y: number) =>
    grid.canDrag && !!view.current && onOutline(view.current, last(grid.state.selection), x, y);

  const pointer = useRef({ x: 0, y: 0 });
  /** Where the line being resized ends now, so it follows the pointer from there and never jumps. */
  const edgeOf = useCallback(
    (d: { axis: 'row' | 'col'; index: number; start: number }) =>
      d.start + (d.axis === 'col' ? grid.state.cols : grid.state.rows).sizeOf(d.index),
    [grid],
  );
  const follow = useCallback(() => {
    const d = drag.current;
    if (!d) return;
    const { x, y } = pointer.current;
    const from = press.current;
    // A resize goes one way; slipping along the edge is not a drag.
    const [dragX, dragY] = [x - from.x, y - from.y];
    from.moved ||=
      Math.abs(d.kind === 'resize' ? (d.axis === 'col' ? dragX : dragY) : Math.hypot(dragX, dragY)) >
      SLACK;
    if (!from.moved && (d.kind === 'fill' || d.kind === 'resize' || d.kind === 'move')) return;
    const now = viewNow();
    const cell = now.cellAt(x, y);
    const { selection } = grid.state;
    const typing = grid.state.asker ?? grid;
    const same = (a: Cell | undefined) => a?.row === cell.row && a.col === cell.col;
    if (d.kind === 'cells' && !same(selection.head)) grid.extendTo(cell, false);
    else if (d.kind === 'point' && !same(typing.state.edit?.point?.head)) typing.pointAt(cell, true);
    else if (d.kind === 'fill') grid.previewFill(cell);
    else if (d.kind === 'move') grid.previewMove(d.from, cell);
    else if (d.kind === 'lines') grid.stretchLines(d.axis, d.from, d.axis === 'row' ? cell.row : cell.col); // prettier-ignore
    else if (d.kind === 'resize' && guide.current) {
      const col = d.axis === 'col';
      const at = Math.max(col ? x - from.x + edgeOf(d) : y - from.y + edgeOf(d), d.start);
      guide.current.hidden = false;
      guide.current.dataset.axis = d.axis;
      guide.current.style.translate = col ? `${at}px 0` : `0 ${at}px`;
      return;
    }
    // Past an edge, the sheet scrolls under the pointer, faster the further out it is.
    const push = (at: number, low: number, high: number) => (at < low ? at - low : at > high ? at - high : 0); // prettier-ignore
    // A drag that began in a frozen part has no business scrolling until it leaves the cells.
    const left = from.stillX ? now.headerWidth : now.left;
    const top = from.stillY ? now.headerHeight : now.top;
    const [dx, dy] = [push(x, left, now.width), push(y, top, now.height)];
    const across = d.kind !== 'lines' || d.axis === 'col';
    const down = d.kind !== 'lines' || d.axis === 'row';
    const s = scroll.current;
    if (dx || dy) scrollTo({ x: across ? s.x + dx / 3 : s.x, y: down ? s.y + dy / 3 : s.y });
  }, [grid, viewNow, scrollTo, edgeOf]);

  // While dragging, every frame looks again: the sheet may be moving under a pointer that rests.
  const following = useRef(0);
  const startDrag = (d: Drag, e: PointerEvent) => {
    drag.current = d;
    const { x, y } = pointer.current;
    const now = viewNow();
    press.current = { x, y, moved: false, stillX: x < now.left, stillY: y < now.top };
    scroller.current!.setPointerCapture(e.pointerId);
    const loop = () => {
      follow();
      following.current = drag.current ? requestAnimationFrame(loop) : 0;
    };
    cancelAnimationFrame(following.current);
    following.current = requestAnimationFrame(loop);
  };
  useEffect(() => () => cancelAnimationFrame(following.current), []);

  /** Whether a point is on the button of a table's header. */
  const onButton = (view: Viewport, cell: Cell, { x, y }: { x: number; y: number }) => {
    if (grid.readOnly || !headerAt(sheet, cell)) return false;
    const b = headerButton(view.cellRect(cell));
    return !!b && x >= b.x && y >= b.y && x < b.x + b.width && y < b.y + b.height;
  };

  /** The words with a link that are drawn at a point. */
  const linkAt = ({ x, y }: { x: number; y: number }) =>
    drawn.current.find((r) => x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height);

  /** Whether a point is on a checkbox that a person can tick. */
  const onCheck = (view: Viewport, cell: Cell, { x, y }: { x: number; y: number }) => {
    if (grid.state.edit || !grid.isBox(cell)) return false;
    const b = checkRect(view.cellRect(cell));
    // A little around it counts too, as it is small.
    return x >= b.x - 4 && y >= b.y - 4 && x < b.x + b.width + 4 && y < b.y + b.height + 4;
  };

  const onPointerDown = (e: PointerEvent) => {
    // What floats, and the menus it opens, are pressed by themselves.
    const on = e.target as Element;
    if (!e.currentTarget.contains(on) || on.closest('.sg-float')) return;
    const at = (pointer.current = place(e));
    const { width, height } = size.current;
    // The scrollbars are the browser's.
    if (e.button !== 0 || at.x >= width || at.y >= height) return;
    // On a Mac this is a right click, which selects by itself.
    if (IS_MAC && e.ctrlKey) return;
    grid.closeHeader();
    // Keeps the focus where it is, so pointing at cells does not end the typing.
    e.preventDefault();
    const now = viewNow();
    const hit = now.hit(at.x, at.y);
    const add = IS_MAC ? e.metaKey : e.ctrlKey;
    const typing = grid.state.asker ?? grid;
    if (typing.state.edit) {
      if (hit.zone === 'cell' && typing.canPoint) {
        typing.pointAt(hit.cell, e.shiftKey);
        typing.takeFocus();
        return startDrag({ kind: 'point' }, e);
      }
      // On another sheet, that ends the visit too.
      if (!typing.commit() || typing !== grid) return;
    } else field.current?.focus({ preventScroll: true });
    if (!grid.state.painting && onHandle(at.x, at.y)) return startDrag({ kind: 'fill' }, e);
    const { selection } = grid.state;
    if (hit.zone === 'corner') return grid.selectSheet();
    if (hit.zone === 'outline') {
      if (hit.level) grid.foldTo(hit.axis, hit.level);
      else if (hit.group) grid.fold(hit.axis, hit.group);
      return;
    }
    // A finger is too wide for the outline; there a drag selects.
    const pressed = hit.zone === 'cell' && onButton(now, hit.cell, at);
    if (!pressed && !grid.state.painting && !e.shiftKey && e.pointerType !== 'touch' && byOutline(at.x, at.y))
      return startDrag({ kind: 'move', from: hit.cell, add }, e);
    // As in Excel, but a plain click only selects, so a cell with a link can be changed like any other.
    // Once the button is up, or the browser takes the new tab for one that nobody asked for.
    const words = hit.zone === 'cell' ? linkAt(at) : undefined;
    const link = words?.link ?? (hit.zone === 'cell' && sheet.cell(hit.cell.row, hit.cell.col)?.link);
    if (add && !e.shiftKey && !pressed && link && onFollow)
      return addEventListener('pointerup', () => onFollow(words?.cell ?? hit.cell, words?.link), { once: true }); // prettier-ignore
    if (hit.zone === 'cell') {
      if (pressed && !e.shiftKey && !add && grid.openHeader(hit.cell)) return;
      if (e.shiftKey) grid.extendTo(hit.cell, false);
      else if (add) grid.addCell(hit.cell);
      else grid.selectCell(hit.cell);
      if (!e.shiftKey && !add && !grid.state.painting && onCheck(now, hit.cell, at)) {
        const { row, col } = hit.cell;
        // Not when the press goes on to select more cells.
        const up = (now: globalThis.PointerEvent) => {
          removeEventListener('pointercancel', up);
          const { selection, merges } = grid.state;
          if (now.type === 'pointerup' && merges.isOne(selection.ranges[0]!))
            grid.tick([single({ row, col })]);
        };
        addEventListener('pointerup', up, { once: true });
        addEventListener('pointercancel', () => removeEventListener('pointerup', up), { once: true });
      }
      return startDrag({ kind: 'cells' }, e);
    }
    const axis = hit.zone;
    if (hit.resize !== null && !grid.readOnly) {
      const cell = { row: 1, col: 1, [axis]: hit.resize };
      const r = now.cellRect(cell);
      return startDrag({ kind: 'resize', axis, index: hit.resize, start: axis === 'col' ? r.x : r.y }, e); // prettier-ignore
    }
    const from = e.shiftKey ? selection.anchor[axis] : hit.cell[axis];
    grid.selectLines(axis, from, hit.cell[axis], add);
    startDrag({ kind: 'lines', axis, from }, e);
  };

  const hovered = useRef<Cell | null>(null);
  const hover = (cell: Cell | null) => {
    const was = hovered.current;
    if (was?.row === cell?.row && was?.col === cell?.col) return;
    hovered.current = cell;
    onHover?.(cell);
  };

  const onPointerMove = (e: PointerEvent) => {
    const at = (pointer.current = place(e));
    if (drag.current || !view.current) return;
    const hit = view.current.hit(at.x, at.y);
    const inside = at.x < size.current.width && at.y < size.current.height;
    let cursor = 'cell';
    if (!inside) cursor = 'default';
    else if (grid.state.painting && hit.zone !== 'outline') cursor = 'copy';
    else if (hit.zone === 'outline') cursor = !grid.readOnly && (hit.group || hit.level) ? 'pointer' : 'default'; // prettier-ignore
    else if (onHandle(at.x, at.y)) cursor = 'crosshair';
    else if (hit.zone === 'cell' && (onButton(view.current, hit.cell, at) || onCheck(view.current, hit.cell, at))) cursor = 'pointer'; // prettier-ignore
    else if (e.pointerType !== 'touch' && byOutline(at.x, at.y)) cursor = 'move';
    else if (hit.zone === 'col') cursor = hit.resize && !grid.readOnly ? 'col-resize' : 's-resize';
    else if (hit.zone === 'row') cursor = hit.resize && !grid.readOnly ? 'row-resize' : 'e-resize';
    scroller.current!.style.cursor = cursor;
    hover(inside && hit.zone === 'cell' ? hit.cell : null);
  };

  const endDrag = (e: PointerEvent, take: boolean) => {
    const d = drag.current;
    if (!d) return;
    if (take) {
      pointer.current = place(e);
      follow();
    }
    const { moved, x, y } = press.current;
    drag.current = null;
    if (guide.current) guide.current.hidden = true;
    if (d.kind === 'fill') {
      if (!take || !moved) grid.previewFill(null);
      // With Ctrl held, a series is copied instead of carried on.
      else grid.dropFill(e.ctrlKey || e.metaKey ? 'copy' : 'series');
    }
    if (d.kind === 'move') {
      if (!take) grid.previewMove(d.from, null);
      else if (moved) grid.dropMove(e.ctrlKey || e.metaKey);
      // It was a click on a cell after all.
      else if (d.add) grid.addCell(d.from);
      else grid.selectCell(d.from);
    }
    if ((d.kind === 'cells' || d.kind === 'lines') && take) grid.paint();
    if (d.kind === 'resize' && take && moved) {
      const by = d.axis === 'col' ? pointer.current.x - x : pointer.current.y - y;
      const least = d.axis === 'col' ? MIN_COL : MIN_ROW;
      const was = d.axis === 'col' ? state.cols.sizeOf(d.index) : state.rows.sizeOf(d.index);
      const next = Math.round(was + by);
      // Dragged shut, it is hidden. Dragged back to where it was, nothing happens.
      if (next !== was) grid.resize(d.axis, d.index, next < 6 ? 0 : Math.max(least, next)); // prettier-ignore
    }
  };

  /** The size that shows the cells in and near view of a row or column whole. */
  const fit = (axis: 'row' | 'col', index: number) => {
    const ctx = canvas.current!.getContext('2d')!;
    const isCol = axis === 'col';
    const seen = viewNow().main.cells ?? { top: 1, left: 1, bottom: 1, right: 1 };
    const [from, to] = isCol ? [seen.top, seen.bottom] : [seen.left, seen.right];
    const [across, along] = isCol ? [state.rows, state.cols] : [state.cols, state.rows];
    const near = new Set<number>();
    const { merges } = state;
    for (let i = 1; i <= (isCol ? state.frozen.rows : state.frozen.cols); i++) near.add(i);
    for (let i = Math.max(1, from - 200); i <= Math.min(to + 200, across.count); i++) near.add(i);
    let most = 0;
    for (const i of near) {
      const cell = isCol ? sheet.cell(i, index) : sheet.cell(index, i);
      if (!isFilled(cell) || !across.sizeOf(i)) continue;
      // A merged cell has room in the others too, so it asks nothing of this one.
      if (merges.at(isCol ? { row: i, col: index } : { row: index, col: i })) continue;
      const need = isCol ? neededWidth(ctx, cell, look) : neededHeight(ctx, cell, look, across.sizeOf(i)); // prettier-ignore
      most = Math.max(most, need);
    }
    if (!most) return along.size;
    return isCol ? Math.min(600, Math.max(MIN_COL, most)) : Math.min(400, Math.max(along.size, most));
  };

  const onDoubleClick = (e: { clientX: number; clientY: number }) => {
    const at = place(e);
    const hit = viewNow().hit(at.x, at.y);
    if (hit.zone === 'cell') {
      if (onButton(viewNow(), hit.cell, at) || onCheck(viewNow(), hit.cell, at)) return;
      if (onHandle(at.x, at.y)) grid.fillDownBeside();
      else if (!grid.state.edit) grid.startEdit();
    } else if ((hit.zone === 'row' || hit.zone === 'col') && hit.resize !== null)
      {
      const { zone } = hit;
      grid.fit(zone, hit.resize, (i) => fit(zone, i));
    };
  };

  /** A right click selects what it is on, unless that is selected already. The page shows the menu. */
  const onContextMenu = (e: MouseEvent) => {
    if (grid.state.edit || grid.state.asker) {
      // While text is typed, its field has the browser's own menu and the cells have none.
      e.stopPropagation();
      if (e.target !== field.current) e.preventDefault();
      return;
    }
    if (!scroller.current!.contains(e.target as Node)) return;
    const at = place(e);
    const hit = viewNow().hit(at.x, at.y);
    if (hit.zone === 'corner') grid.selectSheet();
    else if (hit.zone !== 'outline') {
      const { row, col } = hit.cell;
      const held = hit.zone === 'cell' || grid.wholeLines === hit.zone;
      const { ranges } = grid.state.selection;
      const inside = (r: Range) =>
        (hit.zone === 'col' || (row >= r.top && row <= r.bottom)) &&
        (hit.zone === 'row' || (col >= r.left && col <= r.right));
      if (!held || !ranges.some(inside)) {
        if (hit.zone === 'cell') grid.selectCell(hit.cell);
        else grid.selectLines(hit.zone, hit.cell[hit.zone], hit.cell[hit.zone]);
      }
    }
    field.current?.focus({ preventScroll: true });
  };

  // The keyboard and the clipboard, which the active cell's text field receives

  /** Whether the last key was the one that pastes values only. */
  const plain = useRef(false);
  const onKeyDown = (e: KeyboardEvent) => {
    plain.current = e.shiftKey && (e.ctrlKey || e.metaKey) && e.code === 'KeyV';
    // The keys of an input method, such as Enter to take a word, are its own.
    if (e.nativeEvent.isComposing) return;
    // Keys pressed here while another sheet's formula is typed are for the formula.
    const { asker } = grid.state;
    const d = drag.current;
    // Another key would change what is being dragged.
    if (d?.kind === 'move' && e.key !== 'Escape') return e.preventDefault();
    if (e.key === 'Escape' && (d?.kind === 'fill' || d?.kind === 'move')) {
      drag.current = null;
      if (d.kind === 'fill') grid.previewFill(null);
      else grid.previewMove(grid.state.selection.active, null);
      e.preventDefault();
      return;
    }
    // Excel's key for the first thing that floats. On Windows, AltGr types with Ctrl and Alt too,
    // while on a Mac some browsers call the Option key that.
    const typed = !IS_MAC && e.getModifierState('AltGraph');
    const toFloat = !typed && (e.ctrlKey || e.metaKey) && e.altKey && e.code === 'Digit5';
    if (toFloat && !grid.state.edit && !asker && floats.current?.focus()) return e.preventDefault();
    // Excel for the web and other spreadsheets have this key too.
    const look = !typed && (e.ctrlKey || e.metaKey) && e.altKey && !e.shiftKey && e.code === 'KeyV';
    if (look && !grid.state.edit && !asker && grid.pasteLook()) return e.preventDefault();
    const alone = e.altKey && !e.shiftKey && !e.ctrlKey && !e.metaKey;
    if (alone && e.key === 'Enter' && !(asker ?? grid).state.edit && onFollow?.(active))
      return e.preventDefault();
    if (pressKey(asker ?? grid, keyOf(e), viewNow().page)) e.preventDefault();
    else if (e.key.length === 1) asker?.takeFocus();
  };
  const onCopy = (e: ClipboardEvent, cut = false) => {
    if (grid.state.edit) return;
    const cells = grid.copy(cut);
    if (!cells) {
      e.preventDefault();
      onRefused?.(grid.uncopied(cut) ?? '');
      return;
    }
    e.clipboardData.setData('text/plain', cells.text);
    e.clipboardData.setData('text/html', cells.html);
    e.preventDefault();
  };
  const onPaste = (e: ClipboardEvent) => {
    if (grid.state.edit) return;
    // With Shift the browser gives the plain text alone.
    if (plain.current && !e.clipboardData.types.includes('text/html')) {
      e.preventDefault();
      const why = grid.pasteValues(e.clipboardData.getData('text/plain'));
      if (why) onRefused?.(why);
      return;
    }
    const [text, html] = [e.clipboardData.getData('text/plain'), e.clipboardData.getData('text/html')]; // prettier-ignore
    const chart = grid.readOnly ? null : chartFrom(html);
    if (chart) {
      e.preventDefault();
      const id = grid.pasteFloat(chart, active);
      // Once it is there.
      if (id) requestAnimationFrame(() => floats.current?.focus(id));
      return;
    }
    const pasted = pasteFrom(text, html);
    if (!pasted) return;
    e.preventDefault();
    grid.paste(pasted, text);
  };

  const { edit } = state;
  const editing = edit?.place === 'cell';
  const name = cellName(active);
  return (
    <div
      ref={root}
      className="sg-grid"
      onContextMenu={onContextMenu}
      onFocus={() => {
        focused.current = true;
        redraw();
      }}
      onBlur={() => {
        focused.current = false;
        redraw();
      }}
    >
      <div
        ref={scroller}
        className="sg-scroller"
        tabIndex={-1}
        onScroll={onScroll}
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={(e) => endDrag(e, true)}
        onPointerCancel={(e) => endDrag(e, false)}
        onPointerLeave={() => hover(null)}
        onDoubleClick={onDoubleClick}
      >
        {!!floating?.length && (
          <Floats
            ref={floats}
            grid={grid}
            floats={floating}
            render={renderFloat!}
            onOpen={onOpenFloat}
            view={viewNow}
            scrollTo={scrollTo}
            redraw={redraw}
            at={place}
            onEnter={() => hover(null)}
            onLeave={() => field.current?.focus({ preventScroll: true })}
            say={setSaid}
          />
        )}
        <canvas ref={canvas} className="sg-canvas" aria-hidden="true" />
        <div className="sg-extent" style={{ width: extent.width, height: extent.height }} />
      </div>
      <div ref={guide} className="sg-guide" hidden />
      <Mirror sheet={sheet} state={state} seen={seen} version={version} overlays={overlays} readOnly={grid.readOnly} label={label}>
        <div ref={editor} className="sg-editor" data-formula-box="" data-editing={editing || undefined}>
          <FormulaInput
            key={name}
            ref={field}
            grid={grid}
            edit={editing ? edit : null}
            live={editing}
            readOnly={grid.readOnly}
            aria-label={editing ? `Edit ${name}` : `${name}, ${describeCell(sheet, overlays, active.row, active.col, state.merges.area(active))}`}
            onType={(text, start, end) => {
              // The first character typed over a cell; an input method may still be composing it.
              if (!grid.state.edit) grid.startEdit({ text, caret: start });
              else grid.type(text, start, end);
            }}
            onKeyDown={onKeyDown}
            onCopy={(e) => onCopy(e)}
            onCut={(e) => onCopy(e, true)}
            onPaste={onPaste}
          />
        </div>
      </Mirror>
      {grid.hasList && !edit && !grid.readOnly && (
        <button
          ref={list}
          type="button"
          className="sg-list"
          // The keyboard has Alt and the down arrow for it.
          tabIndex={-1}
          aria-label={`Choose from the list for ${name}`}
          // A press keeps the focus where it is, for the list to follow.
          onMouseDown={(e) => e.preventDefault()}
          onClick={() => grid.openList()}
        >
          <ChevronDown size={ICON_SIZE.sm} aria-hidden="true" />
        </button>
      )}
      {state.header && renderHeader && (
        <div ref={over} className="sg-over">
          {renderHeader(state.header)}
        </div>
      )}
      {children}
      <div className="sg-said" role="status">
        {said}
      </div>
    </div>
  );
}); // prettier-ignore

/** Puts the button of a list beside its cell, or on the cell where there is no room beside it. */
function placeList(el: HTMLElement | null, view: Viewport, grid: GridController): void {
  if (!el) return;
  const { selection, merges } = grid.state;
  const area = merges.area(selection.active);
  const r = view.rangeRect(area);
  const [right, bottom] = [r.x + r.width, r.y + r.height];
  const tall = view.rows.sizeOf(area.bottom);
  // Out of sight with the cell, which may be under the headers or the rows that stay in place.
  const hit = view.hit(Math.min(right, view.width) - 2, bottom - 2);
  const shown = hit.zone === 'cell' && hit.cell.row === area.bottom && r.x < view.width;
  el.style.visibility = shown ? '' : 'hidden';
  el.style.height = `${tall}px`;
  const beside = right + LIST_WIDTH <= view.width;
  el.style.translate = `${beside ? right : Math.min(right, view.width) - LIST_WIDTH}px ${bottom - tall}px`;
}
const LIST_WIDTH = 18;

/** Covers the header whose menu is open. */
function placeOver(el: HTMLElement | null, view: Viewport, { state }: GridController): void {
  if (!el || !state.header) return;
  const r = view.rangeRect(state.merges.area(state.header));
  el.style.translate = `${r.x}px ${r.y}px`;
  el.style.width = `${r.width}px`;
  el.style.height = `${r.height}px`;
}

/** Lays the text field over its cell. It grows with its text, and stops at the grid's edge. */
function placeEditor(el: HTMLElement | null, view: Viewport, grid: GridController): void {
  if (!el) return;
  const { edit, selection, merges } = grid.state;
  const cell = edit?.cell ?? selection.active;
  const r = view.rangeRect(merges.area(cell));
  // A merged cell may be taller than the view, and then its field starts where it does.
  const least = Math.min(r.height, view.rows.sizeOf(cell.row));
  const x = Math.max(view.headerWidth, Math.min(r.x, view.width - 40));
  const y = Math.max(view.headerHeight, Math.min(r.y, view.height - least));
  el.style.translate = `${x - 1}px ${y - 1}px`;
  el.style.minWidth = `${Math.min(r.width + 1, view.width - x)}px`;
  const tall = Math.max(least, Math.min(r.y + r.height, view.height) - y);
  el.style.minHeight = `${tall + 1}px`;
  el.style.maxWidth = `${Math.max(120, view.width - x)}px`;
  el.style.maxHeight = `${Math.max(tall + 1, view.height - y)}px`;
  if (edit) el.dispatchEvent(new Event(FIELD_PLACED));
}
