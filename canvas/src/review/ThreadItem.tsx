import { forwardRef, useState, type ReactNode } from 'react';
import {
  CommentHeader,
  CommentItem,
  CommentList,
  CommentText,
  ContextMenu,
  IconButton,
  ResolvedSummary,
  QuestionStatus,
  ThreadCard,
  ThreadQuote,
  browserMenu,
  asksAi,
} from '@canvas/design';
import { Check, ICON_SIZE, RotateCcw, Table } from '@canvas/design/icons';
import { menuOf } from '../menuItems';
import type { Say, Thread } from './source';
import { ago, keepWords } from './words';
import { Said } from './Said';
import { Write } from './Write';

export interface ThreadItemProps {
  thread: Thread;
  active: boolean;
  readOnly: boolean;
  /** False when it was not done; the words then stay. */
  say: (say: Say) => boolean;
  /** Where a question to Claude stands while it waits. */
  asks: 'waiting' | 'seen' | 'away';
  onOpen: () => void;
  /** A text with its cells as links. An address without a sheet is on `here`. */
  cite: (text: string, here?: string) => ReactNode;
}

/** One comment thread and its answers. */
export const ThreadItem = forwardRef<HTMLElement, ThreadItemProps>(function ThreadItem(
  { thread, active, readOnly, say, asks, onOpen, cite },
  ref,
) {
  const { id, resolved, waits, spots, comments } = thread;
  const [open, setOpen] = useState(false);
  const where = spots.length ? spots.map((s) => s.name).join(', ') : 'The whole workbook';
  const detached = spots.length > 0 && spots.every((s) => !s.range);
  const claude = comments.some((c) => c.toClaude || c.author.claude);
  const last = comments.at(-1);
  const label = `Comment on ${where}`;
  if (resolved && !open)
    return (
      <ThreadCard ref={ref} status="resolved" collapsed aria-label={`${label}, resolved`}>
        <ResolvedSummary
          onExpand={() => setOpen(true)}
          onReopen={() => !readOnly && say({ type: 'resolve', id, resolved: false })}
        >
          <span className="sc-resolved">
            <span className="sc-change-at">{where}</span> {comments[0]?.body}
          </span>
        </ResolvedSummary>
      </ThreadCard>
    );
  const resolve = () => {
    if (say({ type: 'resolve', id, resolved: !resolved })) setOpen(false);
  };
  const menu = menuOf([
    detached || !spots.length ? [] : [{ label: 'Show the cells', icon: Table, act: onOpen }],
    [
      {
        label: resolved ? 'Reopen' : 'Resolve',
        icon: resolved ? RotateCcw : Check,
        off: readOnly,
        act: resolve,
      },
    ],
  ]);
  return (
    <ContextMenu label={label} groups={menu}>
      <ThreadCard
        ref={ref}
        tabIndex={-1}
        active={active}
        claude={claude}
        detached={detached}
        status={resolved ? 'resolved' : 'open'}
        aria-label={label}
        onClick={onOpen}
      >
        <ThreadQuote>{where}</ThreadQuote>
        {detached && <p className="sc-change-more">These cells are gone.</p>}
        <div className="dc-page-menu" onContextMenu={keepWords}>
          <CommentList>
            {comments.map((comment, i) => (
              <CommentItem key={comment.id} kind={comment.author.claude ? 'claude' : 'person'}>
                <CommentHeader
                  name={comment.author.name}
                  kind={comment.author.claude ? 'claude' : 'person'}
                  dateTime={comment.createdAt}
                  time={ago(comment.createdAt)}
                  actions={
                    i === 0 && (
                      <IconButton
                        size="sm"
                        label={resolved ? 'Reopen' : 'Resolve'}
                        disabled={readOnly}
                        onClick={(e) => {
                          e.stopPropagation();
                          resolve();
                        }}
                      >
                        {resolved ? (
                          <RotateCcw size={ICON_SIZE.lg} aria-hidden="true" />
                        ) : (
                          <Check size={ICON_SIZE.lg} aria-hidden="true" />
                        )}
                      </IconButton>
                    )
                  }
                />
                <CommentText className="dc-comment-body sc-comment-body">
                  {comment.author.claude ? (
                    <Said text={comment.body} cite={(text) => cite(text, spots[0]?.sheet)} />
                  ) : (
                    cite(comment.body, spots[0]?.sheet)
                  )}
                </CommentText>
                {waits && comment === last && <QuestionStatus state={asks} />}
              </CommentItem>
            ))}
          </CommentList>
        </div>
        <div className="sc-reply" {...browserMenu}>
          <Write
            about={id}
            compact
            readOnly={readOnly}
            label={`Reply to the comment on ${where}`}
            placeholder="Reply"
            submitLabel="Reply"
            toClaude={claude}
            mentionsClaude={asksAi}
            onSay={(text) => say({ type: 'reply', id, text })}
          />
        </div>
      </ThreadCard>
    </ContextMenu>
  );
});
