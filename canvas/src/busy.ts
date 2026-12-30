import { useSyncExternalStore } from 'react';

/** From this many rows, sorting takes long enough to wonder whether the click was taken. */
const LONG = 5_000;

let now: string | null = null;
const told = new Set<() => void>();
const tell = (words: string | null) => {
  now = words;
  for (const one of told) one();
};

/** Does something with so many rows. When that takes a while, the page says so first. */
export function busy(rows: number, words: string, act: () => void): void {
  if (now) return; // A second click while it waits is the same wish.
  if (rows < LONG) return act();
  tell(words);
  // Once the frame with the words is drawn.
  requestAnimationFrame(() =>
    setTimeout(() => {
      try {
        act();
      } finally {
        tell(null);
      }
    }, 20),
  );
}

/** What the page is doing right now, while it cannot answer. */
export const useBusy = (): string | null =>
  useSyncExternalStore(
    (listener) => {
      told.add(listener);
      return () => told.delete(listener);
    },
    () => now,
  );
