// What the menu of a right click offers on each part of a dashboard.
import { ArrowDown, ArrowUp, Copy, Info, Lightbulb, RotateCcw, Table } from '@canvas/design/icons';
import { cleared, narrows } from './Filters';
import type { Board, ControlView, Explained, FilterValue, Order } from './model';
import type { Choice, Choices, Found } from './PointMenu';
import { askChoices, nameOf, tileChoices, type TileActs } from './Tile';

/** The part of a dashboard that a menu opened on, as it was then. */
export interface Part {
  tile?: string;
  /** The filter by its cell, and the option that this is of it. */
  pick?: { filter: string; option: string };
  /** The column of a table whose heading this is. */
  column?: string;
  text?: { label: string; name: string; is: string };
  filter?: string;
  control?: string;
  takeaway?: boolean;
}

export interface BoardActs extends TileActs {
  readOnly: boolean;
  /** The charts that show their values. */
  tables: readonly string[];
  /** What picking an option of a filter does, as the rest of a sentence. */
  pickWords: (filter: string, option: string) => string | null;
  onFilter: (filter: string, option: string) => void;
  onSort: (tile: string, order: Order) => void;
  choose: (values: { filter: string; value: FilterValue }[]) => void;
  onCopy: (text: string, name: string) => void;
  onCells?: () => void;
  /** Starts a comment on the dashboard, or a question to Claude. */
  onAsk?: (toClaude: boolean) => void;
  explain?: (what: Explained) => void;
}

const VALUE = { label: 'Copy the value', name: 'The value' };
const VALUES = { label: 'Copy these values', name: 'What the chart shows here' };

/** The words under a menu that are worth copying from a chart, or from its values. */
export function textAt(on: Element): Part['text'] {
  const said = on.closest<HTMLElement>('[data-spot]')?.dataset.said;
  if (said) return { ...VALUES, is: said };
  const value = on.closest('td, th[scope="row"]')?.textContent;
  return value ? { ...VALUE, is: value } : undefined;
}

export function partAt(board: Board | null, on: Element): Part {
  const closest = (of: string) => on.closest<HTMLElement>(of);
  const id = closest('[data-tile]')?.dataset.tile;
  const tile = board?.tiles.find((tile) => tile.id === id);
  if (!tile || tile.type === 'unknown') {
    const text = board?.takeaway?.text;
    if (text && closest('.sd-takeaway'))
      return { takeaway: true, text: { label: 'Copy the text', name: 'The text', is: text } };
    const control = closest('[data-control]')?.dataset.control;
    if (control) return { control };
    const filter = closest('[data-filter]')?.dataset.filter;
    return filter ? { filter } : {};
  }
  const part = (more: Omit<Part, 'tile'>): Part => ({ tile: tile.id, ...more });
  const pick = (filter: string | null | undefined, option: string | null | undefined) =>
    filter && option ? { pick: { filter, option } } : {};
  const text = textAt(on);
  switch (tile.type) {
    case 'kpi':
      if (!tile.value) return part({});
      return part({ text: { label: 'Copy the number', name: 'The number', is: tile.value } });
    case 'note':
      if (!tile.text.text) return part({});
      return part({ text: { label: 'Copy the text', name: 'The text', is: tile.text.text } });
    case 'chart': {
      const spot = closest('[data-spot]')?.dataset.spot;
      return part({ text, ...(spot && pick(tile.filter, tile.picks?.[Number(spot)])) });
    }
    case 'table': {
      const cell = on.closest<HTMLTableCellElement>('td, th');
      const column = cell && tile.columns[cell.cellIndex];
      if (!column) return part({});
      if (cell.scope === 'col') return part({ column: column.name });
      const row = (cell.parentElement as HTMLTableRowElement).sectionRowIndex;
      return part({ text, ...pick(column.filter, column.picks?.[row]) });
    }
  }
}

export const copyChoice = (
  text: Part['text'],
  onCopy: (text: string, name: string) => void,
): Choice | undefined =>
  text && {
    label: text.label,
    icon: <Copy size={16} />,
    act: () => onCopy(text.is, text.name),
  };

/** The start of a control, in words. */
const wordsFor = ({ control, start }: ControlView) =>
  control === 'toggle' ? (start === 'TRUE' ? 'on' : 'off') : start;

export function choicesFor(board: Board | null, part: Part, acts: BoardActs): Found {
  const { readOnly, onCopy, onShowCells, explain } = acts;
  const copy = copyChoice(part.text, onCopy);
  const cellOf = (cell: string | null | undefined) =>
    !!cell &&
    onShowCells && {
      label: 'Show its cell',
      icon: <Info size={16} />,
      act: () => onShowCells(cell),
    };
  const tile = board?.tiles.find((tile) => tile.id === part.tile);
  if (tile) {
    const { pick, column } = part;
    const words = pick && !readOnly && acts.pickWords(pick.filter, pick.option);
    const sorts = (column ? [false, true] : []).map((descending) => ({
      label: `Sort by ${column}, ${descending ? 'descending' : 'ascending'}`,
      icon: descending ? <ArrowDown size={16} /> : <ArrowUp size={16} />,
      act: () => acts.onSort(tile.id, { column: column!, descending }),
    }));
    const filter = !!words && {
      label: words.charAt(0).toUpperCase() + words.slice(1),
      act: () => acts.onFilter(pick!.filter, pick!.option),
    };
    return {
      label: nameOf(tile),
      choices: [
        [filter, copy, ...sorts],
        ...tileChoices(tile, acts.tables.includes(tile.id), acts),
      ],
    };
  }
  const control = board?.controls.find((control) => control.cell === part.control);
  if (control)
    return {
      label: control.label,
      choices: [
        [
          !readOnly &&
            control.changed && {
              label: `Put back to ${wordsFor(control)}`,
              icon: <RotateCcw size={16} />,
              act: () => acts.choose([{ filter: control.cell, value: null }]),
            },
          cellOf(control.cell),
        ],
      ],
    };
  const filter = board?.filters.find((filter) => filter.cell === part.filter);
  const cell = part.takeaway ? board?.takeaway?.cell : null;
  const open = readOnly ? [] : (board?.filters.filter(narrows) ?? []);
  const own: Choices[number] = filter
    ? [
        open.includes(filter) && {
          label: `Clear ${filter.label}`,
          act: () => acts.choose([{ filter: filter.cell, value: cleared(filter) }]),
        },
        cellOf(filter.cell),
      ]
    : [
        copy,
        !!cell &&
          explain && {
            label: 'Explain this',
            icon: <Lightbulb size={16} />,
            act: () => explain({ cell }),
          },
        cellOf(cell),
      ];
  // One filter alone is cleared by its own choice.
  const others = open.some((other) => other !== filter);
  return {
    label: filter?.label ?? 'Dashboard',
    choices: [
      own,
      filter ? [] : askChoices(acts.onAsk),
      [
        others && {
          label: open.length === 1 ? 'Clear filter' : 'Clear all filters',
          act: () => acts.choose(open.map((f) => ({ filter: f.cell, value: cleared(f) }))),
        },
        acts.onCells && {
          label: 'Show the cells',
          icon: <Table size={16} />,
          act: acts.onCells,
        },
        // Inside another page, it would print that one or nothing.
        window.parent === window && { label: 'Print', keys: 'Mod-P', act: () => print() },
      ],
    ],
  };
}
