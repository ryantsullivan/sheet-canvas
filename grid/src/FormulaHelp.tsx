import { useLayoutEffect, useRef, type RefObject } from 'react';
import { createPortal } from 'react-dom';
import type { Edit, GridController } from './controller';
import { pillStyle } from './marks';
import { callAt, type Call, type Suggestions } from './suggest';

const GAP = 4;

/** Sent by the grid from the cell's text field each time it lays the field over its cell. */
export const FIELD_PLACED = 'sg-field-placed';

export interface HelpProps {
  grid: GridController;
  edit: Edit;
  /** The coloured copy of the text, which shows where a character is on the page. */
  text: RefObject<HTMLElement | null>;
  /** The id of the list, which the text field points to. */
  listId: string;
}

export const refusalId = (listId: string): string => `${listId}-refused`;
export const optionId = (listId: string, index: number): string => `${listId}-${index}`;

/**
 * Beside a formula as it is typed: the functions and names that fit, or else the arguments of the
 * function the caret is in. The focus never leaves the text field.
 */
export function FormulaHelp({ grid, edit, text, listId }: HelpProps) {
  const box = useRef<HTMLDivElement>(null);
  const { suggestions } = edit;
  const call = callAt(edit.text, edit.start);
  const at = suggestions ? suggestions.start : 0;
  const shown = !!suggestions || !!call || !!edit.refused;

  // Under the word, or above the field when there is no room; it follows the field wherever it goes.
  useLayoutEffect(() => {
    if (!shown) return;
    const place = () => {
      const [el, field] = [box.current, text.current];
      if (!el || !field) return;
      // A long text scrolls inside the field, and only the field's own box is in sight.
      const around = (field.closest('[data-formula-box]') ?? field).getBoundingClientRect();
      const word = characterAt(field, at) ?? around;
      const [width, height] = [el.offsetWidth, el.offsetHeight];
      const x = Math.max(GAP, Math.min(word.left, innerWidth - width - GAP));
      const under = around.bottom + GAP;
      const y = under + height > innerHeight - GAP && around.top > height + GAP ? around.top - height - GAP : under; // prettier-ignore
      el.style.translate = `${Math.round(x)}px ${Math.round(y)}px`;
    };
    place();
    window.addEventListener('scroll', place, { capture: true, passive: true });
    window.addEventListener('resize', place);
    // The grid lays the cell's field over its cell as it draws, which is after the scroll event.
    window.addEventListener(FIELD_PLACED, place, { capture: true });
    return () => {
      window.removeEventListener('scroll', place, { capture: true });
      window.removeEventListener('resize', place);
      window.removeEventListener(FIELD_PLACED, place, { capture: true });
    };
  }, [shown, at, text, edit.text, suggestions?.items]);

  if (!shown) return null;
  return createPortal(
    <div ref={box} className="sg-help">
      {suggestions ? (
        <List grid={grid} suggestions={suggestions} id={listId} />
      ) : edit.refused ? (
        <div role="alert" id={refusalId(listId)} className="sg-help-call sg-help-refused">
          <div>{edit.refused}</div>
          <div className="sg-help-about">Escape brings back what was there.</div>
        </div>
      ) : (
        <Arguments call={call!} />
      )}
    </div>,
    // Inside the page's main landmark, where screen readers look for content.
    document.querySelector('main') ?? document.body,
  );
}

function List({
  grid,
  suggestions,
  id,
}: {
  grid: GridController;
  suggestions: Suggestions;
  id: string;
}) {
  const list = useRef<HTMLDivElement>(null);
  const { items, index } = suggestions;
  const choices = items[0]?.kind === 'choice';
  useLayoutEffect(() => {
    list.current?.children[Math.max(0, index)]?.scrollIntoView({ block: 'nearest' });
  }, [index, items]);
  return (
    <div
      ref={list}
      id={id}
      role="listbox"
      aria-label={choices ? 'Choices' : 'Functions and names'}
      className="dc-menu sg-help-list"
      // A press keeps the focus, and with it the caret, in the text field.
      onMouseDown={(e) => e.preventDefault()}
    >
      {items.map((item, i) => (
        <div
          key={`${item.kind} ${item.input ?? item.name}`}
          id={optionId(id, i)}
          role="option"
          aria-selected={i === index}
          className="dc-menu-item sg-help-item"
          onClick={() => grid.takeSuggestion(i)}
        >
          {!choices && (
            <span className="sg-help-kind" aria-hidden="true">
              {item.kind === 'function' ? 'fx' : '#'}
            </span>
          )}
          <span
            className={item.color ? 'sg-help-name sg-pill' : 'sg-help-name'}
            style={item.color && pillStyle(item.color)}
          >
            {item.name}
          </span>
          {!choices && <span className="sg-help-about">{item.about}</span>}
        </div>
      ))}
    </div>
  );
}

function Arguments({ call: { info, args } }: { call: Call }) {
  return (
    <div className="sg-help-call">
      <div aria-hidden="true">
        {info.name}(
        {info.args.map((a, i) => (
          <span key={a.name}>
            {i > 0 && i === info.args.length - info.last && info.repeats > 0 && ', …'}
            {i > 0 && ', '}
            <span className="sg-help-arg" data-now={args.includes(i) || undefined}>
              {a.optional ? `[${a.name}]` : a.name}
            </span>
          </span>
        ))}
        {info.repeats > 0 && !info.last && ', …'})
      </div>
      <div className="sg-help-about" aria-hidden="true">
        {!args.length && info.args.length ? 'This is more than the function takes.' : info.about}
      </div>
    </div>
  );
}

/** The argument the caret is in, in words, for screen readers. */
export function describeCall({ info, args }: Call): string {
  const words = args.map((i) => {
    const { name, optional } = info.args[i]!;
    return name.replaceAll('_', ' ') + (optional ? ', optional' : '');
  });
  return [info.name, words.join(', or ')].filter(Boolean).join(', ');
}

/** Where a character of an element's text is on the page. */
function characterAt(el: HTMLElement, offset: number): DOMRect | null {
  const walk = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
  let left = offset;
  for (let node = walk.nextNode(); node; node = walk.nextNode()) {
    const { length } = node as Text;
    if (left < length) {
      const range = document.createRange();
      range.setStart(node, left);
      range.setEnd(node, left + 1);
      return range.getBoundingClientRect();
    }
    left -= length;
  }
  return null;
}
