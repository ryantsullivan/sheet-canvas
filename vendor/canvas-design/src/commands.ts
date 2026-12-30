// Every action of the canvas as one list: the command menu shows it, and one key handler runs it.
import { useEffect, useRef, type ReactNode } from 'react';

export interface Command {
  id: string;
  title: string;
  /** What it is, in a few words under its name, for one that is called after a thing in the file. */
  about?: string;
  /** The heading it has in the command menu and on the shortcut sheet, such as "Edit". */
  group: string;
  /** Its picture in menus, 16px. A tick takes its place where `checked` is given. */
  icon?: ReactNode;
  /**
   * The key that runs it, in the form "Mod-Shift-Z"; Mod is Command on a Mac and Control elsewhere.
   * Empty where it has none.
   */
  keys: string;
  /** Other keys that run it too. Menus show only the first. */
  alsoKeys?: string[];
  /** For a choice that is on or off: a menu shows a tick when it is on. */
  checked?: boolean;
  /** Other words people may look for it by. */
  keywords?: string[];
  /** Works while the person is typing in a field too, or in the ones this says. */
  whileTyping?: boolean | ((field: Element) => boolean);
  enabled: boolean;
  /** Holding the key down runs it once, as for what is too much to do by accident. */
  once?: boolean;
  /** The browser's own key, which the page answers through its event, such as `copy`. */
  native?: boolean;
  /**
   * Called as it is chosen in a menu, while `run` waits until that has closed. For what cannot wait, such as
   * letters that are typed at once and belong to the text that this puts in.
   */
  chosen?: () => void;
  run: () => void;
}

/** One thing a menu offers where it is, which is in no list of commands and has no key. */
export const offer = (
  id: string,
  title: string,
  run: () => void,
  { icon, enabled = true }: { icon?: ReactNode; enabled?: boolean } = {},
): Command => ({ id, title, group: '', keys: '', icon, enabled, run });

const MAC = typeof navigator !== 'undefined' && /Mac|iPhone|iPad/.test(navigator.platform);

/** Where a key is on the keyboard, for layouts that type something else there. */
const CODES: Record<string, string> = {
  '[': 'BracketLeft',
  ']': 'BracketRight',
  '=': 'Equal',
  '/': 'Slash',
  '\\': 'Backslash',
  '.': 'Period',
  ',': 'Comma',
  ';': 'Semicolon',
  "'": 'Quote',
  '`': 'Backquote',
  Minus: 'Minus',
};

/** What a sign's key may type. */
const TYPED: Record<string, string[]> = { Minus: ['-', '_'], '=': ['=', '+'] };

const altGraph = (e: KeyboardEvent) => e.getModifierState?.('AltGraph') ?? false;

/** How well a key event fits `keys`: not at all, by the sign it types, or with just its modifiers. */
function fit(e: KeyboardEvent, keys: string, mac: boolean): 0 | 1 | 2 {
  // A key on a touch screen can come without a code, which must not match a command without keys.
  if (!keys) return 0;
  const parts = keys.split('-');
  const key = parts.pop()!;
  const has = (m: string) => parts.includes(m);
  // Some systems report the key that types a layout's third signs as Control with Alt.
  const third = altGraph(e);
  const [ctrl, alt] = third ? [false, false] : [e.ctrlKey, e.altKey];
  if (e.metaKey !== (has('Mod') && mac) || ctrl !== (has('Mod') && !mac)) return 0;

  if (/^[^A-Za-z0-9]$/.test(key) || key === 'Minus') {
    const exact = alt === has('Alt') && e.shiftKey === has('Shift');
    if (has('Shift') && !e.shiftKey) return 0;
    // A sign goes by what is typed, whatever a layout needs held for it.
    if ((TYPED[key] ?? [key]).includes(e.key) && (alt === has('Alt') || (mac && alt)))
      return exact ? 2 : 1;
    // Its place decides only where the key types no other plain sign. Every layout types the signs that
    // zoom, so the letter that one has in their place, such as ß, is not taken for them.
    const other = (key in TYPED || /^[\x20-\x7e]$/.test(e.key)) && !(has('Shift') || has('Alt'));
    return exact && !third && !other && e.code === CODES[key] ? 2 : 0;
  }

  if (third || alt !== has('Alt') || e.shiftKey !== has('Shift')) return 0;
  if (e.key.toLowerCase() === key.toLowerCase()) return 2;
  // Alt and Shift change what a key types, and some layouts type no Latin letters at all; then the
  // key's place decides. A Latin letter always means itself, wherever the layout puts it,
  // and one with an accent is no key of ours.
  if (/^[A-Z]$/.test(key))
    return !(/^\p{Script=Latin}$/u.test(e.key) && !(alt && mac)) && e.code === `Key${key}` ? 2 : 0;
  if (/^[0-9]$/.test(key)) return e.code === `Digit${key}` ? 2 : 0;
  return e.code === key ? 2 : 0;
}

/** Whether a key event presses `keys`. */
export const pressesKeys = (e: KeyboardEvent, keys: string, mac = MAC): boolean =>
  fit(e, keys, mac) > 0;

/**
 * Whether a key event sends what is written in a field: Enter with Ctrl or Command. With Alt too it is
 * another key, which accepts a suggestion (`REVIEW_KEYS`), and must not send words that are not finished.
 */
export const sendsWords = (e: KeyboardEvent): boolean =>
  e.key === 'Enter' && (e.metaKey || e.ctrlKey) && !e.altKey && !e.isComposing;

/**
 * The command that a key event runs: one that names just what is held goes before one that does not.
 * Of several on the same key, it is the first that can be done now, or the first where none can.
 */
export function commandFor(e: KeyboardEvent, commands: Command[], mac = MAC): Command | undefined {
  const best = (c: Command) =>
    Math.max(...[c.keys, ...(c.alsoKeys ?? [])].map((k) => fit(e, k, mac)));
  const fits = (how: 1 | 2) => {
    const all = commands.filter((c) => best(c) === how);
    return all.find((c) => c.enabled) ?? all[0];
  };
  return fits(2) ?? fits(1);
}

const NOT_TYPED = [
  'radio',
  'checkbox',
  'range',
  'color',
  'button',
  'submit',
  'reset',
  'file',
  'image',
];

/**
 * Whether keys pressed there are typed. A choice, a slider or a button types nothing. Neither does an
 * editable element with `data-canvas-keys`: a canvas that opens a text as typing starts keeps focus on
 * one, so that input methods work from the first key, and until then the keys are commands.
 */
export function typesIn(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement) || target.matches('[data-canvas-keys]')) return false;
  if (target instanceof HTMLInputElement) return !NOT_TYPED.includes(target.type);
  // An open list has the keys on one of its options.
  return target.isContentEditable || target.matches('textarea, select, select *');
}

/** Whether a control does something itself with a key: a slider moves, a button is pressed. */
function ownKey(e: KeyboardEvent): boolean {
  if (!(e.target instanceof Element) || e.ctrlKey || e.metaKey || e.altKey) return false;
  if (e.target.matches('input[type="range"], input[type="radio"], [role="slider"], [role="radio"]'))
    return /^(Arrow|Page|Home$|End$| $)/.test(e.key);
  return (
    (e.key === 'Enter' || e.key === ' ') &&
    e.target.matches('button, a[href], summary, input, [role="button"], [role="switch"]')
  );
}

/** Whether a key types a sign that needs Alt or the like, which in a field is what the person wants. */
export function typesSign(e: KeyboardEvent, mac = MAC): boolean {
  const sign = e.key === 'Dead' || [...e.key].length === 1;
  if (!sign) return false;
  if (altGraph(e)) return true;
  return e.altKey && !e.ctrlKey && !e.metaKey && (mac || !/^[\x20-\x7e]$/.test(e.key));
}

/** A dialog that holds the page back until it is closed. */
const MODAL = '[aria-modal="true"], .dc-dialog-overlay, [role="alertdialog"][data-state="open"]';

/**
 * Run the commands by their keys, wherever focus is on the page. Open menus and dialogs have their own
 * keys, and so does anything inside an element with `data-own-keys`, such as a card on the canvas.
 */
export function useCommandKeys(commands: Command[]) {
  const latest = useRef(commands);
  latest.current = commands;
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      // While a word is being composed, its keys are the input method's.
      if (e.defaultPrevented || e.isComposing || e.keyCode === 229) return;
      if (
        e.target instanceof Element &&
        e.target.closest('[role="menu"], [role="dialog"], [data-own-keys]')
      )
        return;
      if (document.querySelector(MODAL) || ownKey(e)) return;
      const command = commandFor(e, latest.current);
      if (!command || command.native) return;
      if (typesIn(e.target)) {
        if (typesSign(e)) return;
        const also = command.whileTyping;
        if (!(typeof also === 'function' ? also(e.target as Element) : also)) return;
      }
      // The key is ours even when the command has nothing to do, so the browser never takes it.
      e.preventDefault();
      if (command.enabled && !(command.once && e.repeat)) command.run();
    };
    addEventListener('keydown', onKey);
    return () => removeEventListener('keydown', onKey);
  }, []);
}
