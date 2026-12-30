import { FONT, type Range, type SheetSource } from '@sheet-canvas/grid';
import { useEffect, useRef, useState } from 'react';
import { createPortal, flushSync } from 'react-dom';

/** What the browser prints of a sheet: its cells and charts on pages, and nothing of the app. */
export function PrintedSheet({
  sheet,
  name,
  font,
  part,
  tell,
}: {
  sheet: SheetSource;
  /** At the foot of each page when there are several. */
  name: string;
  /** The kit's font, before the page's own. */
  font: string | undefined;
  /** Only these cells, for as long as it says so. */
  part: { current: Range | null };
  tell: (words: string) => void;
}) {
  const [on, setOn] = useState(false);
  const left = useRef(0);
  useEffect(() => {
    const before = () => {
      // The browser takes the page as it is when this returns.
      flushSync(() => setOn(true));
    };
    const after = () => {
      setOn(false);
      part.current = null;
      if (left.current > 0)
        tell(
          `The last ${left.current.toLocaleString('en-US')} rows were not printed, as there are too many for one go. Select them and choose Print selected cells.`,
        );
      left.current = 0;
    };
    addEventListener('beforeprint', before);
    addEventListener('afterprint', after);
    return () => {
      removeEventListener('beforeprint', before);
      removeEventListener('afterprint', after);
    };
  }, [part, tell]);
  const made = on ? sheet.printed?.(part.current ?? undefined) : undefined;
  left.current = made?.left ?? left.current;
  if (!made) return null;
  return createPortal(
    <div className="sc-print" style={{ fontFamily: font ? `'${font}', ${FONT}` : FONT }}>
      <style>{`@page { size: ${made.wide ? 'landscape' : 'portrait'}; margin: 0.5in; }`}</style>
      {!made.pages.length && <p>{name} is empty.</p>}
      {made.pages.map((svg, i) => (
        <div key={i} className="sc-print-page">
          {/* The engine drew it, with every text escaped. */}
          <div dangerouslySetInnerHTML={{ __html: svg }} />
          {made.pages.length > 1 && (
            <p>
              <span>{name}</span>
              <span>
                Page {i + 1} of {made.pages.length}
              </span>
            </p>
          )}
        </div>
      ))}
    </div>,
    document.body,
  );
}
