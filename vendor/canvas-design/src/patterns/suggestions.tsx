import { aiName } from '../ai';
import { forwardRef, useId, type HTMLAttributes, type ReactNode } from 'react';
import clsx from 'clsx';
import { Check, ChevronDown, ChevronUp, X } from '../icons';
import { IconButton } from '../components/Button';

/** Shortens a change for the card: whitespace folded, at most `max` characters. */
export function clipChange(text: string, max = 90): string {
  const t = text.replace(/\s+/g, ' ');
  return t.length > max ? `${t.slice(0, max - 1).trimEnd()}…` : t;
}

/** One of several changes that are accepted or rejected together. */
export interface SuggestedChange {
  /** Where it is, such as "Sales by region", when that is not the place of the whole card. */
  place?: string;
  /** What it does, for a change that is not in words: "Bars become a line". */
  says?: string;
  deleted?: string | null;
  inserted?: string | null;
}

export interface SuggestionCardProps extends Omit<HTMLAttributes<HTMLElement>, 'children'> {
  /** Who suggested it, as shown: "Claude", "You", a name. */
  author: string;
  /** Claude's suggestions are drawn in its colour. */
  claude?: boolean;
  /** The card beside the suggestion the person is on. */
  active?: boolean;
  /** Why, in a sentence. */
  reason?: string | null;
  /** The text the suggestion removes, and the text it adds. */
  deleted?: string | null;
  inserted?: string | null;
  /** Where it is, for a card that does not stand level with it. */
  place?: string | null;
  /** What it changes, when that is more than one thing. They are settled together. */
  changes?: SuggestedChange[];
  /**
   * Why it can no longer be accepted, in a sentence, such as "The chart was changed since." Accept is off
   * then, and Reject still works. A canvas that binds keys to Accept leaves them out too.
   */
  blocked?: string | null;
  /** A short description of the change for the buttons' accessible names: "Replace “x” with “y”". */
  summary: string;
  onAccept: () => void;
  onReject: () => void;
  /** Key hints shown in the buttons' tooltips, usually only on the active card. */
  acceptShortcut?: string;
  rejectShortcut?: string;
}

/**
 * One suggestion, waiting for the person: who, why, and the change, with Accept and Reject. Nothing is
 * applied until the person chooses. Focusable as a whole, so a product can bind Enter and Backspace.
 */
export const SuggestionCard = forwardRef<HTMLElement, SuggestionCardProps>(function SuggestionCard(
  {
    author,
    claude,
    active,
    reason,
    deleted,
    inserted,
    place,
    changes = [],
    blocked,
    summary,
    onAccept,
    onReject,
    acceptShortcut,
    rejectShortcut,
    className,
    ...rest
  },
  ref,
) {
  const why = useId();
  const by = claude ? aiName(author) : author;
  return (
    <article
      ref={ref}
      tabIndex={-1}
      className={clsx('dc-suggestion-card', className)}
      data-author={claude ? 'claude' : 'person'}
      data-active={active ? '' : undefined}
      data-blocked={blocked ? '' : undefined}
      aria-label={`Suggestion from ${by}${place ? `, ${place}` : ''}`}
      {...rest}
    >
      <header className="dc-suggestion-head">
        <span className="dc-suggestion-author">
          <span className="dc-suggestion-dot" aria-hidden="true" />
          {by}
        </span>
        <span className="dc-suggestion-actions">
          <IconButton
            size="sm"
            label="Accept"
            aria-label={`Accept: ${summary}`}
            shortcut={acceptShortcut}
            className="dc-suggestion-accept"
            disabled={!!blocked}
            aria-describedby={blocked ? why : undefined}
            onClick={onAccept}
          >
            <Check size={16} aria-hidden="true" />
          </IconButton>
          <IconButton
            size="sm"
            label="Reject"
            aria-label={`Reject: ${summary}`}
            shortcut={rejectShortcut}
            className="dc-suggestion-reject"
            onClick={onReject}
          >
            <X size={16} aria-hidden="true" />
          </IconButton>
        </span>
      </header>
      {place && <p className="dc-suggestion-place">{place}</p>}
      {reason && <p className="dc-suggestion-reason">{reason}</p>}
      {(deleted || inserted) && (
        <p className="dc-suggestion-change">
          <ChangePreview deleted={deleted} inserted={inserted} />
        </p>
      )}
      {changes.length > 0 && (
        <ul className="dc-suggestion-changes" aria-label="What it changes">
          {changes.map((change, i) => (
            <li key={i} className="dc-suggestion-change">
              {change.place && <span className="dc-suggestion-where">{change.place}</span>}
              {change.says && <span>{change.says} </span>}
              <ChangePreview deleted={change.deleted} inserted={change.inserted} />
            </li>
          ))}
        </ul>
      )}
      {blocked && (
        <p id={why} className="dc-suggestion-blocked">
          This cannot be accepted. {blocked}
        </p>
      )}
    </article>
  );
});

/** Removed text struck through in red, added text in green, each named for screen readers. */
export function ChangePreview({
  deleted,
  inserted,
}: {
  deleted?: string | null;
  inserted?: string | null;
}) {
  return (
    <>
      {deleted && (
        <del>
          <span className="dc-sr-only">Delete </span>
          {clipChange(deleted)}
        </del>
      )}
      {deleted && inserted && ' '}
      {inserted && (
        <ins>
          <span className="dc-sr-only">Add </span>
          {clipChange(inserted)}
        </ins>
      )}
    </>
  );
}

export interface ReviewBarProps {
  /** "3 suggestions". */
  count: string;
  onPrevious: () => void;
  onNext: () => void;
  previousShortcut?: string;
  nextShortcut?: string;
  /** The settle actions: Accept all and Reject all, usually menus. */
  children?: ReactNode;
}

/** The pill that floats over the bottom of the page while suggestions are open. */
export function ReviewBar({
  count,
  onPrevious,
  onNext,
  previousShortcut,
  nextShortcut,
  children,
}: ReviewBarProps) {
  return (
    <div className="dc-review-bar" role="toolbar" aria-label="Review suggestions">
      <span className="dc-review-count" aria-live="off">
        {count}
      </span>
      <span className="dc-review-nav">
        <IconButton
          size="sm"
          label="Previous suggestion"
          shortcut={previousShortcut}
          onClick={onPrevious}
        >
          <ChevronUp size={16} aria-hidden="true" />
        </IconButton>
        <IconButton size="sm" label="Next suggestion" shortcut={nextShortcut} onClick={onNext}>
          <ChevronDown size={16} aria-hidden="true" />
        </IconButton>
      </span>
      {children}
    </div>
  );
}
