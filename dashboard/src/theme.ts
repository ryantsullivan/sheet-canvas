import { useSyncExternalStore } from 'react';
import type { Theme } from './model';

const dark = () => matchMedia('(prefers-color-scheme: dark)');

function read(): Theme {
  const chosen = document.documentElement.dataset.theme;
  if (chosen === 'light' || chosen === 'dark') return chosen;
  return dark().matches ? 'dark' : 'light';
}

function subscribe(listener: () => void): () => void {
  const media = dark();
  const root = new MutationObserver(listener);
  root.observe(document.documentElement, { attributeFilter: ['data-theme'] });
  media.addEventListener('change', listener);
  return () => {
    root.disconnect();
    media.removeEventListener('change', listener);
  };
}

/** The theme the page shows in now. */
export function useTheme(): Theme {
  return useSyncExternalStore(subscribe, read, () => 'light');
}
