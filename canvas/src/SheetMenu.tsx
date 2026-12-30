import { useEffect, useRef, useState, type ReactNode } from 'react';
import { ContextMenu, type Command, AI, AI_COMMANDS } from '@canvas/design';
import {
  ArrowDown,
  ArrowUp,
  ClipboardPaste,
  Copy,
  ExternalLink,
  Eye,
  EyeOff,
  Group,
  Lightbulb,
  Link,
  ListTodo,
  MessageSquare,
  PanelTop,
  Plus,
  Scissors,
  Sparkles,
  Table,
  Trash2,
  Ungroup,
  Unlink,
  X,
} from '@canvas/design/icons';
import {
  linksOf,
  CUT_WHOLE,
  cellName,
  chartFrom,
  colName,
  headerAt,
  height,
  pasteFrom,
  removableRows,
  type FilterValue,
  type GridController,
  type PasteWay,
  type SheetEdit,
} from '@sheet-canvas/grid';
import { FitIcon, RulesIcon, SizeIcon, TagIcon } from './FormatBar';
import { ORDER } from './HeaderMenu';
import { busy } from './busy';
import { change } from './cellsPanel';
import { kindAt, listAt, listCell } from './lists';
import { readCells, writeCells } from './clipboard';
import { linkWords } from './links';
import { commandsOf, givesBack, menuOf, type Entry, type Icon, type Within } from './menuItems';

type Axis = 'row' | 'col';
const NOUN = { row: 'row', col: 'column' };
const SIDES = { row: ['above', 'below'], col: ['to the left', 'to the right'] } as const;
const NOT_LET = 'The browser does not let the page use the clipboard here.';

/** A panel beside the sheet, when the sheet can have what it is about. */
type Panel = { open: boolean; toggle: () => void } | undefined;

export interface SheetMenuProps {
  grid: GridController;
  readOnly: boolean;
  tables: Panel;
  limits: Panel;
  rules: Panel;
  names: Panel;
  /** Explains how the active cell came to be. */
  onExplain?: (() => void) | undefined;
  /** Makes the selected rows or columns as large as what is in them. */
  onFit: (axis: Axis) => void;
  /** Asks for their size. */
  onSize: (axis: Axis) => void;
  /** Once the menu has closed, to go on in the sheet. */
  onDone: () => void;
  /** Tells screen readers what happened. */
  say: (words: string) => void;
  /** Tells everyone what could not be done. */
  onProblem: (words: string) => void;
  /** What can be done with the link of the active cell. */
  /** `to` is where some words of the cell lead. */
  links?: { open: (to?: string) => void; ask: () => void } | undefined;
  /** Starts a comment on the selected cells, or a question to Claude. */
  onComment?: ((toClaude: boolean) => void) | undefined;
  /** Shows the comment that is on the active cell, if there is one. */
  commented?: (() => (() => void) | null) | undefined;
  children: ReactNode;
}

/** The menu of a right click, or Shift+F10, on the cells and headers inside it. */
export function SheetMenu(props: SheetMenuProps) {
  // As they were when the menu opened.
  const [groups, setGroups] = useState<(Entry | Within)[][]>([]);
  const shown = useRef<GridController | null>(null);
  useEffect(() => {
    shown.current = props.grid;
    return () => {
      shown.current = null;
    };
  }, [props.grid]);
  const latest = useRef(props);
  useEffect(() => {
    latest.current = props;
  });
  const entries = () => {
    const { grid } = latest.current;
    return entriesOf({ ...latest.current, isOpen: () => shown.current === grid });
  };
  // Others can change the sheet while the menu is open. Then what was chosen is done as it is meant now,
  // or not at all.
  const guarded = (one: Entry): Entry => ({
    ...one,
    act: () => {
      const now = shown.current === props.grid && entries().flat().flatMap(each).find(({ label }) => label === one.label); // prettier-ignore
      if (now && !now.off) now.act();
      else props.onProblem('The sheet changed while the menu was open. Open it again.');
    },
  });
  const open = () =>
    setGroups(
      entries().map((group) =>
        group.map((one) =>
          'within' in one
            ? { ...one, within: one.within.map((inner) => inner.map(guarded)) }
            : guarded(one),
        ),
      ),
    );
  return (
    <ContextMenu
      label="Cells"
      groups={menuOf(groups)}
      onOpen={open}
      onClosed={givesBack(props.onDone)}
    >
      <div className="dc-page-menu">
        <div
          className="dc-page-menu"
          onPointerDown={(e) => {
            // A finger held on a chart, or on a menu of one, is not on the cells.
            const on = e.target as Element;
            const own = e.currentTarget.contains(on) && !on.closest('.sg-float');
            if (e.pointerType !== 'mouse' && !own) e.stopPropagation();
          }}
        >
          {props.children}
        </div>
      </div>
    </ContextMenu>
  );
}

/** The headings that the groups below have in the command menu. */
const HEADINGS = ['Edit', 'Edit', 'Rows and columns', 'Rows and columns', 'Data', AI, 'Edit'];

/** The same as commands, for what is selected now. */
export const sheetCommands = (props: Opened): Command[] =>
  entriesOf(props).flatMap((group, i) => commandsOf(HEADINGS[i]!, group));

const each = (one: Entry | Within): Entry[] => ('within' in one ? one.within.flat() : [one]);

interface Opened extends Omit<SheetMenuProps, 'onDone' | 'children'> {
  /** Whether the page still shows this sheet. */
  isOpen: () => boolean;
}

function entriesOf(given: Opened): (Entry | Within)[][] {
  // What was refused did not happen, and the page tells why.
  const props = { ...given, say: (words: string) => given.grid.refused || given.say(words) };
  const {
    grid,
    readOnly,
    tables,
    limits,
    rules,
    names,
    onExplain,
    onComment,
    commented,
    onFit,
    onSize,
    say,
  } = props;
  const whole = grid.wholeLines;
  const axes: Axis[] = whole ? [whole] : ['row', 'col'];
  const active = cellName(grid.state.selection.active);
  const selected = (axis: Axis) => {
    const n = grid.linesSelected(axis).reduce((n, { from, to }) => n + to - from + 1, 0);
    return n === 1 ? NOUN[axis] : `${n.toLocaleString()} ${NOUN[axis]}s`;
  };

  const insert = axes.flatMap((axis) =>
    SIDES[axis].map((side, i): Entry => {
      const to = i ? 'after' : 'before';
      const n = selected(axis);
      return {
        label: `Insert ${n} ${side}`,
        icon: Plus,
        keys: whole && !i ? 'Mod-+' : undefined,
        off: readOnly || !grid.canInsertLines(axis, to),
        act: () => {
          grid.insertLines(axis, to);
          say(`Inserted ${n} ${side}.`);
        },
      };
    }),
  );
  const remove = axes.map((axis): Entry => {
    // Rows that a filter hides stay.
    const runs = grid.linesSelected(axis);
    const gone = axis === 'row' ? removableRows(grid.sheet, runs) : runs;
    const many = gone.reduce((n, { from, to }) => n + to - from + 1, 0);
    const n = many === 1 ? NOUN[axis] : `${many.toLocaleString()} ${NOUN[axis]}s`;
    return {
      label: `Delete ${n}`,
      icon: Trash2,
      keys: whole ? 'Mod-Minus' : undefined,
      off: readOnly || !grid.canRemoveLines(axis),
      act: () => {
        grid.removeLines(axis);
        say(`Deleted ${n}. Undo brings it back.`);
      },
    };
  });
  const lines = [hiding(axes, selected, props), grouping(axes, selected, props)];
  const panel = (label: string, icon: Icon, to: Panel, keys?: string): Entry[] =>
    to ? [{ label, icon, keys, off: readOnly || to.open, act: to.toggle }] : [];
  const toComment = commented?.();
  const inTable = grid.sheet.tables?.().some(({ range }) => {
    const { row, col } = grid.state.selection.active;
    return row >= range.top && row <= range.bottom && col >= range.left && col <= range.right;
  });

  const more = [
    ...panel('Data validation', ListTodo, limits),
    ...panel('Conditional formats', RulesIcon, rules),
    ...panel('Names of cells', TagIcon, names).map((one) => ({
      ...one,
      words: ['define name', 'named range', 'name manager', 'name this cell'],
    })),
  ];
  // The order that every canvas has: the clipboard, editing, what only a sheet has, Claude, and Delete
  // last.
  return [
    clipboard(props),
    [
      ...(whole ? insert : [{ label: 'Insert', icon: Plus, within: [insert] }]),
      {
        label: 'Clear contents',
        icon: X,
        keys: 'Delete',
        off: readOnly,
        act: () => grid.clear(),
      },
      ...merging(props),
      ...(whole ? [] : linking(props)),
    ],
    whole
      ? [
          ...sizeEntries({ axes: [whole], readOnly, onFit, onSize }),
          ...lines[0]!,
          { label: 'Group and freeze', icon: Group, within: [lines[1]!, freezing(props)] },
        ]
      : [
          { label: 'Hide and group', icon: EyeOff, within: lines },
          { label: 'Freeze', icon: PanelTop, within: [freezing(props)] },
        ],
    [
      ...sorting(props),
      ...panel(inTable ? 'Table options' : 'Make a table', Table, tables, 'Mod-Alt-T'),
      ...(more.length ? [{ label: 'Rules and names', icon: RulesIcon, within: [more] }] : []),
    ],
    [
      ...(toComment ? [{ label: 'Open the comment', icon: MessageSquare, act: toComment }] : []),
      ...(onComment
        ? [
            {
              label: 'Comment',
              icon: MessageSquare,
              keys: 'Alt-M',
              off: readOnly,
              act: () => onComment(false),
            },
            {
              label: `${AI_COMMANDS.ask} about this`,
              icon: Sparkles,
              keys: 'Alt-A',
              off: readOnly,
              act: () => onComment(true),
            },
          ]
        : []),
      ...(onExplain ? [{ label: `Explain ${active}`, icon: Lightbulb, act: onExplain }] : []),
    ],
    whole ? remove : [{ label: 'Delete', icon: Trash2, within: [remove] }],
  ];
}

function clipboard({ grid, readOnly, say, onProblem, isOpen }: Opened): (Entry | Within)[] {
  const copy = async (cut: boolean) => {
    const cells = grid.copy(cut);
    if (!cells) return onProblem(grid.uncopied(cut) ?? '');
    if (await writeCells(cells)) return say(cut ? 'Cut.' : 'Copied.');
    // Nothing is outlined as copied when nothing was.
    grid.dropCopied();
    onProblem(`${NOT_LET} Use the keys for cut and copy.`);
  };
  // By what it says: it can be made anew with the same cells, as when others change the sheet.
  const chosen = () => JSON.stringify(grid.state.selection);
  const paste = async (way: PasteWay) => {
    const before = chosen();
    const found = await readCells();
    if (!found) return onProblem(`${NOT_LET} Use the keys for paste.`);
    const chart = chartFrom(found.html);
    if (chart && way === 'all') {
      if (isOpen() && chosen() === before && grid.pasteFloat(chart, grid.state.selection.active))
        say('Pasted.');
      return;
    }
    const pasted = pasteFrom(found.text, found.html, way);
    if (!pasted) return onProblem('There is nothing on the clipboard that cells can hold.');
    // The browser may have asked the person first, who went on meanwhile.
    if (!isOpen() || chosen() !== before || grid.state.edit)
      return onProblem('Other cells were chosen before the paste was ready. Paste again.');
    if (way !== 'all' && grid.state.copied?.cut && grid.isCopied(found.text))
      return onProblem(CUT_WHOLE);
    grid.paste(pasted, found.text, way === 'values');
    say('Pasted.');
  };
  return [
    { label: 'Cut', icon: Scissors, keys: 'Mod-X', off: readOnly, act: () => void copy(true) },
    { label: 'Copy', icon: Copy, keys: 'Mod-C', act: () => void copy(false) },
    {
      label: 'Paste',
      icon: ClipboardPaste,
      keys: 'Mod-V',
      off: readOnly,
      act: () => void paste('all'),
    },
    {
      label: 'Paste values only',
      icon: ClipboardPaste,
      keys: 'Mod-Shift-V',
      off: readOnly,
      act: () => void paste('values'),
    },
    {
      label: 'Paste special',
      icon: ClipboardPaste,
      within: [
        [
          {
            label: 'Paste formatting only',
            keys: 'Mod-Alt-V',
            words: ['paste special', 'same look'],
            off: readOnly || !grid.canPasteLook,
            act: () => {
              if (grid.pasteLook()) say('Pasted the formatting.');
            },
          },
          {
            label: 'Paste rows as columns',
            words: ['paste special', 'transpose', 'turn', 'swap'],
            off: readOnly,
            act: () => void paste('turned'),
          },
        ],
      ],
    },
  ];
}

/** What gives rows or columns their size. */
export const sizeEntries = (
  of: Pick<SheetMenuProps, 'readOnly' | 'onFit' | 'onSize'> & { axes: Axis[] },
): Entry[] =>
  // prettier-ignore
  of.axes.flatMap((axis) => [
    {
      label: axis === 'row' ? 'Row height' : 'Column width',
      icon: SizeIcon[axis],
      words: ['size', 'resize', axis === 'row' ? 'tall' : 'wide'],
      off: of.readOnly,
      act: () => of.onSize(axis),
    },
    {
      label: axis === 'row' ? 'Fit height to contents' : 'Fit width to contents',
      icon: FitIcon[axis],
      words: ['size', 'resize', NOUN[axis]],
      off: of.readOnly,
      act: () => of.onFit(axis),
    },
  ]);

/** More places than this are left to a click on their words. */
const MOST_LINKS = 5;

function linking({ grid, readOnly, links, say }: Opened): (Entry | Within)[] {
  if (!links) return [];
  const { row, col } = grid.state.selection.active;
  const view = grid.sheet.cell(row, col);
  const ask = (label: string): Entry => ({
    label,
    icon: Link,
    words: ['hyperlink', 'url', 'web address'],
    off: readOnly,
    act: links.ask,
  });
  const places = linksOf(view).slice(0, MOST_LINKS);
  if (!view?.link && !places.length) return [ask('Add a link')];
  const own: Entry[] = [
    ask('Change the link'),
    {
      label: 'Remove the link',
      icon: Unlink,
      off: readOnly,
      act: () => {
        grid.dress({ link: null });
        say('Removed the link.');
      },
    },
  ];
  const open: Entry = { label: 'Open the link', icon: ExternalLink, keys: 'Alt-Enter', words: ['hyperlink', 'url'], act: links.open }; // prettier-ignore
  const words = places.map((to): Entry => ({
    label: `Open ${linkWords(to)}`,
    icon: ExternalLink,
    act: () => links.open(to),
  }));
  if (!view?.link) return [{ label: 'Link', icon: Link, within: [words, [ask('Link the whole cell')]] }]; // prettier-ignore
  return [{ label: 'Link', icon: Link, within: [[open, ...words, ...(view.ownLink ? own : [])]] }];
}

function merging({ grid, readOnly, say }: Opened): Entry[] {
  const merge: Entry = {
    label: grid.mergeLoses() ? 'Merge cells, keep the first value' : 'Merge cells',
    off: readOnly,
    act: () => {
      grid.merge();
      say('Merged. Undo splits them again.');
    },
  };
  const unmerge: Entry = {
    label: 'Unmerge cells',
    off: readOnly,
    act: () => {
      grid.unmerge();
      say('Split into single cells.');
    },
  };
  return [...(grid.canMerge ? [merge] : []), ...(grid.hasMerged ? [unmerge] : [])];
}

type Selected = (axis: Axis) => string;

function hiding(axes: Axis[], selected: Selected, { grid, readOnly }: Opened): Entry[] {
  return [
    ...axes.map((axis) => ({
      label: `Hide ${selected(axis)}`,
      icon: EyeOff,
      off: readOnly || !grid.canRemoveLines(axis),
      act: () => grid.hideLines(axis),
    })),
    ...axes
      .filter((axis) => grid.hasHidden(axis))
      .map((axis) => ({
        label: `Show hidden ${NOUN[axis]}s`,
        icon: Eye,
        off: readOnly,
        act: () => grid.hideLines(axis, false),
      })),
  ];
}

/** What stays in sight while the rest scrolls, by the cells that are selected. */
function freezing({ grid, readOnly, say, onProblem }: Opened): Entry[] {
  const { rows, cols } = grid.sheet.frozen();
  const whole = grid.wholeLines;
  const { active, ranges } = grid.state.selection;
  const to = (label: string, r: number, c: number, words: string[] = []): Entry => ({
    label,
    icon: PanelTop,
    words: ['freeze panes', 'pin', ...words],
    off: readOnly || (r === rows && c === cols),
    act: () => {
      // Fewer than now is always better than what there is.
      if ((r > rows || c > cols) && !grid.canFreeze(r, c))
        return onProblem('That would fill the window, with no room left to scroll. Freeze fewer rows or columns.'); // prettier-ignore
      grid.freeze(r, c);
      say(r || c ? 'Frozen. Those cells stay in sight.' : 'All of the sheet scrolls now.');
    },
  });
  const last = (side: 'bottom' | 'right') => Math.max(...ranges.map((range) => range[side]));
  const above = [
    ...(active.row > 1 ? [`above row ${active.row}`] : []),
    ...(active.col > 1 ? [`left of column ${colName(active.col)}`] : []),
  ].join(' and ');
  return [
    ...(whole === 'row'
      ? [to(`Freeze rows up to row ${last('bottom')}`, last('bottom'), cols)]
      : []),
    ...(whole === 'col'
      ? [to(`Freeze columns up to column ${colName(last('right'))}`, rows, last('right'))]
      : []),
    ...(whole
      ? []
      : [
          to('Freeze the first row', 1, 0),
          to('Freeze the first column', 0, 1),
          ...(above ? [to(`Freeze what is ${above}`, active.row - 1, active.col - 1)] : []),
        ]),
    ...(rows || cols ? [to('Unfreeze', 0, 0)] : []),
  ];
}

function grouping(axes: Axis[], selected: Selected, { grid, readOnly, say }: Opened): Entry[] {
  // Without whole lines, the keys are for rows.
  const keys = (axis: Axis, to: string) =>
    grid.wholeLines || axis === 'row' ? `Alt-Shift-${to}` : undefined;
  return [
    ...axes.map((axis) => ({
      label: `Group ${selected(axis)}`,
      icon: Group,
      keys: keys(axis, 'ArrowRight'),
      off: readOnly || !grid.canGroup(axis, 1),
      act: () => {
        const n = selected(axis);
        grid.group(axis, 1);
        say(`Grouped ${n}.`);
      },
    })),
    ...axes
      .filter((axis) => grid.canGroup(axis, -1))
      .map((axis) => ({
        label: `Ungroup ${selected(axis)}`,
        icon: Ungroup,
        keys: keys(axis, 'ArrowLeft'),
        off: readOnly,
        act: () => {
          const n = selected(axis);
          grid.group(axis, -1);
          say(`Ungrouped ${n}.`);
        },
      })),
    ...axes.flatMap((axis) =>
      [false, true].flatMap((closed): Entry[] => {
        const group = grid.groupHere(axis, closed);
        if (!group) return [];
        const { from, to } = group;
        const [a, b] = axis === 'row' ? [from, to] : [colName(from), colName(to)];
        const lines = from === to ? `${NOUN[axis]} ${a}` : `${NOUN[axis]}s ${a} to ${b}`;
        return [
          {
            label: closed ? `Open the group of ${lines}` : `Close the group of ${lines}`,
            keys: closed ? 'Alt-Shift-ArrowDown' : 'Alt-Shift-ArrowUp',
            off: readOnly,
            act: () => {
              grid.fold(axis, group);
              say(closed ? `Opened ${lines}.` : `Closed ${lines}.`);
            },
          },
        ];
      }),
    ),
  ];
}

/** The same for plain cells. The rows sort where they are, and filters come with a table. */
function sortingCells(grid: GridController, readOnly: boolean, say: Opened['say']): Within[] {
  const { sheet } = grid;
  const at = listCell(grid);
  const { row, col } = at ?? grid.state.selection.active;
  const off = readOnly || !at;
  const kind = kindAt(sheet, row, col);
  const sort = (descending: boolean) => {
    const { range, headers } = listAt(grid, at!);
    const rows = { ...range, top: range.top + +headers };
    busy(height(rows), 'Sorting', () => {
      if (change(sheet, [{ type: 'sortCells', range: rows, col, descending }]))
        say(`Sorted by column ${colName(col)}, ${ORDER[kind][+descending]}.`);
    });
  };
  return [
    {
      label: 'Sort and filter',
      icon: ArrowDown,
      within: [
        [false, true].map((descending) => ({
          label: `Sort ${ORDER[kind][+descending]}`,
          words: ['order'],
          icon: descending ? ArrowDown : ArrowUp,
          off,
          act: () => sort(descending),
        })),
        [
          {
            label: 'Filter these cells as a table',
            words: ['show only', 'hide rows'],
            icon: Table,
            off,
            act: () => {
              const { range, headers } = listAt(grid, at!);
              if (!change(sheet, [{ type: 'table', range, headers }])) return;
              say('These cells are a table now. Choose which of its rows show.');
              grid.openHeader({ row: range.top, col });
            },
          },
        ],
      ],
    },
  ];
}

/** Sorting and filtering by the column of the table that the active cell is in. */
function sorting({ grid, readOnly, say }: Opened): Within[] {
  const { row, col } = listCell(grid) ?? grid.state.selection.active;
  const { sheet } = grid;
  const table = sheet.tables?.().find(({ range: r }) => {
    return row >= r.top && row <= r.bottom && col >= r.left && col <= r.right;
  });
  const top = table && { row: table.range.top, col };
  const header = top && headerAt(sheet, top);
  const values = header && sheet.column?.(header.table.id, header.column);
  if (!table) return sortingCells(grid, readOnly, say);
  if (!header || !values) return [];
  const { column } = header;
  const isData = row > table.range.top && !(table.totals && row === table.range.bottom);
  const view = sheet.cell(row, col);
  const text = view?.text ?? '';
  // The list has each value once, in the letter case of the first cell that has it.
  const typed = (view?.value ?? sheet.input(row, col)).toLowerCase();
  // A percentage is kept as its part of one.
  const kept = /^[-\d.]+%$/.test(typed) ? String(Number(`${typed.slice(0, -1)}e-2`)) : typed;
  const plain = (value: FilterValue) => String(typeof value === 'object' ? value.date : value);
  const isWords = view?.kind !== 'number' && view?.kind !== 'boolean';
  const same = values.values.filter(
    ({ value }) => (typeof value === 'string') === isWords && plain(value).toLowerCase() === kept,
  );
  // One that is typed in another way than it is kept goes by its look, where no other looks the same.
  const alike = values.values.filter((one) => one.text.toLowerCase() === text.toLowerCase());
  const own = !isData ? [] : same.length ? same : alike.length === 1 ? alike : [];
  const act = (edit: SheetEdit, done: string) => {
    if (change(sheet, [edit])) say(done);
  };
  return [
    {
      label: 'Sort and filter',
      icon: ArrowDown,
      within: [
        [false, true].map((descending) => ({
          label: `Sort ${ORDER[values.kind][+descending]}`,
          icon: descending ? ArrowDown : ArrowUp,
          off: readOnly,
          act: () =>
            busy(height(table.range), 'Sorting', () =>
              act(
                { type: 'sort', table: table.id, column, descending },
                `Sorted by ${column}, ${ORDER[values.kind][+descending]}.`,
              ),
            ),
        })),
        [
          ...(own.length
            ? [
                {
                  label: 'Show only rows with this value',
                  off: readOnly,
                  act: () =>
                    act(
                      {
                        type: 'filter',
                        table: table.id,
                        column,
                        filter: { op: 'equal', value: own.map(({ value }) => value) },
                      },
                      `Only rows with ${text || 'an empty cell'} in ${column} show.`,
                    ),
                },
              ]
            : []),
          {
            label: `Choose what shows in ${column}`,
            keys: row === table.range.top ? 'Alt-ArrowDown' : undefined,
            off: readOnly,
            act: () => grid.openHeader(top!),
          },
          {
            label: `Clear the filter of ${column}`,
            off: readOnly || !header.filtered,
            act: () =>
              act({ type: 'filter', table: table.id, column }, `The filter of ${column} is gone.`),
          },
        ],
      ],
    },
  ];
}
