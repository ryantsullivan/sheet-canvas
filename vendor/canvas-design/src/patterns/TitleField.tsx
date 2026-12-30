import { useEffect, useState } from 'react';
import { Tooltip } from '../components/Button';
import { wayBack } from '../components/focus';

/**
 * Where the person is: the way to all files, then this one's title, retyped where it stands. Enter or
 * leaving it takes the new title; Escape or an empty one leaves the title as it was. Enter and Escape give
 * the keys back to what had them, or to the content.
 */
export function TitleField({
  label,
  homeLabel,
  homeHref = './',
  title,
  editable = true,
  onRename,
  onLeave,
}: {
  /** What it is the title of, such as "Deck". */
  label: string;
  /** The name of the page of all files, such as "Decks". */
  homeLabel: string;
  homeHref?: string;
  title: string;
  editable?: boolean;
  onRename: (title: string) => void;
  /** Puts the keys where the person goes on, after Enter or Escape, where that is not what had them. */
  onLeave?: () => void;
}) {
  /** What is being typed, while it is. */
  const [typed, setTyped] = useState<string | null>(null);
  const [tip, setTip] = useState(false);
  const [way] = useState(wayBack);
  const leave = (field: HTMLElement) => {
    field.blur();
    if (onLeave) return onLeave();
    way.back();
  };
  /** It is finished, and waits for the page to be able to save it. */
  const [done, setDone] = useState(false);
  useEffect(() => {
    if (!done || !editable) return;
    const next = typed?.trim();
    if (next && next !== title) onRename(next);
    setTyped(null);
    setDone(false);
  }, [done, editable, typed, title, onRename]);
  return (
    <nav className="dc-breadcrumb" aria-label={label}>
      <a href={homeHref} className="dc-breadcrumb-home">
        {homeLabel}
      </a>
      <span aria-hidden="true">/</span>
      <Tooltip content={title} open={tip && typed === null} onOpenChange={setTip}>
        <input
          className="dc-title-field"
          aria-label={`${label} title`}
          readOnly={!editable}
          maxLength={200}
          value={typed ?? title}
          onChange={(e) => setTyped(e.target.value)}
          onKeyDown={(e) => {
            // Safari ends the composing before the Enter that took the word.
            if (e.nativeEvent.isComposing || e.keyCode === 229) return;
            if (e.key === 'Escape') setTyped(null);
            else if (e.key !== 'Enter') return;
            e.stopPropagation();
            // The rest of the key press would go to what gets the keys now.
            e.preventDefault();
            leave(e.currentTarget);
          }}
          onBlur={(e) => {
            way.left(e.currentTarget);
            setDone(typed !== null);
            // Held shut while typing, the tooltip does not hear that it should close.
            setTip(false);
          }}
          onFocus={(e) => {
            setDone(false);
            way.came(e.currentTarget, e.relatedTarget);
          }}
        />
      </Tooltip>
    </nav>
  );
}
