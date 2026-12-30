import {
  forwardRef,
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useImperativeHandle,
  useRef,
  type KeyboardEvent,
  type MouseEvent,
  type PointerEvent,
  type ReactNode,
  type SyntheticEvent,
} from 'react';
import { LONG_PRESS_ROOM } from '@canvas/design';
import { cellName } from './address';
import { chartFrom } from './clipboard';
import type { Axis } from './axis';
import type { GridController } from './controller';
import type { Cell, Float } from './model';
import type { Rect, Viewport } from './viewport';

/** A press that moves less than this is a click. A finger that rests wobbles more. */
const SLACK = 3;
/** The least and the most a side is dragged to. */
const LEAST = { width: 160, height: 120 };
const MOST = 4000;
/** How far one key press resizes. */
const STEP = 10;
/** What has a use of its own for the pointer. Content can say so of any part of itself. */
const OWN = 'button, a, input, select, textarea, [data-own-pointer]';

export interface FloatsHandle {
  /** Puts everything where the sheet is now. Called for every frame that the grid draws. */
  place(view: Viewport): void;
  /** Takes the focus to one of them, or else the first. False when it is not there. */
  focus(id?: string): boolean;
}

export interface FloatsProps {
  grid: GridController;
  floats: readonly Float[];
  render: (float: Float) => ReactNode;
  /** One was pressed twice, but not on a button of it. */
  onOpen?: ((float: Float) => void) | undefined;
  view: () => Viewport;
  scrollTo: (to: { x: number; y: number }) => void;
  redraw: () => void;
  /** Where a pointer is, inside the grid. */
  at: (e: { clientX: number; clientY: number }) => { x: number; y: number };
  /** The pointer is over one of them now, and not over the cells. */
  onEnter: () => void;
  /** Gives the focus back to the cells. */
  onLeave: () => void;
  say: (text: string) => void;
}

interface Drag {
  float: Float;
  /** The sides being dragged, or null when all of it moves. */
  sides: { x: boolean; y: boolean } | null;
  /** The pointer now, and where it went down. */
  x: number;
  y: number;
  from: { x: number; y: number };
  /** From the corner that is held, or from the edge that is, to the pointer. */
  grip: { x: number; y: number };
  /** Whether it began in a part that is frozen: there it is not past an edge. */
  still: { x: boolean; y: boolean };
  /** The finger or mouse that has it. */
  pointer: number;
  moved: boolean;
}

/**
 * Where something that floats is on the screen, and how much of its left and top the frozen part
 * hides. What fits into the frozen part stays there; what only begins in it scrolls with the rest.
 */
export function floatRect(view: Viewport, float: Float): Rect & { cutX: number; cutY: number } {
  const along = (
    axis: Axis,
    line: number,
    size: number,
    frozen: number,
    header: number,
    edge: number,
    scroll: number,
  ) => {
    const start = header + axis.start(line);
    const within = line <= frozen;
    const still = isStill(axis, frozen, line, size);
    const at = still ? start : start - scroll;
    const from = still || (within && !scroll) ? header : edge;
    // It can be more than all of it, so that nothing around it shows either.
    return { at, cut: Math.max(0, from - at) };
  };
  const { cell, width, height } = float;
  const { frozen } = view;
  const x = along(view.cols, cell.col, width, frozen.cols, view.headerWidth, view.left, view.scrollX); // prettier-ignore
  const y = along(view.rows, cell.row, height, frozen.rows, view.headerHeight, view.top, view.scrollY); // prettier-ignore
  return { x: x.at, y: y.at, width, height, cutX: x.cut, cutY: y.cut };
}

/** Whether something is all in the frozen rows or columns, and so stays while the rest scrolls. */
const isStill = (axis: Axis, frozen: number, line: number, size: number) =>
  line <= frozen && axis.start(line) + size <= axis.start(frozen + 1);

/**
 * The cell that something has its corner on when it is let go at a point: the nearest it stays at.
 * `held` says along which way the pointer has it over a frozen part, to be left there.
 */
export function nearestCorner(
  view: Viewport,
  { x, y, width, height }: Rect,
  held: { x: boolean; y: boolean },
): Cell {
  const along = (
    axis: Axis,
    frozen: number,
    at: number,
    size: number,
    header: number,
    scroll: number,
    over: boolean,
  ) => {
    const nearest = (offset: number) => {
      const line = axis.indexAt(offset);
      return offset - axis.start(line) > axis.sizeOf(line) / 2 ? axis.step(line, 1) : line;
    };
    const line = nearest(Math.max(0, at - header));
    if (over && line <= frozen && isStill(axis, frozen, line, size)) return line;
    // The rest goes with the scrolling, also where its corner is under a header or what is frozen.
    return nearest(Math.max(0, at - header + scroll));
  };
  const { rows, cols, frozen } = view;
  return {
    row: along(rows, frozen.rows, y, height, view.headerHeight, view.scrollY, held.y),
    col: along(cols, frozen.cols, x, width, view.headerWidth, view.scrollX, held.x),
  };
}

/** A key held down goes on in the cells, which get the focus. There it would empty them. */
function ignoreRepeats(key: string) {
  const ignore = (e: globalThis.KeyboardEvent) => {
    if (e.type === 'keydown' && e.repeat && e.key === key) {
      e.preventDefault();
      return e.stopPropagation();
    }
    for (const type of ['keydown', 'keyup'] as const)
      window.removeEventListener(type, ignore, true);
  };
  for (const type of ['keydown', 'keyup'] as const) window.addEventListener(type, ignore, true);
}

/** What floats over the cells, such as charts. Each is an element, laid where its cell is. */
export const Floats = forwardRef<FloatsHandle, FloatsProps>(function Floats(props, outer) {
  const { grid, floats, render, view, scrollTo, redraw, at, say } = props;
  const layer = useRef<HTMLDivElement>(null);
  const target = useRef<HTMLDivElement>(null);
  const boxes = useRef(new Map<string, HTMLElement>());
  const drag = useRef<Drag | null>(null);
  const help = useId();
  const { readOnly } = grid;

  /** Where the one being dragged is now. */
  const dragged = useCallback((now: Viewport, { float, sides, x, y, grip }: Drag) => {
    const box = floatRect(now, float);
    if (!sides) return { ...box, x: x - grip.x, y: y - grip.y, cutX: 0, cutY: 0 };
    // One that is smaller already may stay so.
    const side = (key: 'width' | 'height', size: number) =>
      Math.round(Math.min(MOST, Math.max(size, Math.min(LEAST[key], float[key]))));
    return {
      ...box,
      width: sides.x ? side('width', x - box.x - grip.x) : box.width,
      height: sides.y ? side('height', y - box.y - grip.y) : box.height,
    };
  }, []);

  /** Where one that is moved would land. Beside hidden rows, it stays on its own unless it leaves. */
  const landing = useCallback(
    (now: Viewport, d: Drag): Cell => {
      const to = nearestCorner(now, dragged(now, d), {
        x: d.still.x || d.x < now.left,
        y: d.still.y || d.y < now.top,
      });
      const { row, col } = d.float.cell;
      const same = (axis: Axis, a: number, b: number) => axis.start(a) === axis.start(b);
      return {
        row: same(now.rows, to.row, row) ? row : to.row,
        col: same(now.cols, to.col, col) ? col : to.col,
      };
    },
    [dragged],
  );

  const place = useCallback(
    (now: Viewport) => {
      const { style } = layer.current!;
      [style.width, style.height] = [`${now.width}px`, `${now.height}px`];
      const { current: d } = drag;
      const moving = d?.moved ? d : null;
      for (const float of floats) {
        const el = boxes.current.get(float.id);
        if (!el) continue;
        const own = moving?.float.id === float.id;
        const box = own ? dragged(now, moving) : floatRect(now, float);
        const [x, y] = [Math.round(box.x), Math.round(box.y)];
        el.style.translate = `${x}px ${y}px`;
        el.style.width = `${box.width}px`;
        el.style.height = `${box.height}px`;
        // Under the headers and the frozen cells, but its outline may show past its other sides.
        el.style.clipPath = box.cutX || box.cutY ? `inset(${box.cutY || -8}px -8px -8px ${box.cutX || -8}px)` : ''; // prettier-ignore
        el.toggleAttribute('data-dragged', own);
      }
      const mark = target.current!;
      mark.hidden = !moving || !!moving.sides;
      if (!moving || moving.sides) return;
      const to = floatRect(now, { ...moving.float, cell: landing(now, moving) });
      mark.style.translate = `${to.x}px ${to.y}px`;
      mark.style.width = `${to.width}px`;
      mark.style.height = `${to.height}px`;
    },
    [floats, dragged, landing],
  );
  useImperativeHandle(outer, () => ({
    place,
    focus: (id) => {
      const float = id === undefined ? floats[0] : floats.find((one) => one.id === id);
      const box = float && boxes.current.get(float.id);
      if (!box) return false;
      box.focus({ preventScroll: true });
      // The browser may not count this as the keyboard's doing, which is what scrolls to it.
      if (id !== undefined) reveal(float);
      return true;
    },
  }));

  /** Scrolls all of it into sight, or its corner when it is larger than the view. */
  const reveal = ({ cell, width, height }: Pick<Float, 'cell' | 'width' | 'height'>) => {
    const { rows, cols, frozen } = view();
    const end = {
      row: rows.indexAt(rows.start(cell.row) + height - 1),
      col: cols.indexAt(cols.start(cell.col) + width - 1),
    };
    scrollTo(view().scrollFor(end));
    const to = view().scrollFor(cell);
    // One that only begins in a frozen part is whole where the sheet begins.
    const back = (axis: Axis, still: number, line: number, size: number) =>
      line <= still && !isStill(axis, still, line, size);
    scrollTo({
      x: back(cols, frozen.cols, cell.col, width) ? 0 : to.x,
      y: back(rows, frozen.rows, cell.row, height) ? 0 : to.y,
    });
  };

  /** Scrolls a part of it into sight, which the browser cannot: the layer stays where it is. */
  const revealPart = ({ cell, width, height }: Float, part: Element) => {
    const now = view();
    const { rows, cols, frozen } = now;
    const box = part.getBoundingClientRect();
    const { x, y } = at({ clientX: box.left, clientY: box.top });
    const by = (from: number, size: number, low: number, high: number) =>
      from < low ? from - low : Math.max(0, Math.min(from + size - high, from - low));
    const across = isStill(cols, frozen.cols, cell.col, width)
      ? 0
      : by(x, box.width, now.left, now.width);
    const down = isStill(rows, frozen.rows, cell.row, height)
      ? 0
      : by(y, box.height, now.top, now.height);
    if (across || down) scrollTo({ x: now.scrollX + across, y: now.scrollY + down });
  };

  // Dragging. Every frame looks again, since the sheet may be moving under a pointer that rests.

  const frame = useRef(0);
  useEffect(() => () => cancelAnimationFrame(frame.current), []);
  const follow = () => {
    const { current: d } = drag;
    if (!d) return;
    if (d.moved) {
      const now = view();
      const push = (at: number, low: number, high: number) =>
        at < low ? at - low : at > high ? at - high : 0;
      const dx =
        d.sides?.x === false ? 0 : push(d.x, d.still.x ? now.headerWidth : now.left, now.width);
      const dy =
        d.sides?.y === false ? 0 : push(d.y, d.still.y ? now.headerHeight : now.top, now.height);
      if (dx || dy) scrollTo({ x: now.scrollX + dx / 3, y: now.scrollY + dy / 3 });
      redraw();
    }
    frame.current = requestAnimationFrame(follow);
  };
  const end = (take: boolean) => {
    const { current: d } = drag;
    if (!d) return;
    drag.current = null;
    cancelAnimationFrame(frame.current);
    redraw();
    if (!take || !d.moved) return;
    // What someone else changed in this moment is not drawn yet, and stays as well.
    const latest = grid.sheet.floats?.().find(({ id }) => id === d.float.id);
    if (!latest) return;
    d.float = latest;
    const now = view();
    const box = dragged(now, d);
    const cell = d.sides ? d.float.cell : landing(now, d);
    const to = { cell, width: box.width, height: box.height };
    grid.placeFloat(d.float, to);
    // One that no longer fits into a frozen part goes with the scrolling from now on.
    const { rows, cols, frozen } = now;
    const { width, height } = d.float;
    const outgrew = (axis: Axis, still: number, line: number, was: number, is: number) =>
      isStill(axis, still, line, was) && !isStill(axis, still, line, is);
    if (!d.sides) return;
    scrollTo({
      x: outgrew(cols, frozen.cols, cell.col, width, to.width) ? 0 : now.scrollX,
      y: outgrew(rows, frozen.rows, cell.row, height, to.height) ? 0 : now.scrollY,
    });
  };
  // Someone else may change it meanwhile, which stays, or take it away.
  useLayoutEffect(() => {
    const { current: d } = drag;
    const now = d && floats.find(({ id }) => id === d.float.id);
    if (now) d.float = now;
    else end(false);
  }, [floats]); // eslint-disable-line react-hooks/exhaustive-deps
  // What is pressed is in sight already.
  const quiet = useRef(false);
  const focusQuietly = (box: HTMLElement) => {
    quiet.current = true;
    box.focus({ preventScroll: true });
    quiet.current = false;
  };
  // The keyboard goes back to the cells when the one that has it is taken away.
  const held = useRef<string | null>(null);
  /** What has it while the window does not. */
  const away = useRef<Element | null>(null);
  const leave = useRef(props.onLeave);
  leave.current = props.onLeave;
  useEffect(() => {
    // Also when only the part of it that had it goes, as when it cannot be drawn any more.
    const watch = new MutationObserver(() => {
      const { activeElement, body } = document;
      if (held.current === null || (activeElement && activeElement !== body)) return;
      const box = boxes.current.get(held.current);
      if (box) focusQuietly(box);
      else leave.current();
    });
    watch.observe(layer.current!, { childList: true, subtree: true });
    return () => {
      watch.disconnect();
      if (held.current !== null) leave.current();
    };
  }, []);
  /** Puts a copy beside one of them. */
  const paste = (chart: unknown, { cell }: Float) => {
    const { rows, cols } = view();
    const id = grid.pasteFloat(chart, { row: rows.step(cell.row, 1), col: cols.step(cell.col, 1) });
    if (!id) return;
    fresh.current = id;
    say('Pasted.');
  };
  /** What was just pasted, which gets the keyboard once it is there. */
  const fresh = useRef<string | null>(null);
  useLayoutEffect(() => {
    const box = fresh.current !== null && boxes.current.get(fresh.current);
    if (!box) return;
    fresh.current = null;
    box.focus({ preventScroll: true });
  });
  // The browser gives these to the page rather than to what has the focus, which is no field.
  const onClipboard = useRef<(e: ClipboardEvent) => void>(null);
  onClipboard.current = (e) => {
    const { activeElement } = document;
    const float = floats.find(({ id }) => id === held.current);
    if (!float || !boxes.current.get(float.id)?.contains(activeElement)) return;
    if (activeElement!.closest('input, textarea') || !getSelection()?.isCollapsed) return;
    if (e.type === 'paste') {
      const chart = readOnly ? null : chartFrom(e.clipboardData?.getData('text/html') ?? '');
      if (!chart) return;
      e.preventDefault();
      return paste(chart, float);
    }
    if (e.type === 'cut' && readOnly) return;
    const copied = grid.copyFloat(float);
    if (!copied) return;
    e.clipboardData?.setData('text/plain', copied.text);
    e.clipboardData?.setData('text/html', copied.html);
    e.preventDefault();
    if (e.type === 'copy') return say('Copied.');
    grid.removeFloat(float);
    say('Cut.');
    props.onLeave();
  };
  useEffect(() => {
    const hear = (e: ClipboardEvent) => onClipboard.current?.(e);
    const all = ['copy', 'cut', 'paste'] as const;
    for (const type of all) document.addEventListener(type, hear);
    return () => {
      for (const type of all) document.removeEventListener(type, hear);
    };
  }, []);

  const onPointerDown = (e: PointerEvent<HTMLElement>, float: Float) => {
    const el = e.currentTarget;
    const on = e.target as HTMLElement;
    if (!el.contains(on) || !e.isPrimary || drag.current) return;
    const typing = grid.state.asker ?? grid;
    if (typing.state.edit && !typing.commit({ focus: false })) return;
    if (e.button !== 0 || on.closest(OWN)) return;
    // A finger scrolls the sheet, until what it is on was chosen with a tap.
    if (e.pointerType === 'touch' && !el.contains(document.activeElement)) return;
    if (grid.readOnly) return;
    const { x, y } = at(e);
    const now = view();
    const box = floatRect(now, float);
    const still = { x: x < now.left, y: y < now.top };
    const edge = on.dataset.edge;
    const sides = edge ? { x: edge !== 'bottom', y: edge !== 'right' } : null;
    const grip = edge
      ? { x: x - box.x - box.width, y: y - box.y - box.height }
      : { x: x - box.x, y: y - box.y };
    drag.current = {
      float,
      sides,
      x,
      y,
      from: { x, y },
      grip,
      still,
      pointer: e.pointerId,
      moved: false,
    };
    el.setPointerCapture(e.pointerId);
    cancelAnimationFrame(frame.current);
    frame.current = requestAnimationFrame(follow);
  };
  const onPointerMove = (e: PointerEvent<HTMLElement>) => {
    e.stopPropagation();
    const { current: d } = drag;
    if (d?.pointer !== e.pointerId) return;
    // Let go of outside the page.
    if (!e.buttons) return end(false);
    Object.assign(d, at(e));
    d.moved ||=
      Math.hypot(d.x - d.from.x, d.y - d.from.y) >
      (e.pointerType === 'mouse' || d.sides ? SLACK : LONG_PRESS_ROOM);
  };
  /** Pressing anywhere on it selects it, rather than the part of it that takes keys. */
  const onMouseDown = (e: MouseEvent<HTMLElement>) => {
    const on = e.target as HTMLElement;
    if (!e.currentTarget.contains(on)) return;
    // What cannot be put into a cell yet keeps the focus.
    if ((grid.state.asker ?? grid).state.edit) return e.preventDefault();
    if (on.closest(OWN)) return;
    e.preventDefault();
    // A menu is about the part that is pressed, which would let go of it without the focus.
    if (e.button === 2 && e.currentTarget.contains(document.activeElement)) return;
    focusQuietly(e.currentTarget);
  };

  const onKeyDown = (e: KeyboardEvent<HTMLElement>, float: Float) => {
    const el = e.currentTarget;
    if (
      el.contains(e.target as Node) &&
      (e.ctrlKey || e.metaKey) &&
      !e.altKey &&
      !e.shiftKey &&
      e.key.toLowerCase() === 'd'
    ) {
      // The browser would make a bookmark.
      e.preventDefault();
      const file = grid.sheet.floatFile?.(float.id);
      if (file && !readOnly) paste(file, float);
      return;
    }
    // A menu that it opened lies elsewhere in the page.
    if (!el.contains(e.target as Node) || e.ctrlKey || e.metaKey || e.altKey) return;
    if (e.key === 'Escape') {
      if (drag.current) end(false);
      else if (e.target === el) props.onLeave();
      else el.focus({ preventScroll: true });
      return e.preventDefault();
    }
    if (e.target !== el) return;
    const arrow = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }[
      e.key
    ];
    if (e.key === 'Enter') {
      const parts = el.querySelectorAll<HTMLElement>('[tabindex="0"]');
      [...parts].find((part) => part.checkVisibility())?.focus();
    } else if ((e.key === 'Delete' || e.key === 'Backspace') && !readOnly) {
      grid.removeFloat(float);
      ignoreRepeats(e.key);
      say(`${float.label} removed.`);
      props.onLeave();
    } else if (arrow && !readOnly && !drag.current) {
      const [across, down] = arrow as [number, number];
      const { rows, cols } = view();
      const { cell } = float;
      const size = (key: 'width' | 'height', by: number) =>
        by ? Math.min(MOST, Math.max(Math.min(LEAST[key], float[key]), float[key] + by * STEP)) : float[key]; // prettier-ignore
      const to = e.shiftKey
        ? { cell, width: size('width', across), height: size('height', down) }
        : {
            cell: {
              row: down ? rows.step(cell.row, down) : cell.row,
              col: across ? cols.step(cell.col, across) : cell.col,
            },
            width: float.width,
            height: float.height,
          };
      grid.placeFloat(float, to);
      reveal(to);
      say(e.shiftKey ? `${to.width} by ${to.height} pixels.` : `At ${cellName(to.cell)}.`);
    } else if (!arrow) return;
    e.preventDefault();
  };

  const stop = (e: SyntheticEvent) => e.stopPropagation();
  /** The menu is that of its content, also from its edges and while all of it has the focus. */
  const onContextMenu = (e: MouseEvent<HTMLElement>) => {
    e.stopPropagation();
    const on = e.target as HTMLElement;
    if (on !== e.currentTarget && !on.dataset.edge) return;
    const { clientX, clientY, button } = e;
    const same = { bubbles: true, cancelable: true, button, clientX, clientY };
    const asked = new window.MouseEvent('contextmenu', same);
    // Not the browser's menu as well, when the content has one.
    if (e.currentTarget.firstElementChild?.dispatchEvent(asked) === false) e.preventDefault();
  };
  return (
    <div className="sg-floats">
      <div ref={layer} className="sg-floats-layer">
        <div ref={target} className="sg-float-target" hidden />
        {floats.map((float) => (
          <div
            key={float.id}
            ref={(el) => {
              if (el) boxes.current.set(float.id, el);
              else boxes.current.delete(float.id);
            }}
            className="sg-float"
            role="group"
            aria-label={`${float.label}, at ${cellName(float.cell)}`}
            aria-describedby={help}
            data-float={float.id}
            data-fixed={readOnly || undefined}
            tabIndex={0}
            onBlur={(e) => {
              // Unless only the window lost it: then it comes back.
              if (document.activeElement === e.target) away.current = e.target;
              else held.current = null;
            }}
            onFocus={(e) => {
              // Also in a menu that it opened, which lies elsewhere in the page.
              held.current = float.id;
              const back = away.current === e.target;
              away.current = null;
              if (back) return;
              // With the keyboard, that can be one out of sight, or a part of one.
              if (!e.target.matches(':focus-visible') || drag.current || quiet.current) return;
              if (e.target === e.currentTarget) reveal(float);
              else if (e.currentTarget.contains(e.target)) revealPart(float, e.target);
            }}
            onPointerDown={(e) => onPointerDown(e, float)}
            onPointerMove={onPointerMove}
            onPointerEnter={props.onEnter}
            onPointerUp={(e) => e.pointerId === drag.current?.pointer && end(true)}
            onPointerCancel={(e) => e.pointerId === drag.current?.pointer && end(false)}
            onMouseDown={onMouseDown}
            onDoubleClick={(e) => {
              stop(e);
              // Whoever drags has the pointer, so what is under it is looked up.
              const on = document.elementFromPoint(e.clientX, e.clientY);
              if (e.currentTarget.contains(on) && !on?.closest('button')) props.onOpen?.(float);
            }}
            onContextMenuCapture={(e) => {
              // What cannot be put into a cell yet keeps the focus.
              if (!(grid.state.asker ?? grid).state.edit) return;
              e.preventDefault();
              e.stopPropagation();
            }}
            onContextMenu={onContextMenu}
            onKeyDown={(e) => onKeyDown(e, float)}
          >
            {render(float)}
            {!readOnly &&
              ['right', 'bottom', 'corner'].map((edge) => (
                <div key={edge} className="sg-float-grip" data-edge={edge} aria-hidden />
              ))}
          </div>
        ))}
        <span id={help} hidden>
          {readOnly
            ? 'Enter goes into it, and Escape back to the cells.'
            : 'Move it with the arrow keys, and resize it with Shift. Delete removes it. Enter goes into it, and Escape back to the cells.'}
        </span>
      </div>
    </div>
  );
});
