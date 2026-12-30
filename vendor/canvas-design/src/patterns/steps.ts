// Long lists that are drawn a part at a time, so that thousands of files take no longer than a few.
import { useCallback, useEffect, useRef, useState, type RefObject } from 'react';

/** How many are drawn at first, and how many more each time the last one comes near. */
const STEP = 60;

export interface Steps<E extends Element> {
  /** How many to draw now. */
  count: number;
  /** What stands after the last one while there are more. */
  end: RefObject<E | null>;
  more: boolean;
  /** Draw this one too, by its place. */
  reach: (place: number) => void;
  /** Begin again, with another list. */
  reset: () => void;
}

export function useSteps<E extends Element>(total: number, first = STEP): Steps<E> {
  const [count, setCount] = useState(first);
  const end = useRef<E>(null);
  const more = total > count;
  useEffect(() => {
    if (!more || !end.current) return;
    const watch = new IntersectionObserver(
      (seen) => seen.some((one) => one.isIntersecting) && setCount((n) => n + STEP),
      { rootMargin: '1200px' },
    );
    watch.observe(end.current);
    return () => watch.disconnect();
  }, [more, count, total]);
  const reach = useCallback((place: number) => setCount((n) => Math.max(n, place + STEP)), []);
  const reset = useCallback(() => setCount(STEP), []);
  return { count, end, more, reach, reset };
}
