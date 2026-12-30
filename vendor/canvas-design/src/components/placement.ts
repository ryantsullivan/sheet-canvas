// Where a floating toolbar stands: over what it is about, clear of what is around it, inside the view.
import { useEffect, useLayoutEffect, useRef, type RefObject } from 'react';

/** A box on the screen, as `getBoundingClientRect` gives it. */
export interface Box {
  left: number;
  top: number;
  right: number;
  bottom: number;
}

/** How far a toolbar stays from what it is about, and from the edges of the view, in pixels. */
const APART = 14;
const EDGE = 8;
/** How far it stays from what is only near, and how far off it can go to cover nothing. */
const CLEAR = 6;
const FAR = 96;
/** Up to how wide the view is narrow, such as in a window beside a terminal. */
const NARROW = 640;

const around = (boxes: Box[]): Box => ({
  left: Math.min(...boxes.map((b) => b.left)),
  top: Math.min(...boxes.map((b) => b.top)),
  right: Math.max(...boxes.map((b) => b.right)),
  bottom: Math.max(...boxes.map((b) => b.bottom)),
});

/** How much of `a` is under `b`, in square pixels. */
const under = (a: Box, b: Box) =>
  Math.max(0, Math.min(a.right, b.right) - Math.max(a.left, b.left)) *
  Math.max(0, Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top));

/**
 * Where to put a toolbar of `size` for what is selected (`over`), or null while that is out of sight.
 * It stands above the selection in the middle. Where that would cover something in `avoid`, it goes to
 * the right or left end, then below, then farther off: beside it, or just past what is in the way. When
 * every place covers something, it takes the one that covers the least. It keeps out from under `covers`.
 * With no room above or below, it stands at the top of the view.
 */
export function placeToolbar({
  over,
  view,
  size,
  avoid = [],
  covers = [],
  content,
}: {
  over: Box[];
  /** The part of the window that the content is seen through. */
  view: Box;
  size: { width: number; height: number };
  /** What the person reads around the selection, such as the text of the other boxes. */
  avoid?: Box[];
  /** What lies over the content and would cover the toolbar, such as a button in a corner. */
  covers?: Box[];
  /** The page, slide or artboard. In a narrow view the toolbar stands above all of it if it can. */
  content?: Box;
}): { left: number; top: number } | null {
  if (over.length === 0) return null;
  const it = around(over);
  if (
    it.bottom < view.top ||
    it.top > view.bottom ||
    it.right < view.left ||
    it.left > view.right
  ) {
    return null;
  }
  const { width, height } = size;
  const inside = (left: number) =>
    Math.max(view.left + EDGE, Math.min(left, view.right - EDGE - width));
  const middle = inside((it.left + it.right - width) / 2);
  const fits = (top: number) => top >= view.top + EDGE && top + height <= view.bottom - EDGE;

  if (content && view.right - view.left <= NARROW) {
    const top = Math.min(content.top, it.top) - APART - height;
    if (fits(top)) return { left: middle, top };
  }
  const above = it.top - APART - height;
  const below = it.bottom + APART;
  const away = (top: number) => Math.max(above - top, top - below);
  const lefts = [middle, inside(it.right - width), inside(it.left)];
  const rows = [above, below].filter(fits);
  const all = rows.flatMap((top) => lefts.map((left) => ({ left, top })));
  // Beside a cover that is in the way, as long as that is still at the selection.
  for (const top of rows)
    for (const cover of covers) {
      const left = inside(cover.left - EDGE - width);
      const inTheWay = cover.top < top + height && top < cover.bottom;
      if (inTheWay && left + width > it.left && left < it.right) all.push({ left, top });
    }
  if (!all.length) return { left: middle, top: view.top + EDGE };
  const covered = ({ left, top }: { left: number; top: number }, by: Box[]) => {
    const bar = { left, top, right: left + width, bottom: top + height };
    return by.reduce((sum, box) => sum + under(box, bar), 0);
  };
  const open = all.filter((place) => covered(place, covers) === 0);
  const places = open.length ? open : all;
  const hides = places.map((place) => covered(place, avoid));
  const least = Math.min(...hides);
  if (least > 0) {
    // It still has to be plain what it is about, so not far off, and never over the selection itself.
    const beside = [it.right + APART, it.left - APART - width]
      .filter((left) => inside(left) === left)
      .map((left) => ({ left, top: (it.top + it.bottom - height) / 2 }));
    const past = avoid
      .flatMap((box) => [box.top - CLEAR - height, box.bottom + CLEAR])
      .filter((top) => (top < above && above - top <= FAR) || (top > below && top - below <= FAR))
      .sort((a, b) => away(a) - away(b))
      .flatMap((top) => lefts.map((left) => ({ left, top })));
    // Between the selection and the edge of the view, closer to both than it stands elsewhere.
    const tight =
      it.top - CLEAR - height >= view.top + CLEAR
        ? lefts.map((left) => ({ left, top: it.top - CLEAR - height }))
        : [];
    const free = [...beside, ...tight, ...past].find(
      (place) =>
        (tight.includes(place) || fits(place.top)) &&
        covered(place, [...avoid, ...covers, ...over]) === 0,
    );
    if (free) return free;
  }
  return places[hides.indexOf(least)]!;
}

/**
 * Keeps a toolbar where `placeToolbar` says, as the selection moves, the view scrolls or the window
 * changes. The toolbar is `position: absolute` in the element it is placed in, and the view is a
 * scrolling element that does not hold it.
 */
export function useToolbarPlace(
  bar: RefObject<HTMLElement | null>,
  {
    view,
    over,
    avoid,
    content,
  }: {
    view: () => HTMLElement | null;
    over: () => Box[];
    avoid?: () => Box[];
    content?: () => Element | null;
  },
): void {
  const put = () => {
    const el = bar.current;
    const seen = view()?.getBoundingClientRect();
    const area = el?.offsetParent?.getBoundingClientRect();
    if (!el || !seen || !area) return;
    // As wide as its buttons need, not as the space beside where it last stood.
    el.style.width = 'max-content';
    const at = placeToolbar({
      over: over(),
      view: seen,
      size: { width: el.offsetWidth, height: el.offsetHeight },
      avoid: avoid?.(),
      covers: [...document.querySelectorAll('.dc-panel-toggle')]
        .map((button) => button.getBoundingClientRect())
        .filter((box) => box.width > 0),
      content: content?.()?.getBoundingClientRect(),
    });
    el.style.visibility = at ? '' : 'hidden';
    // Out of sight it stands in the corner, so that it never makes the page wider than the window.
    el.style.left = at ? `${Math.round(at.left - area.left)}px` : '0';
    el.style.top = at ? `${Math.round(at.top - area.top)}px` : '0';
  };
  // After every draw: the selection, its place or the zoom may be what changed.
  const now = useRef(put);
  useLayoutEffect(() => {
    now.current = put;
    put();
  });
  // And between draws. What is watched may come later than the toolbar, or be replaced under it.
  const watched = useRef<{ elements: (Element | null)[]; stop: () => void }>(null);
  useEffect(() => {
    const scrolls = view();
    const elements = [scrolls, content?.() ?? null, bar.current];
    if (watched.current?.elements.every((el, i) => el === elements[i])) return;
    watched.current?.stop();
    const again = () => now.current();
    const sized = new ResizeObserver(again);
    for (const el of elements) if (el) sized.observe(el);
    scrolls?.addEventListener('scroll', again);
    watched.current = {
      elements,
      stop: () => {
        sized.disconnect();
        scrolls?.removeEventListener('scroll', again);
      },
    };
  });
  useEffect(
    () => () => {
      watched.current?.stop();
      watched.current = null;
    },
    [],
  );
}
