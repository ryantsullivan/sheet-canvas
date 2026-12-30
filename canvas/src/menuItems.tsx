import type { ComponentType } from 'react';
import type { Command, MenuEntry } from '@canvas/design';
import { ICON_SIZE } from '@canvas/design/icons';

export type Icon = ComponentType<{ size?: number }>;

/** One command of a menu, which has no name of its own elsewhere. */
export interface Entry {
  label: string;
  /** Tells it from another of the same label in the command menu. */
  id?: string;
  icon?: Icon;
  /** Its keys, as `Mod-Shift-K`. */
  keys?: string | undefined;
  off?: boolean | undefined;
  /** Other words that find it in the command menu. */
  words?: string[];
  act: () => void;
}

/** A menu of commands behind a name. */
export interface Within {
  label: string;
  icon?: Icon;
  within: Entry[][];
}

const drawn = (Picture: Icon | undefined) =>
  Picture && (
    <span className="sc-menu-picture" aria-hidden="true">
      <Picture size={ICON_SIZE.lg} />
    </span>
  );

/** Entries as commands under one heading, those behind a name included. */
export const commandsOf = (group: string, entries: (Entry | Within)[]): Command[] =>
  entries.flatMap((one) =>
    'within' in one
      ? commandsOf(group, one.within.flat()).map((inner) => ({
          ...inner,
          keywords: [...(inner.keywords ?? []), one.label],
        }))
      : [
          {
            ...command(one),
            id: `${group}: ${one.id ?? one.label}`,
            group,
            keywords: one.words ?? [],
          },
        ],
  );

const command = ({ label, icon, keys = '', off, act }: Entry): Command => ({
  id: label,
  title: label,
  group: '',
  icon: drawn(icon),
  keys,
  enabled: !off,
  run: act,
});

/** Groups of entries, as the shared menus take them. */
export const menuOf = (groups: (Entry | Within)[][]): MenuEntry[][] =>
  groups.map((group) =>
    group.map((one) =>
      'within' in one
        ? {
            id: one.label,
            title: one.label,
            icon: drawn(one.icon),
            within: one.within.map((inner) => inner.map(command)),
          }
        : command(one),
    ),
  );

/** Gives the keys back as a menu goes, unless the person has gone on somewhere else already. */
export const givesBack = (to: () => void) => () => {
  const at = document.activeElement;
  if (!at || at === document.body || at.closest('[role="menu"]')) to();
};
