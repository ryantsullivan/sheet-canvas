import { useRef, useState, type ReactNode } from 'react';
import { DropdownMenu } from 'radix-ui';
import type { Command } from '../commands';
import { Tooltip } from './Button';
import { CommandItems, type MenuEntry } from './CommandItems';
import { useKeysBack } from './focus';
import { notOutside, useOutsideOnlyCloses } from './press';

/**
 * A button that opens a menu of commands, with their keys, ticks and submenus. What is chosen runs once
 * the menu has given the focus back, so a command can open a dialog or a panel, or move the focus itself.
 */
export function CommandDropdown({
  trigger,
  label,
  tip,
  groups,
  disabled,
  align = 'end',
  before,
  after,
}: {
  /** The button, such as a `LabelButton` or an `IconButton`. */
  trigger: ReactNode;
  /** The name of the menu, where the button does not give it. */
  label?: string;
  /** What the button is, for one with only an icon that is no `IconButton`. */
  tip?: string;
  groups: MenuEntry[][];
  disabled?: boolean;
  align?: 'start' | 'center' | 'end';
  /** More at the head of the menu, with a line under it, such as `MenuPictures`. */
  before?: (choose: (command: Command) => void) => ReactNode;
  /** More at the foot of the menu, which chooses in the same way. */
  after?: (choose: (command: Command) => void) => ReactNode;
}) {
  const chosen = useRef<Command | null>(null);
  const button = useRef<HTMLButtonElement>(null);
  const content = useRef<HTMLDivElement>(null);
  const [open, setOpen] = useState(false);
  // It does not come back by itself once the button can be used again.
  if (open && disabled) setOpen(false);
  const back = useKeysBack();
  const press = () => {
    back.dismissed();
    setOpen(false);
  };
  useOutsideOnlyCloses(open, content, press, button);
  const run = () => {
    const command = chosen.current;
    chosen.current = null;
    if (command) setTimeout(command.run);
  };
  const choose = (command: Command) => {
    command.chosen?.();
    chosen.current = command;
  };
  const opener = (
    // The tooltip has a state of its own, which would take the place of the menu's.
    <DropdownMenu.Trigger
      asChild
      ref={button}
      disabled={disabled}
      data-state={open ? 'open' : 'closed'}
    >
      {trigger}
    </DropdownMenu.Trigger>
  );
  return (
    <DropdownMenu.Root
      modal={false}
      open={open}
      onOpenChange={(opens) => {
        setOpen(opens);
        if (!opens) return;
        back.opened();
        // Opened again before the last closing was over: what was chosen then still runs, and the
        // menu does not take the focus by itself.
        run();
        content.current?.focus({ preventScroll: true });
      }}
    >
      {tip ? <Tooltip content={tip}>{opener}</Tooltip> : opener}
      <DropdownMenu.Portal>
        <DropdownMenu.Content
          ref={content}
          className="dc-menu"
          aria-label={label}
          align={align}
          sideOffset={6}
          collisionPadding={8}
          onPointerDownOutside={notOutside(content, button)}
          onEscapeKeyDown={back.dismissed}
          onCloseAutoFocus={(e) => {
            back.closed(e);
            run();
          }}
        >
          {before && (
            <>
              {before(choose)}
              <DropdownMenu.Separator className="dc-menu-separator" />
            </>
          )}
          <CommandItems menu={DropdownMenu} groups={groups} onChoose={choose} />
          {after?.(choose)}
        </DropdownMenu.Content>
      </DropdownMenu.Portal>
    </DropdownMenu.Root>
  );
}
