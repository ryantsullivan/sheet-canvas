// Everything the page can do, by name: the command menu, and the sheet that lists the keys.
import { useEffect, useState } from 'react';
import {
  CommandMenu,
  pressesKeys,
  projectFiles,
  ShortcutSheet,
  type Command,
} from '@canvas/design';

export type Shown = 'commands' | 'keys' | null;

/**
 * Which of the two a key asks for. Where the slash is typed with Shift and 7, that key draws a border in
 * the cells, as in Excel.
 */
export function commandKey(e: KeyboardEvent, inCells: boolean): Shown {
  if (pressesKeys(e, 'Mod-K')) return 'commands';
  if (inCells && pressesKeys(e, 'Mod-Shift-7')) return null;
  return pressesKeys(e, 'Mod-/') ? 'keys' : null;
}

/** The keys of the cells themselves, which are Excel's. */
const CELLS: [string, [string, string][]][] = [
  ['Everything', [['Command menu', 'Mod-K']]],
  [
    'Moving around',
    [
      ['To the end of the filled cells', 'Mod-ArrowDown'],
      ['Select from here', 'Shift-ArrowDown'],
      ['To the start of the row', 'Home'],
      ['To the first cell', 'Mod-Home'],
      ['To the last cell', 'Mod-End'],
      ['One screen down', 'PageDown'],
      ['One screen to the right', 'Alt-PageDown'],
      ['Select everything', 'Mod-A'],
      ['Select the row', 'Shift-Space'],
      ['Select the column', 'Mod-Space'],
      ['To the next part of the page', 'F6'],
      ['To the part before', 'Shift-F6'],
      ['Out of the cells, after Escape', 'Tab'],
    ],
  ],
  [
    'Typing',
    [
      ['Edit the cell', 'F2'],
      ['Take it and go down', 'Enter'],
      ['Take it and go right', 'Tab'],
      ['Fill all selected cells', 'Mod-Enter'],
      ['New line in the cell', 'Alt-Enter'],
      ['Leave it as it was', 'Escape'],
      ['Link the selected words', 'Mod-K'],
      ['Hold a reference with $', 'F4'],
      ['Add up the cells above', 'Alt-='],
      ['Open the list of the cell', 'Alt-ArrowDown'],
      ['Open the link of the cell', 'Alt-Enter'],
      ['Today’s date', 'Mod-;'],
      ['Menu of what is selected', 'Shift-F10'],
      ['Paste values only', 'Mod-Shift-V'],
      ['Delete the selected rows or columns', 'Mod--'],
      ['Fill down', 'Mod-D'],
      ['Fill right', 'Mod-R'],
      ['Show as dollars', 'Mod-Shift-4'],
      ['Show as a percentage', 'Mod-Shift-5'],
    ],
  ],
];

/** The two of them. `list` is only asked while one is open, as it goes by what is selected. */
export function Commands({
  shown,
  onShow,
  list,
  onDone,
}: {
  shown: Shown;
  onShow: (shown: Shown) => void;
  list: () => Command[];
  /** After a choice, when nothing else took the keyboard. */
  onDone: () => void;
}) {
  // What it showed stays while it fades.
  const [last, setLast] = useState<Command[]>([]);
  const now = shown ? list() : last;
  useEffect(() => {
    if (shown) setLast(list());
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [shown]);
  // The menu that opened it would keep the keys, and what is typed next belongs in the cells.
  const given = now.map((one) => ({
    ...one,
    run: () => {
      one.run?.();
      setTimeout(() => document.activeElement?.closest('.dc-topbar') && onDone());
    },
  }));
  const on = (which: Shown) => (open: boolean) => onShow(open ? which : null);
  return (
    <>
      <CommandMenu
        files={projectFiles}
        commands={given}
        open={shown === 'commands'}
        onOpenChange={on('commands')}
      />
      <ShortcutSheet
        commands={now}
        more={CELLS}
        open={shown === 'keys'}
        onOpenChange={on('keys')}
      />
    </>
  );
}
