import type { ReactNode } from 'react';
import type { ContextMenu, DropdownMenu } from 'radix-ui';
import type { Command } from '../commands';
import { Check, ChevronRight } from '../icons';
import { Kbd } from './Button';

/** One command in a menu, or a menu of them behind a name. */
export type MenuEntry =
  Command | { id: string; title: string; icon?: ReactNode; within: Command[][] };

/** What a menu shows: entries in groups, with a line between them. */
export function CommandItems({
  menu,
  groups,
  onChoose,
}: {
  /** The kind of menu it is in. */
  menu: typeof DropdownMenu | typeof ContextMenu;
  groups: MenuEntry[][];
  onChoose: (command: Command) => void;
}) {
  // Both kinds of menu have the same parts, with the same names.
  const Menu = menu as typeof DropdownMenu;
  const shown = groups.filter((g) => g.length > 0);
  // Names line up, so one picture in a menu makes room beside every name.
  const mark = (e: MenuEntry) =>
    'checked' in e && e.checked !== undefined
      ? e.checked && <Check size={14} aria-hidden="true" />
      : e.icon;
  const pictured = shown.flat().some((e) => e.icon || ('checked' in e && e.checked !== undefined));
  const name = (e: MenuEntry) => (
    <>
      {pictured && <span className="dc-menu-icon">{mark(e)}</span>}
      <span className="dc-menu-label">{e.title}</span>
    </>
  );
  return shown.map((group, i) => (
    <Menu.Group key={group[0]!.id}>
      {i > 0 && <Menu.Separator className="dc-menu-separator" />}
      {group.map((e) =>
        'within' in e ? (
          <Menu.Sub key={e.id}>
            <Menu.SubTrigger
              className="dc-menu-item"
              disabled={!e.within.flat().some((c) => c.enabled)}
            >
              {name(e)}
              <ChevronRight size={14} aria-hidden="true" className="dc-menu-arrow" />
            </Menu.SubTrigger>
            <Menu.Portal>
              <Menu.SubContent className="dc-menu" sideOffset={4} collisionPadding={8}>
                <CommandItems menu={menu} groups={e.within} onChoose={onChoose} />
              </Menu.SubContent>
            </Menu.Portal>
          </Menu.Sub>
        ) : (
          <Item key={e.id} menu={Menu} command={e} onChoose={onChoose}>
            {name(e)}
            {e.keys && <Kbd keys={e.keys} />}
          </Item>
        ),
      )}
    </Menu.Group>
  ));
}

/** One entry; one that is on or off tells a screen reader which. */
function Item({
  menu: Menu,
  command,
  onChoose,
  children,
}: {
  menu: typeof DropdownMenu;
  command: Command;
  onChoose: (command: Command) => void;
  children: ReactNode;
}) {
  const same = {
    className: 'dc-menu-item',
    disabled: !command.enabled,
    onSelect: () => onChoose(command),
  };
  return command.checked === undefined ? (
    <Menu.Item {...same}>{children}</Menu.Item>
  ) : (
    <Menu.CheckboxItem checked={command.checked} {...same}>
      {children}
    </Menu.CheckboxItem>
  );
}
