import {
  Fragment,
  forwardRef,
  useRef,
  useState,
  type ButtonHTMLAttributes,
  type KeyboardEvent,
  type ReactNode,
} from 'react';
import {
  Menu,
  MenuItem,
  MenuLabel,
  MenuRadioGroup,
  MenuRadioItem,
  MenuSeparator,
  ToolbarSeparator,
  Tooltip,
  type Command,
} from '@canvas/design';
import {
  Bold,
  Check,
  ChevronDown,
  Highlighter,
  ICON_SIZE,
  Italic,
  Link,
  ListTodo,
  RemoveFormatting,
  Search,
  Sigma,
  Strikethrough,
  Table,
  TextAlignCenter,
  TextAlignEnd,
  TextAlignStart,
  Type,
} from '@canvas/design/icons';
import {
  POINTS,
  shade,
  styleOf,
  useGridState,
  useSheetVersion,
  type Borders,
  type CellStyle,
  type GridController,
  type SheetLook,
  type StyleRole,
} from '@sheet-canvas/grid';
import { Ask } from './Ask';
import { ColorPicker } from './ColorPicker';
import { FILLS, INKS, MORE } from './colors';
import { FORMATS, MORE_FORMATS, offered, withDecimals } from './formats';
import { commandsOf, type Entry } from './menuItems';

const ROLES: Record<StyleRole, string> = {
  input: 'Input',
  calc: 'Calculation',
  output: 'Output',
  link: 'Link to another sheet',
  check: 'Check',
  label: 'Label',
  header: 'Header',
  total: 'Total',
};
/** In points, as Excel offers them. */
const SIZES = [8, 9, 10, 11, 12, 14, 16, 18, 20, 24, 28, 36];
const BORDERS: [Borders, string, keys?: string][][] = [
  [
    ['bottom', 'Bottom border'],
    ['top', 'Top border'],
    ['left', 'Left border'],
    ['right', 'Right border'],
  ],
  [
    ['all', 'All borders'],
    ['outside', 'Outside borders', 'Mod-Shift-7'],
    ['thick', 'Thick outside borders'],
    ['total', 'Top and double bottom border'],
  ],
  [['none', 'No border', 'Mod-Shift-_']],
];
const NONE = 'none';
const PAINTING =
  'Select the cells that should look the same. From the keyboard, Enter takes them. Escape stops.';

export interface FormatBarProps {
  grid: GridController;
  look: SheetLook;
  formats?: Readonly<Record<string, string>> | undefined;
  readOnly: boolean;
  /** Opens or closes the panel of conditional formats, for a sheet that has them. */
  rules?: { open: boolean; toggle: () => void } | undefined;
  /** The same for the tables of the sheet. */
  tables?: { open: boolean; toggle: () => void } | undefined;
  /** The same for what cells accept. */
  limits?: { open: boolean; toggle: () => void } | undefined;
  /** Opens the bar that finds text. */
  onFind: () => void;
  /** Asks where the selected words or the cell lead. */
  onLink?: (() => void) | undefined;
  /** Tells everyone what else came of a choice. */
  tell: (text: string) => void;
  /** After a choice from a menu: the person goes on in the sheet. */
  onDone: () => void;
}

/** How the selected cells look: what they are for, their number format, and formatting of their own. */
export function FormatBar({
  grid,
  look,
  formats,
  readOnly,
  rules,
  tables,
  limits,
  onFind,
  onLink,
  tell,
  onDone,
}: FormatBarProps) {
  const { selection, edit, merges, painting } = useGridState(grid);
  useSheetVersion(grid.sheet);
  const { row, col } = selection.active;
  const view = grid.sheet.cell(row, col);
  // While words are typed, the tools for text are about those that are selected.
  const words = grid.wordsLook;
  const style: CellStyle = words?.style ?? (view ? styleOf(view, look) : {});
  const own = view?.style;
  const { ranges } = selection;
  const one = ranges.length === 1 && merges.isOne(ranges[0]!);
  const code = view?.format ?? 'General';
  const choices = offered(formats);
  const format = view?.format ? choices.find((f) => f.code === code) : choices[0];

  /** What is typed in a dialog of its own: a number format, or a color for one of the two. */
  const [asks, setAsks] = useState<'format' | 'color' | 'fill' | null>(null);

  // One stop for Tab; the arrows go from tool to tool.
  const bar = useRef<HTMLDivElement>(null);
  const [stop, setStop] = useState('Cell style');
  const onKeyDown = (e: KeyboardEvent) => {
    if (e.altKey || e.ctrlKey || e.metaKey || !bar.current?.contains(e.target as Node)) return;
    const tools = [...bar.current.querySelectorAll<HTMLElement>('button:not(:disabled)')];
    const at = tools.indexOf(e.target as HTMLElement);
    const to = {
      ArrowLeft: tools.at(at - 1),
      ArrowRight: tools[(at + 1) % tools.length],
      Home: tools[0],
      End: tools.at(-1),
    }[e.key];
    if (at < 0 || !to) return;
    to.focus();
    e.preventDefault();
  };
  // A menu that has faded out gives the focus to its button. After a choice it belongs in the sheet.
  const returning = useRef(false);
  const tool = (name: string) => ({
    name,
    disabled: readOnly,
    tabIndex: stop === name ? 0 : -1,
    onFocus: () => {
      setStop(name);
      if (!returning.current) return;
      returning.current = false;
      onDone();
    },
  });
  const done = (act: () => void) => {
    act();
    returning.current = true;
    setTimeout(onDone);
  };
  const dress = (change: Parameters<GridController['dress']>[0]) => done(() => grid.dress(change));
  const size = style.size ?? look.font?.size ?? POINTS;
  // One that the workbook brings along is a choice too.
  const sizes = SIZES.includes(size) ? SIZES : [...SIZES, size].sort((a, b) => a - b);

  const decimals = (by: 1 | -1) => {
    const next = () => {
      const now = grid.sheet.cell(row, col);
      return withDecimals(now?.format ?? 'General', by, now?.kind === 'number' ? now.text : '');
    };
    return (
      <Tool
        {...tool(by > 0 ? 'More decimals' : 'Fewer decimals')}
        off={!edit && next() === null}
        onClick={() => {
          // What is being typed counts, so it goes into the cell first.
          if (!grid.commit({ focus: edit?.place === 'bar' })) return;
          const format = next();
          if (format) grid.dress({ format });
        }}
      >
        <span className="sc-decimals" data-digits={by > 0 ? '.00' : '.0'} />
      </Tool>
    );
  };
  const toggle = (what: 'bold' | 'italic' | 'underline' | 'strike', name: string, keys: string, icon: ReactNode) => (
    <Tool {...tool(name)} shortcut={keys} pressed={!!style[what]} onClick={() => grid.toggle(what)}>
      {icon}
    </Tool>
  ); // prettier-ignore
  // The dialog opens once the menu is gone, which would take the keyboard from it.
  const ask = (what: 'format' | 'color' | 'fill') => setTimeout(() => setAsks(what));
  const colors = (what: 'color' | 'fill', name: string, names: Record<string, string>, icon: ReactNode) => {
    const chosen = what === 'color' && words ? words.own.color : own?.[what];
    return (
    <Menu align="start" label={name} trigger={<Tool {...tool(name)}>{icon}</Tool>}>
      <MenuRadioGroup
        value={chosen ?? NONE}
        onValueChange={(to) => dress({ style: { [what]: to === NONE ? null : to } })}
      >
        <MenuRadioItem value={NONE}>
          {view?.role ? 'From the cell style' : what === 'fill' ? 'No fill' : 'Automatic'}
        </MenuRadioItem>
        <MenuLabel>Brand colors</MenuLabel>
        {Object.entries(names).map(([token, label]) => (
          <MenuRadioItem key={token} value={token}>
            <span
              className="sc-sample"
              aria-hidden="true"
              style={what === 'fill' ? { background: shade(token, look) } : { color: shade(token, look) }}
            >
              Aa
            </span>
            {label}
          </MenuRadioItem>
        ))}
        <MenuLabel>More colors</MenuLabel>
        <Swatches chosen={chosen} />
      </MenuRadioGroup>
      <MenuSeparator />
      <MenuItem onSelect={() => ask(what)}>Another color</MenuItem>
    </Menu>
    );
  }; // prettier-ignore
  const paint = (stays: boolean) => {
    grid.startPainting(stays);
    tell(PAINTING);
    onDone();
  };
  const lines = Object.values(own?.border ?? {}).find((line) => line?.color)?.color ?? grid.lines; // prettier-ignore
  const Align = { center: TextAlignCenter, right: TextAlignEnd }[style.align as string] ?? TextAlignStart; // prettier-ignore

  return (
    <div
      ref={bar}
      role="toolbar"
      aria-label="Format"
      className="sc-format"
      onKeyDown={onKeyDown}
      // A click on a tool leaves the focus, and with it the keyboard, in the sheet.
      onMouseDown={(e) => e.preventDefault()}
      onPointerDownCapture={() => (returning.current = false)}
    >
      <Menu
        align="start"
        label="Cell style"
        trigger={<Pick {...tool('Cell style')}>{view?.role ? ROLES[view.role] : 'No style'}</Pick>}
      >
        <MenuRadioGroup
          value={view?.role ?? NONE}
          onValueChange={(to) => dress({ role: to === NONE ? null : (to as StyleRole) })}
        >
          <MenuRadioItem value={NONE}>No style</MenuRadioItem>
          {Object.entries(ROLES).map(([role, label]) => (
            <MenuRadioItem key={role} value={role}>
              {label}
            </MenuRadioItem>
          ))}
        </MenuRadioGroup>
      </Menu>
      <Menu
        align="start"
        label="Number format"
        trigger={<Pick {...tool('Number format')}>{format?.label ?? 'Custom'}</Pick>}
      >
        <MenuRadioGroup
          value={format?.name ?? NONE}
          onValueChange={(to) => dress({ format: to })}
        >
          <FormatChoices grid={grid} choices={choices} />
        </MenuRadioGroup>
        <MenuSeparator />
        <MenuItem onSelect={() => ask('format')}>Custom format</MenuItem>
      </Menu>
      {decimals(-1)}
      {decimals(1)}
      <ToolbarSeparator />
      <Menu
        align="start"
        label="Text size"
        trigger={<Pick {...tool('Text size')} narrow>{String(size)}</Pick>}
      >
        <MenuRadioGroup
          value={own?.size ? String(own.size) : NONE}
          onValueChange={(to) => done(() => grid.textSize(to === NONE ? null : Number(to)))}
        >
          <MenuRadioItem value={NONE}>From the cell style</MenuRadioItem>
          {sizes.map((n) => (
            <MenuRadioItem key={n} value={String(n)}>
              {String(n)}
            </MenuRadioItem>
          ))}
        </MenuRadioGroup>
      </Menu>
      {toggle('bold', 'Bold', 'Mod-B', <Bold size={ICON_SIZE.lg} aria-hidden="true" />)}
      {toggle('italic', 'Italic', 'Mod-I', <Italic size={ICON_SIZE.lg} aria-hidden="true" />)}
      {toggle('underline', 'Underline', 'Mod-U', <UnderlineIcon />)}
      {toggle('strike', 'Strikethrough', 'Mod-5', <Strikethrough size={ICON_SIZE.lg} aria-hidden="true" />)}
      <ToolbarSeparator />
      {colors('color', 'Text color', INKS, <Type size={ICON_SIZE.lg} aria-hidden="true" />)}
      {onLink && (
        <Tool {...tool('Link')} onClick={onLink}>
          <Link size={ICON_SIZE.lg} aria-hidden="true" />
        </Tool>
      )}
      {colors('fill', 'Fill color', FILLS, <Highlighter size={ICON_SIZE.lg} aria-hidden="true" />)}
      <Menu
        align="start"
        label="Borders"
        trigger={
          <Tool {...tool('Borders')}>
            <BordersIcon />
          </Tool>
        }
      >
        {BORDERS.map((group, i) => (
          <Fragment key={i}>
            {i > 0 && <MenuSeparator />}
            {group.map(([where, label, keys]) => (
              <MenuItem
                key={where}
                icon={<EdgesIcon where={where} />}
                shortcut={keys}
                onSelect={() => done(() => grid.border(where))}
              >
                {label}
              </MenuItem>
            ))}
          </Fragment>
        ))}
        <MenuSeparator />
        <MenuRadioGroup
          value={lines ?? NONE}
          onValueChange={(to) => done(() => grid.lineColor(to === NONE ? null : to))}
        >
          <MenuLabel>Line color</MenuLabel>
          <MenuRadioItem value={NONE}>Automatic</MenuRadioItem>
          <Swatches chosen={lines ?? undefined} />
        </MenuRadioGroup>
      </Menu>
      <Menu
        align="start"
        label="Alignment"
        trigger={
          <Tool {...tool('Alignment')}>
            <Align size={ICON_SIZE.lg} aria-hidden="true" />
          </Tool>
        }
      >
        <MenuRadioGroup
          value={own?.align ?? NONE}
          onValueChange={(to) => dress({ style: { align: to === NONE ? null : (to as 'left') } })}
        >
          <MenuRadioItem value={NONE}>By content</MenuRadioItem>
          <MenuRadioItem value="left">Left</MenuRadioItem>
          <MenuRadioItem value="center">Center</MenuRadioItem>
          <MenuRadioItem value="right">Right</MenuRadioItem>
        </MenuRadioGroup>
        <MenuSeparator />
        <MenuLabel>In a high row</MenuLabel>
        <MenuRadioGroup
          value={style.vertical ?? 'bottom'}
          onValueChange={(to) => dress({ style: { vertical: to as 'top' } })}
        >
          <MenuRadioItem value="top">Top</MenuRadioItem>
          <MenuRadioItem value="middle">Middle</MenuRadioItem>
          <MenuRadioItem value="bottom">Bottom</MenuRadioItem>
        </MenuRadioGroup>
        <MenuSeparator />
        <MenuLabel>Long text</MenuLabel>
        <MenuItem
          icon={style.wrap ? <Check size={ICON_SIZE.md} aria-hidden="true" /> : <span />}
          onSelect={() => dress({ style: { wrap: !style.wrap } })}
        >
          Wrap onto more lines
        </MenuItem>
      </Menu>
      <span className="sc-split">
        <Tool
          {...tool('Merge and center')}
          off={!grid.canMerge && !grid.hasMerged}
          pressed={grid.hasMerged}
          onClick={() => {
            if (grid.hasMerged) return grid.unmerge();
            const loses = grid.mergeLoses();
            grid.merge({ centre: true });
            if (loses) tell('The merged cell keeps only the first value. Undo brings the others back.');
          }}
        >
          <MergeIcon />
        </Tool>
        <Menu
          align="start"
          label="Merge cells"
          trigger={
            <Tool {...tool('More ways to merge')} off={!grid.canMerge && !grid.hasMerged}>
              <ChevronDown size={ICON_SIZE.sm} aria-hidden="true" />
            </Tool>
          }
        >
          <MergeChoices grid={grid} onChoose={done} />
        </Menu>
      </span>
      <Tool {...tool('Sum')} shortcut="Alt-=" onClick={() => grid.startSum()}>
        <Sigma size={ICON_SIZE.lg} aria-hidden="true" />
      </Tool>
      {rules && (
        <Tool {...tool('Conditional formats')} pressed={rules.open} onClick={rules.toggle}>
          <RulesIcon />
        </Tool>
      )}
      {tables && (
        <Tool
          {...tool('Tables')}
          shortcut="Mod-Alt-T"
          pressed={tables.open}
          onClick={tables.toggle}
        >
          <Table size={ICON_SIZE.lg} aria-hidden="true" />
        </Tool>
      )}
      {limits && (
        <Tool {...tool('Data validation')} pressed={limits.open} onClick={limits.toggle}>
          <ListTodo size={ICON_SIZE.lg} aria-hidden="true" />
        </Tool>
      )}
      <Tool
        {...tool('Copy formatting')}
        shortcut={painting ? 'Escape' : undefined}
        pressed={!!painting}
        // Twice in a row, it stays for more than one place.
        onDoubleClick={() => paint(true)}
        onClick={() => (painting ? grid.stopPainting() : paint(false))}
      >
        <PaintIcon />
      </Tool>
      <Tool
        {...tool('Clear formatting')}
        // Looking through a large selection takes too long to do each time it changes.
        off={!own && !view?.words && one}
        onClick={() => grid.dress({ style: null })}
      >
        <RemoveFormatting size={ICON_SIZE.lg} aria-hidden="true" />
      </Tool>
      <ToolbarSeparator />
      <Tool {...tool('Find')} disabled={false} {...(readOnly && { tabIndex: 0 })} shortcut="Mod-F" onClick={onFind}>
        <Search size={ICON_SIZE.lg} aria-hidden="true" />
      </Tool>
      {asks === 'format' && (
        <Ask
          title="Custom number format"
          label="Format, as in Excel"
          hint="0 is a digit that always shows and # one that shows when it is needed. Text goes in quotes, as in 0.0 &quot;kg&quot;."
          value={code}
          shows={(text) => {
            const [example = ''] = grid.sheet.examples?.(selection.active, [text], true) ?? [text];
            // A format can also hide what a cell holds.
            return example || text.includes(';;') ? `Shows ${example || 'nothing'}` : null;
          }}
          problem="This is not a number format."
          onTake={(format) => grid.dress({ format })}
          onClose={() => setAsks(null)}
          onClosed={onDone}
        />
      )}
      {(asks === 'color' || asks === 'fill') && (
        <Ask
          title={asks === 'fill' ? 'Another fill color' : 'Another text color'}
          label="Color, as #RRGGBB"
          hint={asks === 'fill' ? 'It stays the same in the light and the dark theme.' : 'The dark theme shows it lighter where it would be hard to read.'}
          value={/^#/.test(own?.[asks] ?? '') ? own![asks]! : '#2456a6'}
          shows={(text) => {
            const color = hexOf(text);
            return color && <span className="sc-swatch" role="img" aria-label={color} style={{ background: color }} />;
          }}
          choose={(text, onChange) => <ColorPicker color={hexOf(text) ?? '#2456a6'} onChange={onChange} />}
          problem="Six digits from 0 to 9 and a to f, such as #2456a6."
          onTake={(text) => grid.dress({ style: { [asks]: hexOf(text) } })}
          onClose={() => setAsks(null)}
          onClosed={onDone}
        />
      )}
    </div>
  ); // prettier-ignore
}

/** `#2456a6` for `2456A6` or `#26a`. Null for what is no color. */
export function hexOf(text: string): string | null {
  const digits = /^#?([0-9a-f]{3}|[0-9a-f]{6})$/i.exec(text.trim())?.[1]?.toLowerCase();
  if (!digits) return null;
  return `#${digits.length === 3 ? [...digits].map((d) => d + d).join('') : digits}`;
}

/** The formatting that has a name, for the command menu. */
export function formatCommands(
  grid: GridController,
  formats: FormatBarProps['formats'],
  readOnly: boolean,
  tell: (text: string) => void,
): Command[] {
  const dress = (change: Parameters<GridController['dress']>[0]) => () => grid.dress(change);
  const align = (to: 'left' | 'center' | 'right') => dress({ style: { align: to } });
  const choices = offered(formats);
  const twice = choices.filter(({ label }, i) => choices.findIndex((f) => f.label === label) < i);
  const like = grid.sheet.examples?.(grid.state.selection.active, twice.map(({ code }) => code)) ?? []; // prettier-ignore
  const example = new Map(twice.map(({ name, code }, i) => [name, like[i] || code]));
  const entries: Entry[] = [
    { label: 'Bold', keys: 'Mod-B', act: () => grid.toggle('bold') },
    { label: 'Italic', keys: 'Mod-I', act: () => grid.toggle('italic') },
    { label: 'Underline', keys: 'Mod-U', act: () => grid.toggle('underline') },
    { label: 'Strikethrough', keys: 'Mod-5', act: () => grid.toggle('strike') },
    ...choices.map(({ name, label }) => ({
      id: `format ${name}`,
      // Those of a workbook can do much the same as others, and an example tells them apart.
      label: `Number format: ${label}${example.has(name) ? `, such as ${example.get(name)}` : ''}`,
      act: dress({ format: name }),
    })),
    ...Object.entries(ROLES).map(([role, label]) => ({
      label: `Cell style: ${label}`,
      act: dress({ role: role as StyleRole }),
    })),
    ...BORDERS.flat().map(([where, label, keys]) => ({
      label,
      keys,
      words: ['line', 'outline'],
      act: () => grid.border(where),
    })),
    ...(['color', 'fill'] as const).flatMap((what) =>
      Object.entries(what === 'color' ? INKS : FILLS).map(([token, name]) => ({
        label: `${what === 'color' ? 'Text' : 'Fill'} color: ${name}`,
        words: ['colour', 'background', 'highlight'],
        act: dress({ style: { [what]: token } }),
      })),
    ),
    {
      label: 'No fill color',
      words: ['colour', 'background'],
      act: dress({ style: { fill: null } }),
    },
    ...SIZES.map((size) => ({
      label: `Text size: ${size}`,
      words: ['font size', 'bigger', 'smaller'],
      act: dress({ style: { size } }),
    })),
    { label: 'Align left', act: align('left') },
    { label: 'Align center', words: ['middle'], act: align('center') },
    { label: 'Align right', act: align('right') },
    ...(['top', 'middle', 'bottom'] as const).map((vertical) => ({
      label: `Align ${vertical}`,
      words: ['vertical', 'center'],
      act: dress({ style: { vertical } }),
    })),
    { label: 'Wrap onto more lines', act: dress({ style: { wrap: true } }) },
    {
      label: 'Copy formatting to other cells',
      words: ['format painter', 'paint format', 'same look'],
      act: () => {
        grid.startPainting();
        tell(PAINTING);
      },
    },
    { label: 'Clear formatting', words: ['remove', 'reset'], act: dress({ style: null }) },
  ];
  return commandsOf(
    'Format',
    entries.map((one) => ({ ...one, off: readOnly })),
  );
}

/** The number formats, each with what the selected cell would show in it. */
function FormatChoices({ grid, choices }: { grid: GridController; choices: typeof FORMATS }) {
  const { active } = grid.state.selection;
  const examples =
    grid.sheet.examples?.(
      active,
      choices.map(({ code }) => code),
    ) ?? [];
  return choices.map(({ name, label }, i) => (
    <Fragment key={name}>
      {i === FORMATS.length && <MenuLabel>More formats</MenuLabel>}
      {i === FORMATS.length + MORE_FORMATS.length && <MenuLabel>In this workbook</MenuLabel>}
      <MenuRadioItem value={name}>
        <span className="sc-format-choice">
          {label}
          <span className="sc-example" aria-hidden="true">
            {examples[i]}
          </span>
        </span>
      </MenuRadioItem>
    </Fragment>
  ));
}

/** Colours side by side. Arrows go along a row and between the rows. */
function Swatches({ chosen }: { chosen: string | undefined }) {
  const across = MORE.length / 3;
  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    const items = [...e.currentTarget.querySelectorAll<HTMLElement>('[role="menuitemradio"]')];
    const at = items.indexOf(e.target as HTMLElement);
    const by = { ArrowLeft: -1, ArrowRight: 1, ArrowUp: -across, ArrowDown: across }[e.key];
    const to = by && items[at + by];
    // Past the first row, the menu goes on by itself.
    if (at < 0 || !by || (!to && e.key !== 'ArrowDown' && e.key !== 'ArrowRight')) return;
    e.preventDefault();
    e.stopPropagation();
    if (to) to.focus();
  };
  // Before the items hear of it: the menu would move the focus once more, a moment later.
  return (
    <div className="sc-swatches" onKeyDownCapture={onKeyDown}>
      {MORE.map(({ value, name }) => (
        <Tooltip key={value} content={name}>
          <span className="sc-swatch-choice" data-on={chosen === value || undefined}>
            <MenuRadioItem value={value}>
              <span className="sc-swatch" style={{ background: value }} />
              <span className="sc-hidden">{name}</span>
            </MenuRadioItem>
          </span>
        </Tooltip>
      ))}
    </div>
  );
}

function MergeChoices({ grid, onChoose }: { grid: GridController; onChoose: (act: () => void) => void }) {
  const off = !grid.canMerge;
  const choices = [
    ['Merge and center', { centre: true }],
    ['Merge', {}],
    ['Merge each row', { eachRow: true }],
  ] as const;
  return (
    <>
      {!off && grid.mergeLoses() && <MenuLabel>A merged cell keeps only the first value</MenuLabel>}
      {choices.map(([label, how]) => (
        <MenuItem key={label} disabled={off} onSelect={() => onChoose(() => grid.merge(how))}>
          {label}
        </MenuItem>
      ))}
      <MenuSeparator />
      <MenuItem disabled={!grid.hasMerged} onSelect={() => onChoose(() => grid.unmerge())}>
        Unmerge
      </MenuItem>
    </>
  );
} // prettier-ignore

/** Drawn like the design system's icons, which have none for these yet. */
const Icon = ({ children }: { children: ReactNode }) => (
  <svg
    width={ICON_SIZE.lg}
    height={ICON_SIZE.lg}
    viewBox="0 0 24 24"
    fill="none"
    stroke="currentColor"
    strokeWidth={2}
    strokeLinecap="round"
    strokeLinejoin="round"
    aria-hidden="true"
  >
    {children}
  </svg>
);
/** Two cells become one. */
const MergeIcon = () => (
  <Icon>
    <rect x="3" y="4" width="18" height="16" rx="2" />
    <path d="M12 4v3M12 17v3M6.5 12H10M8.5 10l2 2-2 2M17.5 12H14M15.5 10l-2 2 2 2" />
  </Icon>
);
/** A brush that is wide at its end. */
const PaintIcon = () => (
  <Icon>
    <rect x="4" y="3" width="14" height="6" rx="1.5" />
    <path d="M18 6h2.5v6H12v3M10.5 15h3v6h-3z" />
  </Icon>
);
const UnderlineIcon = () => (
  <Icon>
    <path d="M6 4v6a6 6 0 0 0 12 0V4M4 21h16" />
  </Icon>
);
/** A bar in each of the cells. */
export const RulesIcon = () => (
  <Icon>
    <rect x="3" y="4" width="18" height="16" rx="2" />
    <path d="M3 12h18M7 8h8M7 16h4" />
  </Icon>
);
/** A label on a string. */
export const TagIcon = () => (
  <Icon>
    <path d="M3 4v8l9 9 9-9-9-8zM7.5 8.5h.01" />
  </Icon>
);
/** Which edges of the cells a choice draws, on faint ones. */
const EDGES: Record<Borders, string> = {
  bottom: 'M4 20h16',
  top: 'M4 4h16',
  left: 'M4 4v16',
  right: 'M20 4v16',
  all: 'M4 4h16v16H4zM12 4v16M4 12h16',
  outside: 'M4 4h16v16H4z',
  thick: 'M4 4h16v16H4z',
  total: 'M4 4h16M4 17h16M4 21h16',
  none: '',
};
const EdgesIcon = ({ where }: { where: Borders }) => (
  <Icon>
    <path d="M4 4h16v16H4zM12 4v16M4 12h16" strokeWidth={1} opacity={0.35} />
    <path d={EDGES[where]} strokeWidth={where === 'thick' ? 4 : 2} />
  </Icon>
);
/** Rows or columns with an arrow for their size, and with their words between two lines. */
export const SizeIcon = {
  row: () => (
    <Icon>
      <path d="M4 3h16M4 21h16M12 7v10M9 9.5 12 7l3 2.5M9 14.5l3 2.5 3-2.5" />
    </Icon>
  ),
  col: () => (
    <Icon>
      <path d="M3 4v16M21 4v16M7 12h10M9.5 9 7 12l2.5 3M14.5 9l2.5 3-2.5 3" />
    </Icon>
  ),
};
export const FitIcon = {
  row: () => (
    <Icon>
      <path d="M4 5h16M4 19h16M7 12h10" />
    </Icon>
  ),
  col: () => (
    <Icon>
      <path d="M5 4v16M19 4v16M9 9h6M9 15h6" />
    </Icon>
  ),
};
const BordersIcon = () => (
  <Icon>
    <rect x="4" y="4" width="16" height="16" />
    <path d="M12 4v16M4 12h16" />
  </Icon>
);

interface ToolProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  name: string;
  shortcut?: string;
  pressed?: boolean;
  /** Nothing to do for this cell. It keeps its place among the tools, and the focus. */
  off?: boolean;
}

/** A button of the bar. Menus hand it their own props, so it passes on what it is given. */
const Tool = forwardRef<HTMLButtonElement, ToolProps>(function Tool(
  { name, shortcut, pressed, off, className, onClick, ...rest },
  ref,
) {
  return (
    <Tooltip content={name} shortcut={shortcut}>
      <button
        ref={ref}
        type="button"
        aria-label={name}
        aria-pressed={pressed}
        aria-disabled={off || undefined}
        onClick={off ? undefined : onClick}
        className={className ?? 'dc-bubble-button'}
        {...rest}
      />
    </Tooltip>
  );
});

/** A button that shows what is chosen now, and opens the other choices. */
const Pick = forwardRef<HTMLButtonElement, ToolProps & { children: string; narrow?: boolean }>(
  function Pick({ name, children, narrow, ...rest }, ref) {
    return (
      <Tool
        ref={ref}
        name={name}
        aria-label={`${name}: ${children}`}
        className="dc-bubble-button dc-bubble-button-wide sc-pick"
        data-narrow={narrow || undefined}
        {...rest}
      >
        <span>{children}</span>
        <ChevronDown size={ICON_SIZE.sm} aria-hidden="true" />
      </Tool>
    );
  },
);
