import type { MouseEvent, PointerEvent, ReactNode } from 'react';
import type { MenuEntry } from './CommandItems';
import { ContextMenu } from './ContextMenu';
import { byKeys } from './focus';
import { pickedAt } from './picked';

const FIELDS =
  'input:not([type="radio"], [type="checkbox"], [type="range"]), textarea, select, [contenteditable]:not([data-canvas-keys])';

/** Where the browser's own menu says more: spelling and paste in a field, and what a link offers. */
const browsers = (target: Element) => target.closest(`${FIELDS}, a[href]`) !== null;

/** The page, with a menu under a right-click wherever nothing on it has one of its own. */
export function PageMenu({ children, groups }: { children: ReactNode; groups: MenuEntry[][] }) {
  // What comes from a menu or dialog over the page is not from the page.
  const over = (e: MouseEvent | PointerEvent) => !e.currentTarget.contains(e.target as Node);
  return (
    <ContextMenu label="This page" groups={groups}>
      {/* The trigger turns off what a long press shows on a phone, which links keep. */}
      <div className="dc-page-menu" style={{ WebkitTouchCallout: 'default' }}>
        <div
          className="dc-page-menu"
          onContextMenu={(e) => {
            const picked = !byKeys() && pickedAt(e.clientX, e.clientY);
            if (over(e) || browsers(e.target as Element) || picked) e.stopPropagation();
          }}
          onPointerDown={(e) => {
            // A press over the page goes on, or a dialog would not hear that it was outside.
            if (!over(e) && e.pointerType !== 'mouse' && browsers(e.target as Element))
              e.stopPropagation();
          }}
        >
          {children}
        </div>
      </div>
    </ContextMenu>
  );
}
