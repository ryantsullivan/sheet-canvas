import { useState, type CSSProperties, type KeyboardEvent } from 'react';
import { DropdownMenu } from 'radix-ui';
import type { Command } from '../commands';
import { Kbd } from './Button';

// Entries that are on or off have a role of their own, menuitemcheckbox.
const ITEMS = '[role^="menuitem"]:not([data-disabled])';

/** Moves through the pictures as they stand, before the menu takes the key for the next one in line. */
function step(e: KeyboardEvent<HTMLElement>, across: number) {
  const by = { ArrowLeft: -1, ArrowRight: 1, ArrowUp: -across, ArrowDown: across }[e.key];
  if (!by) return;
  const box = e.currentTarget;
  const pictures = [...box.querySelectorAll<HTMLElement>('[role="menuitem"]')];
  const from = pictures.indexOf(e.target as HTMLElement);
  if (from < 0) return;
  e.preventDefault();
  e.stopPropagation();
  let at = from + by;
  while (pictures[at]?.hasAttribute('data-disabled')) at += by;
  const to = pictures[at];
  if (to) return to.focus();
  if (Math.abs(by) === 1) return;
  // On to what is above or below them, and round from one end of the menu to the other.
  const all = [...box.closest('[role="menu"]')!.querySelectorAll<HTMLElement>(ITEMS)];
  const others = all.filter((item) => !box.contains(item));
  const after = others.findIndex((o) => box.compareDocumentPosition(o) & 4);
  const next = after < 0 ? others.length : after;
  (by > 0 ? (others[next] ?? others[0]) : (others[next - 1] ?? others.at(-1)))?.focus();
}

/**
 * Things to choose by what they look like, such as kinds of chart or shapes, in a `CommandDropdown`
 * (`before` or `after` its entries). The arrow keys go through them as they stand.
 */
export function MenuPictures({
  label,
  commands,
  choose,
  across = 4,
  named,
}: {
  /** The heading over them. */
  label: string;
  /** Each with its picture as `icon`, of any size. The one that is used now is `checked`. */
  commands: Command[];
  choose: (command: Command) => void;
  across?: number;
  /**
   * Shows each name under its picture. Without it, the heading gives the name of the one that the
   * pointer or the keys are on, which is for pictures that speak for themselves.
   */
  named?: boolean;
}) {
  const [on, setOn] = useState<Command | null>(null);
  const shown = named ? null : on;
  return (
    <>
      <div className="dc-menu-heading dc-menu-pictured" aria-hidden="true">
        {shown?.title ?? label}
        {shown?.keys && <Kbd keys={shown.keys} />}
      </div>
      <DropdownMenu.Group
        aria-label={label}
        className="dc-menu-pictures"
        data-named={named || undefined}
        style={{ '--dc-across': across } as CSSProperties}
        onKeyDownCapture={(e) => step(e, across)}
      >
        {commands.map((c) => (
          <DropdownMenu.Item
            key={c.id}
            className="dc-menu-item"
            aria-label={c.title}
            aria-current={c.checked || undefined}
            textValue={c.title}
            disabled={!c.enabled}
            onFocus={() => setOn(c)}
            onBlur={() => setOn(null)}
            onSelect={() => choose(c)}
          >
            {c.icon}
            {named && <span aria-hidden="true">{c.title}</span>}
          </DropdownMenu.Item>
        ))}
      </DropdownMenu.Group>
    </>
  );
}
