import { useLayoutEffect, useState, type RefObject } from 'react';

export interface Size {
  width: number;
  height: number;
}

/** The size of an element's content box in whole pixels. Null until it is known. */
export function useSize(ref: RefObject<HTMLElement | null>, again?: unknown): Size | null {
  const [size, setSize] = useState<Size | null>(null);
  useLayoutEffect(() => {
    const element = ref.current;
    if (!element) return;
    const take = () => {
      const style = getComputedStyle(element);
      const side = (all: number, ...edges: string[]) =>
        Math.floor(all - edges.reduce((sum, edge) => sum + parseFloat(edge), 0));
      const width = side(element.clientWidth, style.paddingLeft, style.paddingRight);
      const height = side(element.clientHeight, style.paddingTop, style.paddingBottom);
      setSize((was) => {
        // What is hidden keeps the size it had.
        if (was && (width < 1 || (was.width === width && was.height === height))) return was;
        return { width, height };
      });
    };
    take();
    const observer = new ResizeObserver(take);
    observer.observe(element);
    return () => observer.disconnect();
  }, [ref, again]);
  return size;
}
