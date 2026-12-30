// Where the keys were before a menu took them, so that what closes can give them back. A menu that is
// open when another opens, or that opens a dialog, is never the answer: it is gone a moment later.
import { useRef } from 'react';
import { typesIn } from '../commands';

type Focusable = HTMLElement | SVGElement;

let held: Focusable | null = null;
let keys = false;

/** What had the focus, going out through any menu it is in now. */
export function cameFrom(): Focusable | null {
  let at = document.activeElement;
  for (let menu = at?.closest('[role="menu"]'); menu; menu = at?.closest('[role="menu"]')) {
    // A dropdown is named by its button. A right-click menu has none, so what was held still is.
    const button = document.getElementById(menu.getAttribute('aria-labelledby') ?? '');
    if (!button) return held;
    at = button;
  }
  return at && at !== document.body ? (at as Focusable) : null;
}

/** As a menu opens: a press may already have taken the focus from where it was. */
export const cameFromBeforePress = (): Focusable | null => cameFrom() ?? held;

/** What had the focus just before the last press or key. */
export const heldBefore = (): Focusable | null => held;

/** Whether the last thing the person did was press a key. */
export const byKeys = () => keys;

/**
 * For a menu that is opened with a press while someone writes, and closed without a choice: the keys go back
 * to the words, or what is typed next is lost on the menu's button.
 */
export function useKeysBack() {
  const from = useRef<Focusable | null>(null);
  const dismissed = useRef(false);
  return {
    opened() {
      from.current = keys ? null : held;
      dismissed.current = false;
    },
    dismissed() {
      dismissed.current = true;
    },
    /** As the menu gives the focus back. Whether it went to the words. */
    closed(e: Event): boolean {
      if (leaveGoneOn(e)) return false;
      const to = dismissed.current ? from.current : null;
      if (!to?.isConnected || !typesIn(to)) return false;
      e.preventDefault();
      giveBack(to);
      return true;
    },
  };
}

export function giveBack(to: Focusable | null) {
  if (to?.isConnected) to.focus({ preventScroll: true });
}

/**
 * For `onCloseAutoFocus`, which comes a moment after something has closed. Whether the person has gone on by
 * then, to a field or whatever else takes what is typed, or to another menu, which would close as it loses
 * the keys. They stay there, or the next words would land in the place that was left.
 */
export function leaveGoneOn(e: Event): boolean {
  const at = document.activeElement;
  const gone =
    typesIn(at) ||
    at?.matches('[data-canvas-keys], iframe') ||
    at?.closest('[role="menu"][data-state="open"]');
  if (gone) e.preventDefault();
  return !!gone;
}

/** The same for a popover, when a dialog has opened meanwhile. */
export function leaveToDialog(e: Event) {
  if (!leaveGoneOn(e) && document.activeElement?.closest('[role="dialog"]')) e.preventDefault();
}

/** Focus something that cannot be reached with Tab, for as long as it has the focus. */
export function focusOn(to: HTMLElement) {
  to.focus({ preventScroll: true });
  if (document.activeElement === to) return;
  to.tabIndex = -1;
  to.addEventListener('blur', () => to.removeAttribute('tabindex'), { once: true });
  to.focus({ preventScroll: true });
}

/** The content, where the link at the start of the page leads. */
export function toContent() {
  const id = document.querySelector('a.dc-skip')?.getAttribute('href')?.slice(1);
  const content = id && document.getElementById(id);
  if (content) focusOn(content);
}

/** Gives the keys back, or to the content where it cannot take them: it can be gone, hidden or turned off. */
export function giveBackOrToContent(to: Element | null) {
  if (to?.isConnected) giveBack(to as Focusable);
  if (!to || document.activeElement !== to) toContent();
}

/**
 * The way back out of a field: call `came` as it gets the focus, `left` as it loses it, and `back` to give
 * the keys to what had them before, or to the content.
 */
export function wayBack() {
  let from: Element | null = null;
  let away = false;
  return {
    came(field: HTMLElement, before: EventTarget | null) {
      // The person only went to another window meanwhile.
      const returned = away && !before;
      away = false;
      if (returned || !(before instanceof Element || before === null)) return;
      const composer = field.closest('.dc-composer');
      if (before && composer?.contains(before)) return;
      // In another comment, the next Escape would take the words that wait there.
      from = composer && before?.closest('.dc-composer') ? null : before;
    },
    left(field: HTMLElement) {
      away = document.activeElement === field;
    },
    back() {
      giveBackOrToContent(from);
    },
  };
}

if (typeof document !== 'undefined') {
  const keep = (e: Event) => {
    held = cameFrom();
    keys = e.type === 'keydown';
  };
  document.addEventListener('pointerdown', keep, true);
  document.addEventListener('keydown', keep, true);
}
