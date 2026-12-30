import { useEffect, useRef, type RefObject } from 'react';

type Ref = RefObject<HTMLElement | null>;

const MAC = typeof navigator !== 'undefined' && /Mac/.test(navigator.platform);

/**
 * While a menu is open, a press outside closes it and does nothing else. The whole press is held back,
 * not only its click, as a canvas selects, draws or drags from the press on. The focus stays in the menu
 * for it to give back. The menu's button is left out, as it closes the menu itself, and so are the other
 * buttons of a mouse: a right-click goes on to open the menu of what is under it.
 */
export function useOutsideOnlyCloses(
  open: boolean,
  content: Ref,
  close: () => void,
  button?: Ref,
): void {
  const latest = useRef(close);
  latest.current = close;
  useEffect(() => {
    if (!open) return;
    const press = (e: PointerEvent) => {
      const on = e.target instanceof Element ? e.target : null;
      // On a Mac, Control with a press is a right-click.
      if (e.button !== 0 || (MAC && e.ctrlKey) || button?.current?.contains(on)) return;
      // A submenu or a tooltip is outside the menu in the page, and part of it to the person.
      if (content.current?.contains(on) || on?.closest('[role="menu"], .dc-tooltip')) return;
      hold(e);
      latest.current();
    };
    addEventListener('pointerdown', press, true);
    return () => removeEventListener('pointerdown', press, true);
  }, [open, content, button]);
}

const REST = ['mousedown', 'touchstart', 'pointerup', 'mouseup', 'touchend', 'click'];
const OTHER = ['pointerdown', 'pointercancel', 'keydown'];

/** Keeps a press, and all that comes of it, from the page. */
function hold(press: PointerEvent) {
  const keep = (e: Event) => {
    e.stopPropagation();
    // So the press moves no focus and picks no words.
    if (e.cancelable && e.type !== 'touchstart') e.preventDefault();
  };
  // More fingers may join the first, which without it the page would take for a press of their own.
  const down = new Set([press.pointerId]);
  let timer: ReturnType<typeof setTimeout>;
  const rest = (e: Event) => {
    keep(e);
    if (e.type === 'click') return stop();
    if (e.type !== 'pointerup') return;
    down.delete((e as PointerEvent).pointerId);
    // On touch the click comes a moment later, and after a drag it may not come at all.
    if (!down.size) timer = setTimeout(stop, 400);
  };
  const other = (e: Event) => {
    if (e === press) return;
    // A key that is held repeats while the press goes on.
    if (!down.size) return stop();
    if (e.type === 'keydown') return;
    keep(e);
    if (e.type === 'pointerdown') down.add((e as PointerEvent).pointerId);
    else down.delete((e as PointerEvent).pointerId);
    if (!down.size) stop();
  };
  const stop = () => {
    clearTimeout(timer);
    for (const type of REST) removeEventListener(type, rest, true);
    for (const type of OTHER) removeEventListener(type, other, true);
  };
  keep(press);
  for (const type of REST) addEventListener(type, rest, { capture: true, passive: false });
  for (const type of OTHER) addEventListener(type, other, true);
}

/**
 * For `onPointerDownOutside` of a menu with a button: a press on the button is not outside, or a menu
 * that is not quite gone would close again at the press that opens it. One that is closed already has
 * nothing more to close.
 */
export const notOutside =
  (content: Ref, button?: Ref) => (e: CustomEvent<{ originalEvent: PointerEvent }>) => {
    if (
      button?.current?.contains(e.detail.originalEvent.target as Node) ||
      content.current?.dataset.state === 'closed'
    )
      e.preventDefault();
  };

let down = false;
const waiting = new Set<() => void>();

/**
 * Runs it once the mouse button that is down is let go and its click is over, or at once where none is
 * down. For what gets smaller or goes as the focus leaves it: the focus leaves as a press begins, and what
 * is pressed would move away before the click. What it returns calls it off.
 */
export function afterPress(run: () => void): () => void {
  if (down) waiting.add(run);
  else run();
  return () => waiting.delete(run);
}

if (typeof window !== 'undefined') {
  const letGo = (e: Event) => {
    if (e.type === 'blur' ? e.target !== window : (e as MouseEvent).button !== 0) return;
    down = false;
    // The click comes right after the button is let go.
    setTimeout(() => {
      if (down) return;
      for (const run of [...waiting]) {
        waiting.delete(run);
        run();
      }
    });
  };
  // The menu of a right-click can keep its mouseup to itself, and on a Mac that is Control with a press too.
  const main = (e: MouseEvent) => e.button === 0 && !(MAC && e.ctrlKey);
  addEventListener('mousedown', (e) => main(e) && (down = true), true);
  // A drag ends without a mouseup, and one outside the window may not be told.
  for (const type of ['mouseup', 'dragend', 'blur']) addEventListener(type, letGo, true);
}
