import { aiName, authorName } from '../ai';
import type { CSSProperties, ReactNode } from 'react';

/** Who a caret, comment or suggestion belongs to. Claude is drawn in its own colour; people in their colour. */
/** Who made something. `disk` is a change that arrived through the file itself. */
export type AuthorKind = 'person' | 'claude' | 'disk';

export interface CaretOwner {
  name: string;
  kind?: AuthorKind;
  /** The person's colour. Leave it out for the accent; ignored for Claude. */
  color?: string;
}

/** The caret's colour and the label text colour that reads on it, as CSS values. */
export function caretColors(owner: Omit<CaretOwner, 'name'>): { color: string; text: string } {
  if (owner.kind === 'claude')
    return { color: 'var(--color-claude)', text: 'var(--color-claude-text)' };
  if (!owner.color) return { color: 'var(--color-accent)', text: 'var(--color-accent-text)' };
  return { color: owner.color, text: '#ffffff' };
}

/**
 * A remote caret as a DOM element (for ProseMirror, CodeMirror or a grid cell): a thin bar in the
 * owner's colour with their name above it.
 */
export function caretElement(owner: CaretOwner): HTMLElement {
  const { color, text } = caretColors(owner);
  const caret = document.createElement('span');
  caret.className = 'dc-caret';
  caret.dataset.kind = owner.kind ?? 'person';
  caret.style.setProperty('--caret-color', color);
  caret.style.setProperty('--caret-text', text);
  const label = document.createElement('span');
  label.className = 'dc-caret-label';
  label.textContent = authorName(owner);
  caret.append(label);
  return caret;
}

/**
 * Puts the name beside a caret that is after the last word of its block, where there is room, so that it
 * does not cover the line above, which is close in a list or a quote. In the middle of a line, and in a
 * table cell, it stays above. Call it on the page after each change.
 */
export function placeCaretLabels(page: Element): void {
  for (const caret of page.querySelectorAll('.dc-caret')) {
    const block = caret.closest('p, h1, h2, h3, h4, h5, h6, li, pre, div');
    let isLast = !!block && !caret.closest('td, th');
    if (isLast) {
      const after = document.createRange();
      after.setStartAfter(caret);
      after.setEnd(block!, block!.childNodes.length);
      isLast = !after.toString().trim();
    }
    caret.toggleAttribute('data-end', isLast);
  }
}

/** The same caret as a React element, for surfaces drawn with React. */
export function Caret({ name, kind = 'person', color }: CaretOwner) {
  const colors = caretColors({ kind, color });
  return (
    <span
      className="dc-caret"
      data-kind={kind}
      style={{ '--caret-color': colors.color, '--caret-text': colors.text } as CSSProperties}
    >
      <span className="dc-caret-label">{authorName({ name, kind })}</span>
    </span>
  );
}

/** Text that someone else has selected, tinted in their caret colour. */
export function RemoteSelection({
  kind = 'person',
  color,
  children,
}: Omit<CaretOwner, 'name'> & { children: ReactNode }) {
  return (
    <span
      className="dc-remote-selection"
      data-kind={kind}
      style={{ '--caret-color': caretColors({ kind, color }).color } as CSSProperties}
    >
      {children}
    </span>
  );
}

/**
 * The passage Claude is working on: a soft wash in its colour that breathes slowly (still under reduced
 * motion). In an editor, put the class `dc-claude-working` on a decoration instead.
 */
export function ClaudeWorking({ children }: { children: ReactNode }) {
  return (
    <span className="dc-claude-working" data-claude-working="">
      {children}
    </span>
  );
}

/**
 * "Claude · Reading the plan" for the status bar. Renders an empty slot while Claude is idle, so the
 * bar does not shift when Claude starts.
 */
export function ClaudeStatus({ status, name }: { status?: string | null; name?: string }) {
  return (
    <div className="dc-status-claude" data-active={status ? '' : undefined}>
      {status && (
        <>
          <span className="dc-status-claude-dot" aria-hidden="true" />
          <span className="dc-status-claude-name">{aiName(name)}</span>
          <span aria-hidden="true">·</span>
          <span className="dc-status-claude-text">{status}</span>
        </>
      )}
    </div>
  );
}
