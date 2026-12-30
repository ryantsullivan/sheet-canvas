// Light, dark or as the system: one choice for every canvas and the page of all files, which share an
// address. `theme-first.js` puts it on the page before it is first painted.
import { useSyncExternalStore } from 'react';

export type ThemeChoice = 'system' | 'light' | 'dark';

export const THEME_KEY = 'canvas:theme';
/** Where doc-canvas kept it, when it was the only canvas with a choice. */
const OLD_KEY = 'doc-canvas:theme';

const listeners = new Set<() => void>();
const media = typeof matchMedia === 'function' ? matchMedia('(prefers-color-scheme: dark)') : null;
const root = () => (typeof document === 'undefined' ? null : document.documentElement);

function read(): ThemeChoice {
  const now = root()?.dataset.theme;
  return now === 'light' || now === 'dark' ? now : 'system';
}

function show(choice: string | null) {
  const at = root();
  if (!at) return;
  if (choice === 'light' || choice === 'dark') at.dataset.theme = choice;
  else delete at.dataset.theme;
}

let watched = false;

/** Puts the theme on the page that was chosen last, and follows a choice made in another tab. */
export function keepTheme(): void {
  if (watched || !root()) return;
  watched = true;
  const restore = () => {
    try {
      show(localStorage.getItem(THEME_KEY) ?? localStorage.getItem(OLD_KEY));
    } catch {
      // Storage may be blocked: it follows the system.
    }
  };
  restore();
  addEventListener('storage', (e) => {
    if (e.key !== THEME_KEY && e.key !== null) return;
    restore();
    for (const changed of listeners) changed();
  });
}

export function setTheme(choice: ThemeChoice): void {
  show(choice);
  try {
    // "As the system" is kept too, so that an old choice does not come back.
    localStorage.setItem(THEME_KEY, choice);
  } catch {
    // It then holds until the page closes.
  }
  for (const changed of listeners) changed();
}

/** The theme that the page shows now. */
export function shownTheme(): 'light' | 'dark' {
  const choice = read();
  return choice === 'system' ? (media?.matches ? 'dark' : 'light') : choice;
}

function subscribe(changed: () => void) {
  listeners.add(changed);
  media?.addEventListener('change', changed);
  return () => {
    listeners.delete(changed);
    media?.removeEventListener('change', changed);
  };
}

/** What was chosen, and what the page shows. */
export function useTheme(): { choice: ThemeChoice; shown: 'light' | 'dark' } {
  return {
    choice: useSyncExternalStore(subscribe, read, () => 'system' as const),
    shown: useSyncExternalStore(subscribe, shownTheme, () => 'light' as const),
  };
}

/** Paper is white, so a page is printed as it looks in the light theme. */
export function printsLight(): void {
  let was: ThemeChoice = 'system';
  addEventListener('beforeprint', () => {
    was = read();
    show('light');
  });
  addEventListener('afterprint', () => show(was));
}
