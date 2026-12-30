import { AI_COMMANDS, THE_AI, THE_AI_FIRST, authorName } from '../ai';
import {
  forwardRef,
  useEffect,
  useImperativeHandle,
  useLayoutEffect,
  useRef,
  type HTMLAttributes,
  type ReactNode,
} from 'react';
import clsx from 'clsx';
import { Check, RotateCcw, Sparkles } from '../icons';
import { IconButton } from '../components/Button';
import { focusOn } from '../components/focus';
import type { AuthorKind } from './presence';

export interface ThreadCardProps extends HTMLAttributes<HTMLElement> {
  /** The thread the person is on: a stronger border and shadow. */
  active?: boolean;
  status?: 'open' | 'resolved';
  /** A resolved thread shown as one quiet line. */
  collapsed?: boolean;
  /** The thread is addressed to Claude: an edge in its colour on the left. */
  claude?: boolean;
  /** The text it was on has gone: the quote is struck through. */
  detached?: boolean;
}

/** The card that had the keys and went, until the page has settled. */
let left: { thread?: string; next: HTMLElement | null } | null = null;

/**
 * The card a comment thread sits in. Compose it from ThreadKicker, ThreadQuote, CommentList (or
 * ResolvedSummary when collapsed) and a Composer. When what had the keys goes, as Resolve and Reopen do,
 * the card takes them. Give it `data-thread` with the thread's id, and they follow it to another list too;
 * without the thread they go to the next card.
 */
export const ThreadCard = forwardRef<HTMLElement, ThreadCardProps & { 'data-thread'?: string }>(
  function ThreadCard(
    { active, status = 'open', collapsed, claude, detached, className, onFocus, onBlur, ...rest },
    ref,
  ) {
    const box = useRef<HTMLElement>(null);
    useImperativeHandle(ref, () => box.current!);
    const thread = rest['data-thread'];
    /** Whether the keys are in the card. React says nothing when what has them goes. */
    const inside = useRef(false);
    useLayoutEffect(() => {
      const card = box.current!;
      return () => {
        if (!card.contains(document.activeElement)) return;
        const all = [...document.querySelectorAll<HTMLElement>('.dc-thread')];
        const at = all.indexOf(card);
        const mine = { thread, next: all[at + 1] ?? all[at - 1] ?? null };
        left = mine;
        setTimeout(() => {
          if (left !== mine) return;
          left = null;
          if (document.activeElement === document.body && mine.next?.isConnected)
            focusOn(mine.next);
        });
      };
    }, [thread]);
    useEffect(() => {
      const elsewhere = (e: FocusEvent) => {
        if (!box.current?.contains(e.target as Node)) inside.current = false;
      };
      document.addEventListener('focusin', elsewhere);
      return () => document.removeEventListener('focusin', elsewhere);
    }, []);
    useLayoutEffect(() => {
      if (document.activeElement !== document.body) return;
      const came = left && thread !== undefined && left.thread === thread;
      if (!came && !inside.current) return;
      left = null;
      focusOn(box.current!);
    });
    return (
      <article
        ref={box}
        className={clsx('dc-thread', className)}
        data-active={active || undefined}
        data-status={status}
        data-collapsed={collapsed || undefined}
        data-claude={claude || undefined}
        data-detached={detached || undefined}
        onFocus={(e) => {
          inside.current = true;
          onFocus?.(e);
        }}
        onBlur={(e) => {
          inside.current = false;
          onBlur?.(e);
        }}
        {...rest}
      />
    );
  },
);

/** A line above a new thread that is a question for Claude. */
export function ThreadKicker({
  children = `${AI_COMMANDS.ask} about this`,
}: {
  children?: ReactNode;
}) {
  return (
    <p className="dc-thread-kicker">
      <Sparkles size={14} aria-hidden="true" />
      {children}
    </p>
  );
}

/** The text the thread is on, in the page's serif, two lines at most. */
export function ThreadQuote({ children }: { children: ReactNode }) {
  return <blockquote className="dc-thread-quote">{children}</blockquote>;
}

/**
 * Who took part in a thread, each once, in the order they came, by `authorName`: "You", "You and AI", "You and 2 more".
 */
export function whoTalked(authors: string[]): string {
  const [first = '', ...others] = [...new Set(authors)];
  if (others.length === 0) return first;
  return `${first} and ${others.length === 1 ? others[0] : `${others.length} more`}`;
}

/** A resolved thread folded to one line, with Reopen. */
export function ResolvedSummary({
  children,
  onExpand,
  onReopen,
}: {
  /** "Resolved · Ada and 2 more", with the names from `whoTalked`. */
  children: ReactNode;
  onExpand: () => void;
  onReopen: () => void;
}) {
  return (
    <div className="dc-thread-collapsed">
      <button type="button" className="dc-thread-expand" onClick={onExpand}>
        <Check size={14} aria-hidden="true" />
        <span>{children}</span>
      </button>
      <IconButton label="Reopen" size="sm" onClick={onReopen}>
        <RotateCcw size={15} aria-hidden="true" />
      </IconButton>
    </div>
  );
}

export function CommentList({ children }: { children: ReactNode }) {
  return <ol className="dc-thread-comments">{children}</ol>;
}

export function CommentItem({ kind, children }: { kind: AuthorKind; children: ReactNode }) {
  return (
    <li className="dc-comment" data-kind={kind}>
      {children}
    </li>
  );
}

function initial(name: string): string {
  return (name.trim()[0] ?? '?').toUpperCase();
}

/** A person's initial on the accent tint, or the AI's sparkle on its colour. */
export function Avatar({ name, kind }: { name: string; kind: AuthorKind }) {
  return (
    <span className="dc-avatar" data-kind={kind} aria-hidden="true">
      {kind === 'claude' ? <Sparkles size={12} /> : initial(name)}
    </span>
  );
}

/** Avatar, name, time and the comment's actions (resolve, a menu). */
export function CommentHeader({
  name,
  kind,
  dateTime,
  time,
  actions,
}: {
  name: string;
  kind: AuthorKind;
  /** The ISO time for the `<time>` element, and the words shown: "5 min ago · edited". */
  dateTime: string;
  time: ReactNode;
  actions?: ReactNode;
}) {
  return (
    <header className="dc-comment-header">
      <Avatar name={name} kind={kind} />
      <span className="dc-comment-meta">
        <span className="dc-comment-author">{authorName({ name, kind })}</span>
        <time dateTime={dateTime} className="dc-comment-time">
          {time}
        </time>
      </span>
      <span className="dc-comment-actions">{actions}</span>
    </header>
  );
}

/** A comment's text. Pass rendered Markdown as children, or plain text. */
export function CommentText({ children, ...rest }: HTMLAttributes<HTMLDivElement>) {
  return (
    <div className="dc-comment-body" {...rest}>
      {children}
    </div>
  );
}

/** What the box for words to Claude says, the same in every canvas. */
export const ASK_CLAUDE = {
  placeholder: 'Ask a question or describe a change',
  submit: AI_COMMANDS.ask,
} as const;

/** The quiet tag under a comment for Claude: `kept` while no Claude is listening for it. */
export function SentToClaude({
  kept,
  children = kept ? `Kept for ${THE_AI}` : `Sent to ${THE_AI}`,
}: {
  kept?: boolean;
  children?: ReactNode;
}) {
  return (
    <p className="dc-sent-to-claude">
      <Sparkles size={12} aria-hidden="true" />
      {children}
    </p>
  );
}

/** Where a question for Claude stands, under it. */
export function QuestionStatus({
  state,
  children,
}: {
  /** It waits for Claude, Claude has it, or no Claude is listening for it. */
  state: 'waiting' | 'seen' | 'away';
  /** What there is to say beside that, such as where the answer will be. */
  children?: ReactNode;
}) {
  return (
    <p className="dc-question-status" role="status">
      {
        {
          waiting: `Waiting for ${THE_AI}.`,
          seen: `${THE_AI_FIRST} has seen this.`,
          away: `${THE_AI_FIRST} is not listening now. Your question is kept until it is. Send Claude Code any message, and it reads this first.`,
        }[state]
      }
      {children && <> {children}</>}
    </p>
  );
}
