import {
  useRef,
  useState,
  type MouseEvent,
  type PointerEvent,
  type ReactElement,
  type SyntheticEvent,
} from 'react';
import { ContextMenu as RContextMenu } from 'radix-ui';
import type { Command } from '../commands';
import { CommandItems, type MenuEntry } from './CommandItems';
import { byKeys, cameFromBeforePress, giveBack, leaveGoneOn } from './focus';
import { notOutside, useOutsideOnlyCloses } from './press';

/** For a field inside something with a menu: it keeps the browser's own, from a long press too. */
export const browserMenu = {
  onContextMenu: (e: SyntheticEvent) => e.stopPropagation(),
  onPointerDown: (e: PointerEvent) => {
    if (e.pointerType !== 'mouse') e.stopPropagation();
  },
};

/** How a menu came to open. */
export interface Opening {
  /** What was pressed, or what had the keys. */
  target: Element;
  x: number;
  y: number;
  /** By Shift with F10 or the Menu key, not by a press. */
  byKeys: boolean;
}

/**
 * How far a finger may move in a long press, in pixels. A canvas starts a drag by touch or pen only
 * beyond the same, or the menu opens in the middle of a small one.
 */
export const LONG_PRESS_ROOM = 10;

/** How long a finger rests before the menu opens, in milliseconds, as in the menu that this one is made of. */
const LONG_PRESS = 700;

type Press = globalThis.PointerEvent;

/** The touch that may become a long press, whichever menu it is for. */
let press: { first: Press; taken: boolean; stop: () => void } | null = null;

/** The fingers and pens that are down, and whether there were several since the first. */
const fingers = new Set<number>();
let several = false;

if (typeof document !== 'undefined') {
  const down = (e: Press) => {
    if (e.pointerType === 'mouse') return;
    // The first one again: the last one went without a word.
    if (e.isPrimary || fingers.has(e.pointerId)) fingers.clear();
    fingers.add(e.pointerId);
    several = fingers.size > 1;
    press?.stop();
  };
  const up = (e: Press) => {
    fingers.delete(e.pointerId);
    if (!fingers.size) several = false;
    press?.stop();
  };
  addEventListener('pointerdown', down, true);
  addEventListener('pointerup', up, true);
  addEventListener('pointercancel', up, true);
}

const isSlider = (target: EventTarget | null) =>
  target instanceof Element && target.matches('input[type="range"], [role="slider"]');

/** Tells what follows a finger that it has gone, so that nothing is dragged once the menu is open. */
function letGo({ target, pointerId, pointerType, isPrimary, clientX, clientY }: Press) {
  const about = { pointerId, pointerType, isPrimary, clientX, clientY };
  target?.dispatchEvent(new PointerEvent('pointercancel', { ...about, bubbles: true }));
}

/**
 * Follows a touch from its way down. A canvas that drags things may stop the press before it comes back
 * up to the menu, which then would not know of it: here a long press asks for the menu as a right-click
 * does. One that does come up is `taken` by the menu itself.
 */
function follow(first: Press) {
  if (press || several) return;
  const timer = setTimeout(() => {
    const { target, clientX, clientY } = first;
    if (press?.taken || !(target instanceof Element) || !target.isConnected) return;
    const about = { clientX, clientY, button: 2, bubbles: true, cancelable: true };
    target.dispatchEvent(new globalThis.MouseEvent('contextmenu', about));
  }, LONG_PRESS);
  const move = (e: Press) => {
    const far = Math.hypot(e.clientX - first.clientX, e.clientY - first.clientY);
    if (far > LONG_PRESS_ROOM || (far > 0 && isSlider(first.target))) clearTimeout(timer);
  };
  // The browser may ask for the menu itself, and sooner.
  const asked = () => clearTimeout(timer);
  addEventListener('pointermove', move, true);
  addEventListener('contextmenu', asked, true);
  press = {
    first,
    taken: false,
    stop: () => {
      clearTimeout(timer);
      removeEventListener('pointermove', move, true);
      removeEventListener('contextmenu', asked, true);
      press = null;
    },
  };
}

/** The menu under a right-click: what can be done to what was pressed. */
export function ContextMenu({
  children,
  label,
  groups,
  disabled,
  onOpen,
  onClosed,
}: {
  /** The one element it opens on. */
  children: ReactElement;
  label: string;
  groups: MenuEntry[][];
  /** Leaves right-clicks to the `PageMenu` around it, or without one to the browser. */
  disabled?: boolean;
  /**
   * It opens, by a right-click, a key or a long press. Where one element shows many things, set the
   * groups here by what was pressed. A point that it answers with is where the menu opens, such as
   * beside the selection when the keys opened it.
   */
  onOpen?: (opening: Opening) => { x: number; y: number } | void;
  /**
   * Puts focus back, before what was chosen runs. Not after a right-click elsewhere. Left out, it goes to
   * what had it as the menu opened.
   */
  onClosed?: () => void;
}) {
  const content = useRef<HTMLDivElement>(null);
  const now = useRef({
    open: false,
    chosen: null as Command | null,
    /** It closed as the person pressed elsewhere, which has the keys from then on. */
    outside: false,
    from: null as ReturnType<typeof cameFromBeforePress>,
    /** The touch that a long press begins with. */
    touch: null as Opening | null,
  }).current;
  const [isOpen, setOpen] = useState(false);
  useOutsideOnlyCloses(isOpen, content, () => {
    now.open = false;
    setOpen(false);
  });
  const run = () => {
    const command = now.chosen;
    now.chosen = null;
    if (command) setTimeout(command.run);
  };
  const choose = (command: Command) => {
    command.chosen?.();
    now.chosen = command;
  };
  const opens = (opening: Opening) => {
    // Opened again before the last closing was over: what was chosen then still runs.
    run();
    now.open = true;
    now.outside = false;
    now.touch = null;
    now.from = cameFromBeforePress();
    if (press) letGo(press.first);
    return onOpen?.(opening);
  };
  const open = (e: MouseEvent) => {
    // A menu inside this one has answered, or one around it will.
    if (disabled || e.defaultPrevented) return;
    const at = opens({
      target: e.target as Element,
      x: e.clientX,
      y: e.clientY,
      byKeys: byKeys(),
    });
    // The menu opens where the event says.
    if (at) Object.assign(e, { clientX: at.x, clientY: at.y });
  };
  return (
    <RContextMenu.Root
      modal={false}
      open={isOpen}
      onOpenChange={(open) => {
        // Two fingers zoom or scroll, however long they rest.
        if (open && !now.open && several) return;
        setOpen(open);
        now.open = open;
        if (!open) return;
        if (now.touch) opens(now.touch);
        // A menu that had not quite gone does not take the focus by itself.
        content.current?.focus({ preventScroll: true });
      }}
    >
      <RContextMenu.Trigger
        asChild
        disabled={disabled}
        onContextMenu={open}
        onPointerDownCapture={(e) => {
          if (disabled || e.pointerType === 'mouse') return;
          if (e.currentTarget.contains(e.target as Element)) follow(e.nativeEvent);
        }}
        onPointerDown={(e) => {
          // A dialog in the page is no part of what has the menu. Only the menu's own long press is told so: stopping the
          // event would keep it from the dialog too, which closes at a press outside it.
          if (!e.currentTarget.contains(e.target as Node)) {
            now.touch = null;
            e.defaultPrevented = true;
            return;
          }
          if (press && !disabled && !e.defaultPrevented) press.taken = true;
          now.touch =
            disabled || e.pointerType === 'mouse'
              ? null
              : { target: e.target as Element, x: e.clientX, y: e.clientY, byKeys: false };
        }}
        onPointerMove={(e) => {
          // A finger that rests still wobbles, which without this would end the long press.
          const from = now.touch;
          if (!from || isSlider(from.target)) return;
          if (Math.hypot(e.clientX - from.x, e.clientY - from.y) <= LONG_PRESS_ROOM)
            e.preventDefault();
        }}
      >
        {children}
      </RContextMenu.Trigger>
      <RContextMenu.Portal>
        <RContextMenu.Content
          ref={content}
          className="dc-menu"
          aria-label={label}
          collisionPadding={8}
          onInteractOutside={() => (now.outside = true)}
          onPointerDownOutside={notOutside(content)}
          onCloseAutoFocus={(e) => {
            e.preventDefault();
            // It is open again, and has the keys.
            if (now.open) return;
            if (!leaveGoneOn(e) && (now.chosen || !now.outside)) {
              if (onClosed) onClosed();
              else giveBack(now.from);
            }
            now.outside = false;
            run();
          }}
        >
          <CommandItems menu={RContextMenu} groups={groups} onChoose={choose} />
        </RContextMenu.Content>
      </RContextMenu.Portal>
    </RContextMenu.Root>
  );
}
