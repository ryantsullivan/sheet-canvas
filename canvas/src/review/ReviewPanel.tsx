import { useEffect, useEffectEvent, useRef, useState, type ReactNode, type RefObject } from 'react';
import {
  ASK_CLAUDE,
  Button,
  IconButton,
  Kbd,
  ThreadCard,
  ThreadKicker,
  ThreadQuote,
  AI_COMMANDS,
  THE_AI,
  THE_AI_FIRST,
  asksAi,
} from '@canvas/design';
import { ICON_SIZE, X } from '@canvas/design/icons';
import { useGridState, type GridController } from '@sheet-canvas/grid';
import { ImpactView } from './ImpactView';
import type { Active } from './overlays';
import type { On, Pick, Pin, ReviewSource, ReviewState, Say } from './source';
import { SuggestionItem } from './SuggestionItem';
import { ThreadItem } from './ThreadItem';
import { useImpact } from './useImpact';
import { firstPlace, many, selectedPart } from './words';
import { Write } from './Write';

/** A comment that is being written, and the cells it goes on. */
export interface Draft {
  toClaude: boolean;
  on: Pin[];
  /** The cells as a person reads them. */
  where: string;
  /** What it is about when that is not cells, such as a chart. The comment then opens with it. */
  about?: string;
}

export interface ReviewPanelProps {
  id: string;
  /** While something else has its place. The words of a comment being written stay in it. */
  hidden: boolean;
  state: ReviewState;
  review: ReviewSource;
  grid: GridController;
  /** The open sheet. */
  sheet: string;
  active: Active;
  draft: Draft | null;
  /** Changes when the page puts words in the draft. */
  filled: number;
  readOnly: boolean;
  /** Whether Claude listens for questions. Left out where that is not known. */
  hears?: boolean | undefined;
  /** The threads whose question Claude has read. */
  seen?: readonly string[] | undefined;
  onActive: (active: Active) => void;
  onDraft: (draft: Draft | null) => void;
  onSettle: (picks: Pick[], take: boolean) => void;
  onShow: (at: On) => void;
  /** A text with its cells as links. An address without a sheet is on `here`. */
  cite: (text: string, here?: string) => ReactNode;
  /** Closes the panel, and goes back to the sheet. */
  onClose: () => void;
}

/** Everything that waits for the person: suggestions with what they would do, and the comments. */
export function ReviewPanel(props: ReviewPanelProps) {
  const panel = useRef<HTMLElement>(null);
  useOver(panel, props.id, props.hidden, props.onClose);
  const writing = useRef<HTMLElement>(null);
  useEffect(() => {
    const field = props.draft && writing.current?.querySelector('textarea');
    if (!field) return;
    field.focus({ preventScroll: true });
    // Below many suggestions it would open out of sight. In a low window, the field counts most.
    writing.current?.scrollIntoView({ block: 'nearest' });
    field.scrollIntoView({ block: 'nearest' });
  }, [props.draft]);
  const { id, state, review, grid, sheet, active, draft, filled, readOnly } = props;
  const { onActive, onDraft, onSettle, onShow, onClose } = props;
  const { suggestions, threads } = state;
  // Out of sight nothing is worked out again.
  const [version, setVersion] = useState(state.version);
  if (!props.hidden && version !== state.version) setVersion(state.version);
  const { selection } = useGridState(grid);
  const [showResolved, setShowResolved] = useState(false);
  useMinute();
  const all = suggestions.map(({ id }) => ({ id }));
  const total = useImpact(review, version, all.length > 1 ? all : null);
  const open = threads.filter((t) => !t.resolved);
  const shown = showResolved ? threads : open;
  // Claude is at work on what it has read, so it is not away.
  const working = open.some(({ id }) => props.seen?.includes(id));
  const resolved = threads.length - open.length;
  const left = useRef<string | null>(null);
  const say = (words: Say) => {
    if (review.say(words) === null) return false;
    if (words.type === 'resolve' && words.resolved) left.current = words.id;
    return true;
  };
  const comments = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!left.current || open.some((t) => t.id === left.current)) return;
    left.current = null;
    if (document.activeElement && document.activeElement !== document.body) return;
    // The button that was pressed went away with its comment.
    const next = comments.current?.querySelector<HTMLElement>('.dc-thread[tabindex]');
    (next ?? comments.current?.querySelector('button'))?.focus();
  });

  const cards = useRef(new Map<string, HTMLElement>());
  const card = (id: string) => (el: HTMLElement | null) => {
    if (el) cards.current.set(id, el);
    else cards.current.delete(id);
  };
  useEffect(() => {
    if (active && !props.hidden) cards.current.get(active.id)?.scrollIntoView({ block: 'nearest' });
  }, [active, props.hidden]);
  const show = (kind: 'suggestion' | 'thread', id: string, at: On | null) => {
    onActive({ kind, id });
    if (at) onShow(at);
  };

  return (
    <aside
      ref={panel}
      tabIndex={-1}
      id={id}
      hidden={props.hidden}
      className="sc-review"
      aria-label="Suggestions and comments"
      onKeyDown={(e) => {
        if (e.key !== 'Escape' || e.defaultPrevented) return;
        e.stopPropagation();
        onClose();
      }}
    >
      <header className="sc-review-head">
        <h2>Suggestions</h2>
        <IconButton size="sm" label="Close suggestions and comments" onClick={onClose}>
          <X size={ICON_SIZE.lg} aria-hidden="true" />
        </IconButton>
      </header>
      {suggestions.length === 0 && (
        <p className="sc-review-empty">
          Nothing waits for you. {THE_AI_FIRST}’s suggestions show up here.
        </p>
      )}
      {suggestions.length > 1 && (
        <section className="sc-review-all" aria-label="All suggestions together">
          <p>{suggestions.length} suggestions together:</p>
          <ImpactView impact={total.impact} now={total.now} />
          <div>
            <Button
              size="sm"
              aria-disabled={!total.ready || readOnly}
              onClick={() => total.ready && !readOnly && onSettle(all, true)}
            >
              Accept all
            </Button>
            <Button
              size="sm"
              variant="ghost"
              aria-disabled={readOnly}
              onClick={() => !readOnly && onSettle(all, false)}
            >
              Reject all
            </Button>
          </div>
        </section>
      )}
      {suggestions.map((suggestion) => (
        <SuggestionItem
          cite={props.cite}
          key={suggestion.id}
          ref={card(suggestion.id)}
          suggestion={suggestion}
          review={review}
          version={version}
          readOnly={readOnly}
          active={active?.kind === 'suggestion' && active.id === suggestion.id}
          part={selectedPart(suggestion, sheet, selection.ranges)}
          onSettle={onSettle}
          onOpen={() => show('suggestion', suggestion.id, firstPlace(suggestion.changes))}
        />
      ))}

      <header className="sc-review-head">
        <h2>Comments</h2>
      </header>
      {draft && (
        <ThreadCard ref={writing} active claude={draft.toClaude} aria-label="New comment">
          {draft.toClaude && <ThreadKicker />}
          <ThreadQuote>{draft.where}</ThreadQuote>
          <Write
            key={filled}
            about="new"
            // The words stay when the person selects other cells for them.
            autoFocus
            readOnly={readOnly}
            label={
              draft.toClaude
                ? `${AI_COMMANDS.ask} about ${draft.where}`
                : `Comment on ${draft.where}`
            }
            placeholder={draft.toClaude ? ASK_CLAUDE.placeholder : 'Add a comment'}
            submitLabel={draft.toClaude ? ASK_CLAUDE.submit : 'Comment'}
            toClaude={draft.toClaude}
            mentionsClaude={asksAi}
            onSay={(text) => {
              const { on, toClaude, about } = draft;
              const words = about ? `About ${about}: ${text}` : text;
              const id = review.say({ type: 'start', on, text: words, toClaude });
              if (id === null) return false;
              onDraft(null);
              onActive({ kind: 'thread', id });
              return true;
            }}
            onCancel={() => onDraft(null)}
          />
        </ThreadCard>
      )}
      {!draft && shown.length === 0 && (
        <p className="sc-review-empty">
          Select cells and press <Kbd keys="Alt-M" /> to comment, or <Kbd keys="Alt-A" /> to ask{' '}
          {THE_AI}.
        </p>
      )}
      <div ref={comments} className="sc-review-threads">
        {shown.map((thread) => (
          <ThreadItem
            key={thread.id}
            ref={card(thread.id)}
            thread={thread}
            active={active?.kind === 'thread' && active.id === thread.id}
            readOnly={readOnly}
            say={say}
            asks={
              props.seen?.includes(thread.id)
                ? 'seen'
                : props.hears === false && !working
                  ? 'away'
                  : 'waiting'
            }
            onOpen={() => show('thread', thread.id, firstPlace(thread.spots))}
            cite={props.cite}
          />
        ))}
        {resolved > 0 && (
          <Button size="sm" variant="ghost" onClick={() => setShowResolved(!showResolved)}>
            {showResolved ? 'Hide resolved' : `Show ${many(resolved, 'resolved', 'resolved')}`}
          </Button>
        )}
      </div>
    </aside>
  );
}

/**
 * In a narrow window the panel covers the cells. It then takes the keys as it opens, and Escape anywhere or
 * a press beside it closes it, as the other panels do.
 */
function useOver(
  panel: RefObject<HTMLElement | null>,
  id: string,
  hidden: boolean,
  onClose: () => void,
): void {
  const close = useEffectEvent(onClose);
  useEffect(() => {
    const at = panel.current;
    if (hidden || !at) return;
    const isOver = () => getComputedStyle(at).position === 'absolute';
    const isAbove = () =>
      !!document.querySelector(':is([role="menu"], [role="dialog"], [role="alertdialog"])[data-state="open"]'); // prettier-ignore
    if (isOver() && !at.contains(document.activeElement)) at.focus({ preventScroll: true });
    const press = (e: PointerEvent) => {
      const on = e.target instanceof Element ? e.target : null;
      if (!isOver() || at.contains(on) || isAbove()) return;
      if (!on?.closest(`[aria-controls="${id}"], .dc-tooltip, .dc-export`)) close();
    };
    const key = (e: KeyboardEvent) => {
      if (e.key !== 'Escape' || e.defaultPrevented || e.isComposing || !isOver() || isAbove())
        return;
      const on = e.target instanceof Element ? e.target : null;
      if (!on?.closest('input, textarea') || on.closest('[role="grid"]')) close();
    };
    addEventListener('pointerdown', press, true);
    addEventListener('keydown', key);
    return () => {
      removeEventListener('pointerdown', press, true);
      removeEventListener('keydown', key);
    };
  }, [panel, id, hidden]);
}

/** Draws again every minute, so that "5 min ago" stays true. */
function useMinute(): void {
  const [, set] = useState(0);
  useEffect(() => {
    const timer = setInterval(() => set((n) => n + 1), 60_000);
    return () => clearInterval(timer);
  }, []);
}
