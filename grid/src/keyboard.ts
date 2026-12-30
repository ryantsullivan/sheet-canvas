import type { Direction, GridController } from './controller';
import type { Edit } from './controller';
import type { Mark } from './words';

/** The parts of a keyboard event the grid reads. */
export interface Key {
  key: string;
  code?: string;
  shiftKey: boolean;
  altKey: boolean;
  /** Ctrl, or Command on a Mac. */
  mod: boolean;
}

/** How far Page Up and Page Down go: the rows and columns in view. */
export interface Page {
  rows: number;
  cols: number;
}

const ARROWS: Record<string, Direction> = {
  ArrowUp: 'up',
  ArrowDown: 'down',
  ArrowLeft: 'left',
  ArrowRight: 'right',
};

const today = (): string => {
  const d = new Date();
  const two = (n: number) => String(n).padStart(2, '0');
  return `${d.getFullYear()}-${two(d.getMonth() + 1)}-${two(d.getDate())}`;
};

/** Does what Excel does for a key. Returns false for a key that is the browser's or the text field's. */
export function pressKey(grid: GridController, k: Key, page: Page): boolean {
  const { edit } = grid.state;
  if (!edit) {
    const leave = grid.leaving && k.key === 'Tab';
    // Shift may be pressed on its own on the way to Shift+Tab.
    // An Escape that puts away the copied outline has done its work.
    if (k.key !== 'Shift')
      grid.leaving = k.key === 'Escape' && !grid.state.copied && !grid.state.painting;
    if (leave) return false;
  }
  return edit ? whileEditing(grid, edit, k) : onCells(grid, k, page);
}

/** While functions and names are offered, a few keys are theirs. */
function onSuggestions(grid: GridController, edit: Edit, k: Key): boolean {
  if (!edit.suggestions || k.shiftKey || k.altKey || k.mod) return false;
  const { index, picked, items } = edit.suggestions;
  if (items[0]?.kind === 'choice') return onChoices(grid, edit, k);
  switch (k.key) {
    case 'ArrowUp':
    case 'ArrowDown':
      grid.moveSuggestion(k.key === 'ArrowUp' ? -1 : 1);
      return true;
    case 'Tab':
      if (index < 0) return false;
      grid.takeSuggestion();
      return true;
    case 'Enter':
      // As in Excel, Enter takes the formula as typed, unless the arrows chose something.
      if (!picked) return false;
      grid.takeSuggestion();
      return true;
    case 'Escape':
      grid.closeSuggestions();
      return true;
    default:
      return false;
  }
}

/** While the choices of the cell show, Enter and Tab take one, and Escape leaves the cell as it was. */
function onChoices(grid: GridController, edit: Edit, k: Key): boolean {
  switch (k.key) {
    case 'ArrowUp':
    case 'ArrowDown':
      grid.moveSuggestion(k.key === 'ArrowUp' ? -1 : 1);
      return true;
    case 'Enter':
    case 'Tab': {
      if (edit.suggestions!.index < 0) return false;
      grid.takeSuggestion();
      // Enter in a list that was opened stays on the cell, as in Excel.
      if (!grid.state.edit && (k.key === 'Tab' || edit.original === null))
        grid.advance(k.key === 'Tab' ? 'right' : 'down');
      return true;
    }
    case 'Escape':
      grid.cancelEdit();
      return true;
    default:
      return false;
  }
}

function whileEditing(grid: GridController, edit: Edit, k: Key): boolean {
  if (onSuggestions(grid, edit, k) || opensList(grid, k)) return true;
  const arrow = ARROWS[k.key];
  if (arrow) {
    if (edit.mode === 'edit' && !edit.point) return false;
    if (grid.canPoint) {
      grid.movePoint(arrow, { extend: k.shiftKey, far: k.mod });
      return true;
    }
    if (edit.mode === 'edit' || k.shiftKey || k.mod || k.altKey) return false;
    if (grid.commit()) grid.move(arrow);
    return true;
  }
  switch (k.key) {
    case 'Escape':
      grid.cancelEdit();
      return true;
    case 'Enter':
      if (k.altKey) grid.insert('\n');
      else if (k.mod) grid.commit({ all: true });
      else if (grid.commit()) grid.advance(k.shiftKey ? 'up' : 'down');
      return true;
    case 'Tab':
      if (grid.commit()) grid.advance(k.shiftKey ? 'left' : 'right');
      return true;
    case 'F2':
      grid.setMode(edit.mode === 'edit' ? 'enter' : 'edit');
      return true;
    case 'F4':
      grid.cycleAbsolute();
      return true;
    default: {
      const mark = k.mod && !k.altKey && !k.shiftKey && MARK_KEYS[k.key.toLowerCase()];
      // In a formula or a number there are no words to dress, and the browser has its own use for these.
      if (mark && grid.wordsLook) grid.toggle(mark);
      return !!mark;
    }
  }
}

/** Right and left put lines in a group and take them out, as in Excel. Up closes a group and down opens it. */
function onOutline(grid: GridController, arrow: Direction): boolean {
  if (arrow === 'right' || arrow === 'left') grid.group(null, arrow === 'right' ? 1 : -1);
  else grid.foldHere(arrow === 'up');
  return true;
}

const opensList = (grid: GridController, k: Key): boolean =>
  k.key === 'ArrowDown' && k.altKey && !k.shiftKey && !k.mod && grid.openList();

function onCells(grid: GridController, k: Key, page: Page): boolean {
  if (opensList(grid, k)) return true;
  const extend = k.shiftKey;
  const arrow = ARROWS[k.key];
  if (arrow) {
    if (k.altKey) return k.shiftKey && !k.mod && onOutline(grid, arrow);
    grid.move(arrow, { extend, far: k.mod });
    return true;
  }
  if (k.mod && !k.altKey) return withMod(grid, k);
  if (k.altKey && k.key !== 'PageUp' && k.key !== 'PageDown') {
    if (k.key !== '=' && k.code !== 'Equal') return false;
    grid.startSum();
    return true;
  }
  switch (k.key) {
    case 'Enter':
      if (grid.state.painting) return (grid.paint(), true);
      grid.advance(extend ? 'up' : 'down');
      return true;
    case 'Tab':
      grid.advance(extend ? 'left' : 'right');
      return true;
    case 'Home':
      grid.goTo('row-start', extend);
      return true;
    case 'PageDown':
    case 'PageUp': {
      const back = k.key === 'PageUp';
      if (k.altKey) grid.move(back ? 'left' : 'right', { extend, by: page.cols });
      else grid.move(back ? 'up' : 'down', { extend, by: page.rows });
      return true;
    }
    case 'F2':
      grid.startEdit();
      return true;
    case 'Delete':
      grid.clear();
      return true;
    case 'Backspace':
      grid.startEdit({ text: '' });
      return true;
    case 'Escape':
      if (grid.state.painting) return (grid.stopPainting(), true);
      if (!grid.state.copied) return false;
      grid.dropCopied();
      return true;
    case ' ':
      if (!extend) return grid.tick();
      grid.widen('row');
      return true;
    default:
      return false;
  }
}

/** Excel's keys for how text looks, with Ctrl. */
const MARK_KEYS: Record<string, Mark> = {
  b: 'bold',
  '2': 'bold',
  i: 'italic',
  '3': 'italic',
  u: 'underline',
  '4': 'underline',
  '5': 'strike',
};

/** Excel's keys for number formats, with Ctrl and Shift, by where they are on the keyboard. */
const FORMAT_KEYS: Record<string, string> = {
  Backquote: 'general',
  Digit1: 'decimal2',
  Digit3: 'date',
  Digit4: 'currency2',
  Digit5: 'percent0',
};

function withMod(grid: GridController, k: Key): boolean {
  switch (k.key) {
    case 'Home':
      grid.goTo('start', k.shiftKey);
      return true;
    case 'End':
      grid.goTo('end', k.shiftKey);
      return true;
    case ' ':
      grid.widen('col');
      return true;
    case 'Backspace':
      grid.select(grid.state.selection);
      return true;
  }
  const lines = grid.wholeLines;
  // For other cells these stay the browser's own, which zoom the page.
  if (lines && (k.key === '+' || (k.key === '=' && k.shiftKey))) {
    grid.insertLines(lines);
    return true;
  }
  if (lines && k.key === '-') {
    grid.removeLines(lines);
    return true;
  }
  if (k.shiftKey && k.code === 'Digit7') return (grid.border('outside'), true);
  if (k.shiftKey && k.code === 'Minus') return (grid.border('none'), true);
  const format = k.shiftKey && FORMAT_KEYS[k.code ?? ''];
  if (format) return (grid.dress({ format }), true);
  const letter = k.key.toLowerCase();
  const mark = MARK_KEYS[letter];
  // Ctrl+Shift with a letter is the browser's own, such as its developer tools.
  if (mark) return (!k.shiftKey || letter === '5') && (grid.toggle(mark), true);
  switch (letter) {
    case 'a':
      grid.selectAll();
      return true;
    case 'd':
      grid.fillFrom('down');
      return true;
    case 'r':
      // With Shift it stays the browser's own reload.
      if (k.shiftKey) return false;
      grid.fillFrom('right');
      return true;
    case 'z':
      if (k.shiftKey) grid.redo();
      else grid.undo();
      return true;
    case 'y':
      grid.redo();
      return true;
    case ';':
      grid.startEdit({ text: today() });
      return true;
    default:
      return false;
  }
}
