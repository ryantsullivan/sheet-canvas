import {
  useEffect,
  useRef,
  useState,
  type ReactElement,
  type ReactNode,
  type SyntheticEvent,
} from 'react';
import { Slot } from 'radix-ui';
import { ContextMenu, LONG_PRESS_ROOM, type MenuEntry } from '@canvas/design';

/** One thing to do, in a menu. */
export interface Choice {
  label: string;
  icon?: ReactNode;
  /** The keys that do the same. */
  keys?: string;
  act: () => void;
}

/** What a menu offers, in groups with a line between them. What is not there now is left out. */
export type Choices = readonly (readonly (Choice | false | null | undefined)[])[];

/** The same for the shared menus, whether a button or a right click opens them. */
export const entriesOf = (choices: Choices): MenuEntry[][] =>
  choices.map((group) =>
    group
      .filter((choice) => !!choice)
      .map(({ label, icon, keys = '', act }) => ({
        id: label,
        title: label,
        group: '',
        icon,
        keys,
        enabled: true,
        run: act,
      })),
  );

export interface Found {
  /** What the menu is about, for screen readers. */
  label: string;
  choices: Choices;
}

const TYPED =
  'input:not([type="range"], [type="radio"], [type="checkbox"]), textarea, select, [contenteditable]';

const isSelected = (on: Element) => {
  const words = getSelection();
  return !!words && !words.isCollapsed && words.containsNode(on, true);
};

/**
 * The menu of a right click, a finger held down, Shift+F10 or the Menu key, anywhere inside an
 * element. `look` says what it opened on, and `offer` what can be done with that now. Fields and
 * selected words keep the browser's own menu.
 */
export function PointMenu<Part>({
  look,
  offer,
  children,
}: {
  look: (on: Element) => Part;
  offer: (part: Part) => Found;
  children: ReactElement;
}) {
  const [part, setPart] = useState<{ is: Part } | null>(null);
  /** A finger is down that asks for no menu, however long it stays. */
  const [quiet, setQuiet] = useState(false);
  /** The last press, until a key follows it. */
  const press = useRef<{ x: number; y: number; id: number; selected: boolean }>(undefined);
  useEffect(() => {
    // Whoever drags what is inside may have taken the pointer, so this listens everywhere.
    const move = (e: PointerEvent) => {
      const { current: p } = press;
      if (e.pointerType === 'mouse' || p?.id !== e.pointerId) return;
      if (Math.hypot(e.clientX - p.x, e.clientY - p.y) > LONG_PRESS_ROOM) setQuiet(true);
    };
    const up = () => setQuiet(false);
    const key = () => (press.current = undefined);
    addEventListener('pointermove', move, true);
    addEventListener('pointerup', up, true);
    addEventListener('pointercancel', up, true);
    addEventListener('keydown', key, true);
    return () => {
      removeEventListener('pointermove', move, true);
      removeEventListener('pointerup', up, true);
      removeEventListener('pointercancel', up, true);
      removeEventListener('keydown', key, true);
    };
  }, []);
  const target = (e: SyntheticEvent) => {
    const at = e.target as Element;
    // A menu or a panel that was opened from here lies elsewhere in the page.
    return e.currentTarget.contains(at) && !at.closest(TYPED) ? at : null;
  };
  const found = part && offer(part.is);
  return (
    <ContextMenu
      label={found?.label ?? ''}
      groups={entriesOf(found?.choices ?? [])}
      disabled={quiet}
      onOpen={({ target }) => setPart({ is: look(target) })}
    >
      <Slot.Root
        onPointerDownCapture={(e) => {
          const on = target(e);
          // Before the browser selects the word under a right click, as some do.
          const selected = !!on && isSelected(on);
          press.current = { x: e.clientX, y: e.clientY, id: e.pointerId, selected };
          if (e.pointerType !== 'mouse') setQuiet(!on || selected);
        }}
        onContextMenuCapture={(e) => {
          const on = target(e);
          const { current: p } = press;
          // Whoever holds this passes it on for all of it, whatever is selected in there.
          const passed = !e.nativeEvent.isTrusted;
          const selected = !!on && !passed && (p ? p.selected : isSelected(on));
          if (!on || selected || quiet) return e.stopPropagation();
          if (p && !passed && isSelected(on)) getSelection()!.removeAllRanges();
        }}
      >
        {children}
      </Slot.Root>
    </ContextMenu>
  );
}

/** Copies a text, and says in words whether that worked. */
export async function copy(
  text: string,
  name: string,
): Promise<{ words: string; failed: boolean }> {
  try {
    // Not there at all on a page that is not secure.
    await navigator.clipboard.writeText(text);
    return { words: `${name} is copied.`, failed: false };
  } catch {
    return { words: `${name} could not be copied. It is ${text}`, failed: true };
  }
}
