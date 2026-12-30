import { useEffect, useRef, useState, type KeyboardEvent, type PointerEvent } from 'react';
import { DropdownMenu } from 'radix-ui';
import {
  CommandItems,
  ContextMenu,
  IconButton,
  Menu,
  MenuLabel,
  MenuRadioGroup,
  MenuRadioItem,
  THE_AI,
} from '@canvas/design';
import {
  Eye,
  EyeOff,
  CopyPlus,
  ICON_SIZE,
  List,
  MoreHorizontal,
  PencilLine,
  Plus,
  Trash2,
} from '@canvas/design/icons';
import { givesBack, menuOf, type Entry } from './menuItems';
import { nameProblem } from './sheets';
import type { SheetInfo, SheetsEdit } from './workbook';

export interface TabsProps {
  sheets: readonly SheetInfo[];
  open: string;
  /** The sheet Claude is working on, which gets a dot. */
  claude?: string | undefined;
  readOnly: boolean;
  /** The id of the element the tabs show. */
  controls: string;
  /** `byPointer` when the person clicked, and expects to type into the sheet next. */
  onOpen: (id: string, byPointer: boolean) => void;
  /** False when the edit cannot be made now. */
  onEdit: (edit: SheetsEdit) => boolean;
  /** Adds a sheet after the open one, and goes there. */
  onAdd: () => void;
  onDuplicate: (id: string) => void;
  /** Goes up when the open sheet should get another name, as the command menu asks. */
  rename: number;
  /** Tells screen readers what happened. */
  say: (words: string) => void;
}

/** How far the pointer goes before a press on a tab is a drag, and how near the edge the tabs scroll. */
const SLOP = 5;
const EDGE = 24;
/** More sheets than this get a list, since not all of their tabs are in sight. */
const FEW = 5;

/** The workbook's sheets along the bottom, as in Excel. */
export function Tabs(props: TabsProps) {
  const {
    sheets,
    open,
    claude,
    readOnly,
    controls,
    onOpen,
    onEdit,
    onAdd,
    onDuplicate,
    rename,
    say,
  } = props;
  const [renaming, setRenaming] = useState<string | null>(null);
  /** The sheet that the menu of a right click is about. */
  const [about, setAbout] = useState<string | null>(null);
  const list = useRef<HTMLDivElement>(null);
  const shown = sheets.filter((s) => !s.hidden);
  const hidden = sheets.filter((s) => s.hidden);
  const at = shown.findIndex((s) => s.id === open);
  const here = shown[at];
  // The sheet can go away, or be hidden, while its name is typed.
  if (renaming && !shown.some((s) => s.id === renaming)) setRenaming(null);

  useEffect(() => {
    if (rename) setRenaming(open);
  }, [rename]); // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => {
    list.current?.querySelector('[aria-selected="true"]')?.scrollIntoView({ inline: 'nearest', block: 'nearest' }); // prettier-ignore
  }, [open, sheets]);

  const focusTab = () =>
    list.current?.querySelector<HTMLElement>('[aria-selected="true"]')?.focus();

  const onKeyDown = (e: KeyboardEvent) => {
    if (e.key === 'Escape' && drag) {
      press.current = null;
      setDrag(null);
      return e.preventDefault();
    }
    if (e.altKey || e.ctrlKey || e.metaKey) return;
    const to = {
      ArrowLeft: shown[(at - 1 + shown.length) % shown.length],
      ArrowRight: shown[(at + 1) % shown.length],
      Home: shown[0],
      End: shown.at(-1),
    }[e.key];
    if (to) {
      onOpen(to.id, false);
      requestAnimationFrame(focusTab);
    } else if (e.key === 'F2' && !readOnly) setRenaming(open);
    else return;
    e.preventDefault();
  };

  /** Past the shown sheet on that side, however many hidden ones lie between. */
  const move = (id: string, by: 1 | -1) => {
    const at = shown.findIndex((s) => s.id === id);
    if (onEdit({ type: 'move', id, to: sheets.indexOf(shown[at + by]!) }))
      say(`${shown[at]!.name} is now sheet ${at + by + 1} of ${shown.length}.`);
  };

  /** The tab that is dragged, and the place among the shown ones that it would be dropped before. */
  const [drag, setDrag] = useState<{ id: string; before: number } | null>(null);
  const press = useRef<{ id: string; x: number } | null>(null);
  /** A drag ends with a click on its tab, which asks for nothing. */
  const dragged = useRef(false);
  const drop = () => {
    press.current = null;
    if (!drag) return;
    setDrag(null);
    const from = shown.findIndex((s) => s.id === drag.id);
    const to = drag.before > from ? drag.before - 1 : drag.before;
    if (from < 0 || to === from || !shown[to]) return;
    if (onEdit({ type: 'move', id: drag.id, to: sheets.indexOf(shown[to]) }))
      say(`${shown[from]!.name} is now sheet ${to + 1} of ${shown.length}.`);
  };
  const dragging = (id: string) => ({
    onPointerDown: (e: PointerEvent) => {
      dragged.current = false;
      // A finger scrolls the tabs, and has the menu to move them.
      if (e.button || readOnly || e.pointerType === 'touch') return;
      press.current = { id, x: e.clientX };
    },
    onPointerMove: (e: PointerEvent) => {
      // The button went up where no tab could hear of it.
      if (!e.buttons) press.current = null;
      const { current: from } = press;
      const { current: all } = list;
      if (!from || !all || (!drag && Math.abs(e.clientX - from.x) < SLOP)) return;
      if (!drag) {
        e.currentTarget.setPointerCapture(e.pointerId);
        dragged.current = true;
      }
      const { left, right } = all.getBoundingClientRect();
      if (e.clientX > right - EDGE) all.scrollBy(EDGE / 2, 0);
      else if (e.clientX < left + EDGE) all.scrollBy(-EDGE / 2, 0);
      const middles = [...all.querySelectorAll('[role="tab"]')].map((tab) => {
        const box = tab.getBoundingClientRect();
        return box.left + box.width / 2;
      });
      const after = middles.findIndex((middle) => e.clientX < middle);
      const before = after < 0 ? middles.length : after;
      if (drag?.before !== before) setDrag({ id: from.id, before });
    },
    onPointerUp: drop,
    onPointerCancel: () => {
      press.current = null;
      setDrag(null);
    },
  });

  const entries = (id: string): Entry[][] => {
    const at = shown.findIndex((s) => s.id === id);
    const name = shown[at]?.name;
    return [
      [
        {
          label: 'Rename',
          icon: PencilLine,
          keys: 'F2',
          off: readOnly,
          act: () => setRenaming(id),
        },
        { label: 'Duplicate', icon: CopyPlus, off: readOnly, act: () => onDuplicate(id) },
        { label: 'Move left', off: readOnly || at <= 0, act: () => move(id, -1) },
        { label: 'Move right', off: readOnly || at >= shown.length - 1, act: () => move(id, 1) },
        {
          label: 'Hide',
          icon: EyeOff,
          off: readOnly || shown.length < 2,
          act: () => {
            if (onEdit({ type: 'hide', id, hidden: true })) say(`${name} is hidden.`);
          },
        },
      ],
      hidden.map((sheet) => ({
        label: `Show ${sheet.name}`,
        icon: Eye,
        off: readOnly,
        act: () => {
          if (onEdit({ type: 'hide', id: sheet.id, hidden: false })) onOpen(sheet.id, false);
        },
      })),
      [
        {
          label: 'Delete',
          icon: Trash2,
          off: readOnly || shown.length < 2,
          act: () => {
            if (onEdit({ type: 'remove', id })) say(`${name} is deleted. Undo brings it back.`);
          },
        },
      ],
    ];
  };

  return (
    <div className="sc-tabs">
      {shown.length > FEW && (
        <Menu
          align="start"
          label="All sheets"
          trigger={
            <IconButton size="sm" label="All sheets">
              <List size={ICON_SIZE.lg} aria-hidden="true" />
            </IconButton>
          }
        >
          <MenuLabel>All sheets</MenuLabel>
          <MenuRadioGroup value={open} onValueChange={(id) => setTimeout(() => onOpen(id, true))}>
            {shown.map((sheet) => (
              <MenuRadioItem key={sheet.id} value={sheet.id}>
                {sheet.name}
              </MenuRadioItem>
            ))}
          </MenuRadioGroup>
        </Menu>
      )}
      <ContextMenu
        label="Sheet options"
        groups={menuOf([
          [{ label: 'Add a sheet', icon: Plus, off: readOnly, act: onAdd }],
          ...entries(shown.some((s) => s.id === about) ? about! : open),
        ])}
        onOpen={({ target }) => {
          const on = target.closest('[role="tab"]');
          setAbout(shown.find((s) => on?.id === `sc-tab-${s.id}`)?.id ?? open);
        }}
        // A name that is typed has the browser's own menu.
        disabled={renaming !== null}
        onClosed={givesBack(focusTab)}
      >
        <div
          ref={list}
          // A list of tabs may hold nothing but tabs, so it is a plain group while a name is typed in it.
          role={renaming ? 'group' : 'tablist'}
          aria-label="Sheets"
          className="sc-tablist"
          onKeyDown={onKeyDown}
          // A wheel that only turns up and down moves them too.
          onWheel={({ deltaX, deltaY, deltaMode, currentTarget }) => {
            if (!deltaX) currentTarget.scrollLeft += deltaY * (deltaMode ? 16 : 1);
          }}
        >
          {shown.map((sheet, i) =>
            sheet.id === renaming ? (
              <Rename
                id={`sc-tab-${sheet.id}`}
                key={sheet.id}
                name={sheet.name}
                others={sheets.filter((s) => s !== sheet).map((s) => s.name)}
                readOnly={readOnly}
                onDone={(name, byKey) => {
                  setRenaming(null);
                  if (name !== null && name !== sheet.name) {
                    if (onEdit({ type: 'rename', id: sheet.id, name })) say(`Renamed to ${name}.`);
                  }
                  // After a click elsewhere, the focus belongs there.
                  if (byKey) requestAnimationFrame(focusTab);
                }}
              />
            ) : (
              <button
                key={sheet.id}
                type="button"
                role={renaming ? undefined : 'tab'}
                id={`sc-tab-${sheet.id}`}
                className="sc-tab"
                {...(renaming ? {} : { 'aria-selected': sheet.id === open })}
                aria-controls={renaming ? undefined : controls}
                tabIndex={sheet.id === open ? 0 : -1}
                {...dragging(sheet.id)}
                {...(drag?.id === sheet.id && { 'data-dragged': '' })}
                {...(drag?.before === i && { 'data-drop': 'before' })}
                {...(drag?.before === shown.length &&
                  i === shown.length - 1 && { 'data-drop': 'after' })}
                onClick={(e) => (dragged.current && e.detail > 0) || onOpen(sheet.id, e.detail > 0)}
                // As in Excel, the menu is about the sheet that it opens.
                onContextMenu={() => sheet.id !== open && onOpen(sheet.id, false)}
                onDoubleClick={() => !readOnly && setRenaming(sheet.id)}
              >
                {sheet.name}
                {sheet.id === claude && (
                  <span className="sc-tab-claude">
                    <span className="dc-sr-only">, {THE_AI} is working here</span>
                  </span>
                )}
              </button>
            ),
          )}
        </div>
      </ContextMenu>
      <IconButton size="sm" label="Add a sheet" disabled={readOnly} onClick={onAdd}>
        <Plus size={ICON_SIZE.lg} aria-hidden="true" />
      </IconButton>
      <Menu
        align="start"
        label="Sheet options"
        trigger={
          <IconButton size="sm" label="Sheet options">
            <MoreHorizontal size={ICON_SIZE.lg} aria-hidden="true" />
          </IconButton>
        }
      >
        <MenuLabel>{here?.name}</MenuLabel>
        {/* The field takes the focus once the menu has given it back. */}
        <CommandItems
          menu={DropdownMenu}
          groups={menuOf(entries(open))}
          onChoose={({ run }) => setTimeout(run)}
        />
      </Menu>
    </div>
  );
}

function Rename({
  id,
  name,
  others,
  readOnly,
  onDone,
}: {
  id: string;
  name: string;
  others: readonly string[];
  /** While edits are refused, the field stays open with what was typed. */
  readOnly: boolean;
  /** Null leaves the name as it was. `byKey` when Enter or Escape ended it. */
  onDone: (name: string | null, byKey: boolean) => void;
}) {
  const [draft, setDraft] = useState(name);
  const field = useRef<HTMLInputElement>(null);
  const done = useRef(false);
  const problem = draft === name ? null : nameProblem(draft, others);
  useEffect(() => {
    field.current?.focus();
    field.current?.select();
  }, []);
  const finish = (to: string | null, byKey: boolean) => {
    if (done.current || (readOnly && to !== null && to !== name)) return;
    done.current = true;
    onDone(to, byKey);
  };
  const leave = () => finish(problem ? null : draft, false);
  useEffect(() => {
    // The person went elsewhere while edits were refused: take the name now that they are not.
    if (!readOnly && document.activeElement !== field.current) leave();
  }, [readOnly]); // eslint-disable-line react-hooks/exhaustive-deps
  return (
    <div id={id} className="sc-rename">
      <input
        ref={field}
        className="sc-rename-field"
        aria-label={`New name for ${name}`}
        aria-invalid={problem ? true : undefined}
        aria-describedby={problem ? 'sc-rename-problem' : undefined}
        value={draft}
        size={Math.max(6, draft.length)}
        spellCheck={false}
        autoComplete="off"
        onChange={(e) => setDraft(e.currentTarget.value)}
        onBlur={leave}
        onKeyDown={(e) => {
          e.stopPropagation();
          if (e.nativeEvent.isComposing) return;
          if (e.key === 'Enter' && !problem) finish(draft, true);
          else if (e.key === 'Escape') finish(null, true);
        }}
      />
      <span id="sc-rename-problem" role="status" className="sc-rename-problem">
        {problem}
      </span>
    </div>
  );
}
