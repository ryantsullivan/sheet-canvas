import { forwardRef, type ReactNode } from 'react';
import { Button, ChangePreview, ContextMenu, IconButton } from '@canvas/design';
import { Check, ICON_SIZE, Table, X } from '@canvas/design/icons';
import { menuOf } from '../menuItems';
import { ImpactView } from './ImpactView';
import type { CellChange, Change, Pick, ReviewSource, Suggestion } from './source';
import { useImpact } from './useImpact';
import { ago, around, brief, firstPlace, keepWords, many } from './words';

export interface SuggestionItemProps {
  suggestion: Suggestion;
  review: ReviewSource;
  version: number;
  active: boolean;
  readOnly: boolean;
  /** The selected cells of it, when they are only a part. */
  part: Pick[] | null;
  onSettle: (picks: Pick[], take: boolean) => void;
  onOpen: () => void;
  /** A text with its cells as links. An address without a sheet is on `here`. */
  cite: (text: string, here?: string) => ReactNode;
}

/** One suggestion: who, why, what it changes, and what that does to the outputs. */
export const SuggestionItem = forwardRef<HTMLElement, SuggestionItemProps>(function SuggestionItem(
  { suggestion, review, version, active, readOnly, part, onSettle, onOpen, cite },
  ref,
) {
  const { id, author, reason, changes } = suggestion;
  const stale = changes.every((c) => c.stale);
  const { impact, now, ready } = useImpact(review, version, stale ? null : [{ id }]);
  const some = useImpact(review, version, active ? part : null);
  const summary = changes.length === 1 ? brief(changes[0]!) : many(changes.length, 'change');
  const accept = (picks: Pick[], ready: boolean) => ready && !readOnly && onSettle(picks, true);
  const menu = menuOf([
    firstPlace(changes) ? [{ label: 'Show the cells', icon: Table, act: onOpen }] : [],
    [
      {
        label: 'Accept',
        icon: Check,
        keys: active ? 'Mod-Alt-Enter' : undefined,
        off: !ready || readOnly,
        act: () => accept([{ id }], ready),
      },
      {
        label: 'Reject',
        icon: X,
        keys: active ? 'Mod-Alt-Backspace' : undefined,
        off: readOnly,
        act: () => onSettle([{ id }], false),
      },
    ],
  ]);
  return (
    <ContextMenu label={`Suggestion from ${author.name}`} groups={menu}>
      <article
        ref={ref}
        tabIndex={-1}
        className="dc-suggestion-card sc-suggestion"
        data-author={author.claude ? 'claude' : 'person'}
        data-active={active ? '' : undefined}
        aria-label={`Suggestion from ${author.name}: ${reason}`}
        onClick={onOpen}
      >
        <header className="dc-suggestion-head">
          <span className="dc-suggestion-author">
            <span className="dc-suggestion-dot" aria-hidden="true" />
            {author.name}
            <time className="dc-comment-time" dateTime={suggestion.createdAt}>
              {ago(suggestion.createdAt)}
            </time>
          </span>
          <span className="dc-suggestion-actions" onClick={(e) => e.stopPropagation()}>
            <IconButton
              size="sm"
              label="Accept"
              aria-label={`Accept: ${summary}`}
              shortcut={active ? 'Mod-Alt-Enter' : undefined}
              className="dc-suggestion-accept"
              // Not before the person can see what it does.
              aria-disabled={!ready || readOnly}
              onClick={() => accept([{ id }], ready)}
            >
              <Check size={ICON_SIZE.lg} aria-hidden="true" />
            </IconButton>
            <IconButton
              size="sm"
              label="Reject"
              aria-label={`Reject: ${summary}`}
              shortcut={active ? 'Mod-Alt-Backspace' : undefined}
              className="dc-suggestion-reject"
              aria-disabled={readOnly}
              onClick={() => !readOnly && onSettle([{ id }], false)}
            >
              <X size={ICON_SIZE.lg} aria-hidden="true" />
            </IconButton>
          </span>
        </header>
        <div className="dc-page-menu" onContextMenu={keepWords}>
          <p className="dc-suggestion-reason">{cite(reason, firstPlace(changes)?.sheet)}</p>
          <ul className="sc-changes">
            {changes.map((change) => (
              <li key={change.key}>
                <ChangeLine
                  change={change}
                  ready={ready}
                  // One change is what the buttons above are for.
                  onSettle={
                    changes.length > 1 && !readOnly
                      ? (take) => (take ? accept([{ id, key: change.key }], ready) : onSettle([{ id, key: change.key }], false)) // prettier-ignore
                      : null
                  }
                />
              </li>
            ))}
          </ul>
        </div>
        {!stale && <ImpactView impact={impact} now={now} />}
        {active && part && (
          <div className="sc-part" onClick={(e) => e.stopPropagation()}>
            <p>Only the selected cells:</p>
            <ImpactView impact={some.impact} now={some.now} />
            <div>
              <Button
                size="sm"
                aria-disabled={!some.ready || readOnly}
                onClick={() => accept(part, some.ready)}
              >
                Accept selected
              </Button>
              <Button
                size="sm"
                variant="ghost"
                aria-disabled={readOnly}
                onClick={() => !readOnly && onSettle(part, false)}
              >
                Reject selected
              </Button>
            </div>
          </div>
        )}
      </article>
    </ContextMenu>
  );
});

function ChangeLine({
  change,
  ready,
  onSettle,
}: {
  change: Change;
  /** Whether the person can see what the suggestion does. */
  ready: boolean;
  onSettle: ((take: boolean) => void) | null;
}) {
  const { place, stale, cells = [], more = 0, adds, removes, what, title } = change;
  const words = brief(change);
  return (
    <>
      <span className="sc-change-head">
        <span className="sc-change-place">{title ? `${title} (${place})` : place}</span>
        {onSettle && (
          <span className="dc-suggestion-actions" onClick={(e) => e.stopPropagation()}>
            {!stale && (
              <IconButton
                size="sm"
                label="Accept this change"
                aria-label={`Accept only ${words}`}
                aria-disabled={!ready}
                onClick={() => onSettle(true)}
              >
                <Check size={ICON_SIZE.md} aria-hidden="true" />
              </IconButton>
            )}
            <IconButton
              size="sm"
              label="Reject this change"
              aria-label={`Reject only ${words}`}
              onClick={() => onSettle(false)}
            >
              <X size={ICON_SIZE.md} aria-hidden="true" />
            </IconButton>
          </span>
        )}
      </span>
      {cells.map((cell) => (
        <span key={cell.at} className="dc-suggestion-change sc-change-cell">
          {(cells.length > 1 || more > 0) && <span className="sc-change-at">{cell.at}</span>}
          <CellWords cell={cell} room={2_000} />
        </span>
      ))}
      {more > 0 && <span className="sc-change-more">and {many(more, 'more cell')}</span>}
      {adds !== undefined && <span className="sc-change-more">New, with {many(adds, 'cell')}</span>}
      {removes !== undefined && (
        <span className="sc-change-more">
          {removes ? `${many(removes, 'cell')} with content` : 'Empty'}
        </span>
      )}
      {what && <span className="sc-change-more">{what}</span>}
      {(change.before || change.after) && (
        <span className="dc-suggestion-change sc-change-cell">
          <ChangePreview deleted={change.before} inserted={change.after} />
        </span>
      )}
      {stale && <span className="sc-impact-bad">This can only be rejected now: {stale}</span>}
    </>
  );
}

/** A cell's content before and after, or that only its look changes. */
export function CellWords({ cell, room = 90 }: { cell: CellChange; room?: number }) {
  if (cell.look) {
    const what = cell.looks?.join(', ');
    return <span>{what ? `Changed look: ${what}` : 'Another format or style'}</span>;
  }
  // The shared preview shows only how a text begins, and long formulas often differ further on.
  const [before, after] = around(cell.before, cell.after, room);
  return (
    <span className="sc-comment-body">
      {before && (
        <del>
          <span className="dc-sr-only">Delete </span>
          {before}
        </del>
      )}
      {before && after && ' '}
      {after && (
        <ins>
          <span className="dc-sr-only">Add </span>
          {after}
        </ins>
      )}
      {!cell.after && ' cleared'}
    </span>
  );
}
