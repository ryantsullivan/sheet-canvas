import {
  forwardRef,
  useEffect,
  useImperativeHandle,
  useRef,
  type HTMLAttributes,
  type ReactNode,
} from 'react';
import clsx from 'clsx';
import { Check, CloudOff, X } from '../icons';
import { IconButton } from '../components/Button';
import { typesIn } from '../commands';
import { FirstVersion } from './FirstVersion';

export interface CanvasShellProps {
  /** True while the person types: the chrome fades to a quarter until the pointer moves. */
  typing?: boolean;
  /** Standard (52rem) or wide pages. */
  width?: 'standard' | 'wide';
  /** The id of the main content, for the skip link. */
  mainId?: string;
  skipLabel?: string;
  /** The engine cannot be reached, so what is typed now is only on this page. */
  offline?: boolean;
  children: ReactNode;
}

/** A connection that breaks without a word is noticed only after a while; what was typed then is not saved. */
const NOTICED_MS = 60_000;

/** The field that has the keyboard, if the person can type in it. */
function typedIn(): HTMLElement | null {
  const el = document.activeElement;
  if (!(el instanceof HTMLElement)) return null;
  return el.isContentEditable || el.matches('input, textarea') ? el : null;
}

/**
 * A field gives its words to the canvas when the person leaves it. Closing or reloading the page is
 * leaving it too, but the browser does not say so to the field. While nothing can be saved, the
 * browser asks before it closes the page on what was typed.
 */
function useWordsKept(offline: boolean) {
  const lastInput = useRef(-Infinity);
  useEffect(() => {
    const leave = () => typedIn()?.blur();
    const note = () => {
      lastInput.current = performance.now();
    };
    addEventListener('pagehide', leave);
    addEventListener('input', note, true);
    return () => {
      removeEventListener('pagehide', leave);
      removeEventListener('input', note, true);
    };
  }, []);
  useEffect(() => {
    if (!offline) return;
    const since = typedIn() ? -Infinity : performance.now() - NOTICED_MS;
    const ask = (e: BeforeUnloadEvent) => {
      if (lastInput.current > since) e.preventDefault();
    };
    addEventListener('beforeunload', ask);
    return () => removeEventListener('beforeunload', ask);
  }, [offline]);
}

/** The frame: a top bar, the content with a rail on each side, and a status bar. */
export function CanvasShell({
  typing,
  width = 'standard',
  mainId = 'dc-page',
  skipLabel = 'Skip to the document',
  offline = false,
  children,
}: CanvasShellProps) {
  useWordsKept(offline);
  return (
    <div className="dc-shell" data-typing={typing || undefined} data-width={width}>
      <a className="dc-skip" href={`#${mainId}`}>
        {skipLabel}
      </a>
      {children}
      <FirstVersion />
    </div>
  );
}

/** The three columns under the top bar: left rail, content, right rail. */
export function CanvasBody({ children }: { children: ReactNode }) {
  return <div className="dc-body">{children}</div>;
}

/** A rail beside the content. The left one fades with the chrome while the person types. */
export function Rail({
  side,
  label,
  children,
}: {
  side: 'left' | 'right';
  label: string;
  children?: ReactNode;
}) {
  return (
    <aside className={`dc-rail dc-rail-${side}`} aria-label={label}>
      {children}
    </aside>
  );
}

/** A layer in a rail for cards placed level with their anchor (translateY each card). */
export const RailLayer = forwardRef<HTMLDivElement, HTMLAttributes<HTMLDivElement>>(
  function RailLayer({ className, ...rest }, ref) {
    return <div ref={ref} className={clsx('dc-rail-layer', className)} {...rest} />;
  },
);

/** The quiet top bar: a breadcrumb on the left, actions on the right. */
export function TopBarShell({ start, actions }: { start: ReactNode; actions: ReactNode }) {
  return (
    <header className="dc-topbar">
      {start}
      <div className="dc-topbar-actions">{actions}</div>
    </header>
  );
}

/** Where the person is: a link home, then the current item's path. */
export function Breadcrumb({
  label,
  homeHref = './',
  homeLabel,
  current,
}: {
  /** The landmark's name, such as "Document". */
  label: string;
  homeHref?: string;
  homeLabel: string;
  current: string;
}) {
  return (
    <nav className="dc-breadcrumb" aria-label={label}>
      <a href={homeHref} className="dc-breadcrumb-home">
        {homeLabel}
      </a>
      <span aria-hidden="true">/</span>
      <span aria-current="page">{current}</span>
    </nav>
  );
}

export type ConnectionState = 'connected' | 'saving' | 'connecting' | 'offline';

/**
 * A dot and a word: Saved, Saving, Connecting, Offline. Calm in every state: what is beside it stays where
 * it is when "Saved" becomes "Saving".
 */
export function ConnectionPill({
  state,
  room = 'Saving',
  children,
}: {
  state: ConnectionState;
  /** The longest of the words that come and go, which it keeps room for. */
  room?: string;
  children: ReactNode;
}) {
  return (
    <span className="dc-connection" data-status={state}>
      <span className="dc-connection-dot" aria-hidden="true" />
      <span className="dc-connection-words" data-room={room}>
        {children}
      </span>
    </span>
  );
}

/** The status bar along the bottom. Empty, it takes no room. */
export function StatusBarShell({ children }: { children?: ReactNode }) {
  return (
    <footer className="dc-statusbar" aria-label="Status">
      {children}
    </footer>
  );
}

/** The right-hand group of the status bar. */
export function StatusGroup({ children }: { children?: ReactNode }) {
  return <div className="dc-status-right">{children}</div>;
}

/**
 * The slot under the top bar for a connection notice. Always render it, so screen readers hear the
 * notice when it appears.
 */
export function ConnectionNoticeSlot({ children }: { children?: ReactNode }) {
  return (
    <div className="dc-connection-banner-slot" role="status">
      {children}
    </div>
  );
}

/** A floating pill: the connection dropped (`offline`) or came back (`back`). */
export function ConnectionNotice({
  tone,
  children,
}: {
  tone: 'offline' | 'back';
  children: ReactNode;
}) {
  const Icon = tone === 'offline' ? CloudOff : Check;
  return (
    <div className="dc-connection-banner" data-tone={tone}>
      <Icon size={16} aria-hidden="true" />
      {children}
    </div>
  );
}

export interface SidePanelProps extends HTMLAttributes<HTMLDivElement> {
  /** `rail` beside the content on wide screens; `panel` slides over from the right on narrow ones. */
  mode: 'rail' | 'panel';
  /** The panel's heading, shown in panel mode. */
  title: string;
  open?: boolean;
  closeLabel?: string;
  onClose?: () => void;
}

/** The panel that is open over the content, of which there is one at a time. */
let openPanel: { close: () => void } | null = null;

/** Whether a panel covers the content. A canvas can also stand it beside the content with its own styles. */
const isOverContent = (panel: Element) =>
  ['fixed', 'absolute'].includes(getComputedStyle(panel).position);

const FIELD =
  'textarea, select *, [contenteditable], input:not([type="range"], [type="checkbox"], [type="radio"])';

/**
 * A rail on wide screens, a closable side panel on narrow ones. Escape, a press beside it and another
 * panel close it, and Escape does so on the content too. It takes the focus as it opens, and Escape and its
 * close button give it back. A press goes on to what is under it, and in a field the first Escape is the
 * field's. Where the canvas's styles put it beside the content (`position: relative`), a press or Escape
 * there leaves it open and it leaves the focus and other panels as they are, since it can change while the
 * person types elsewhere.
 * Give it an `id`, and its button the same in `aria-controls`, so that the button can close it too.
 */
export const SidePanel = forwardRef<HTMLDivElement, SidePanelProps>(function SidePanel(
  {
    mode,
    title,
    open,
    closeLabel,
    onClose,
    className,
    children,
    onKeyDown,
    onKeyDownCapture,
    ...rest
  },
  ref,
) {
  const panel = mode === 'panel';
  const box = useRef<HTMLDivElement>(null);
  useImperativeHandle(ref, () => box.current!);
  const latest = useRef(onClose);
  latest.current = onClose;
  const close = useRef(() => {
    // A field that takes its words as it is left does so before the panel goes.
    const at = document.activeElement;
    if (at instanceof HTMLElement && box.current?.contains(at)) at.blur();
    latest.current?.();
  }).current;
  /** Closed from within, so that the focus goes back to where it was. */
  const back = useRef(false);
  const leave = () => {
    back.current = true;
    close();
  };
  /** Escape was taken before it came to the panel, as an open tooltip does. That does not use it up. */
  const taken = useRef(false);
  const isOver = panel && !!open;
  useEffect(() => {
    const at = box.current;
    if (!isOver || !at) return;
    const me = { close };
    back.current = false;
    let from = document.activeElement;
    if (isOverContent(at)) {
      openPanel?.close();
      openPanel = me;
      if (!at.contains(from)) at.focus({ preventScroll: true });
    }
    // Beside the content it stays while the person goes elsewhere, and the focus goes back to there.
    const enter = ({ relatedTarget: left }: FocusEvent) => {
      if (!(left instanceof Element) || at.contains(left) || isOverContent(at)) return;
      if (!left.closest('[role="menu"], [role="dialog"], [role="alertdialog"]')) from = left;
    };
    at.addEventListener('focusin', enter);
    const id = box.current?.id;
    const button = () => (id ? `[aria-controls="${CSS.escape(id)}"]` : null);
    const press = (e: PointerEvent) => {
      if (box.current && !isOverContent(box.current)) return;
      const on = e.target instanceof Element ? e.target : null;
      const own = button();
      if (box.current?.contains(on) || (own && on?.closest(own))) return;
      // The card of an export makes room for the panel, and would move away under the press.
      if (on?.closest('.dc-tooltip, .dc-export')) return;
      // The press is for a menu or a dialog that is open above the panel, or closes that first.
      if (
        document.querySelector(
          ':is([role="menu"], [role="dialog"], [role="alertdialog"])[data-state="open"]',
        )
      )
        return;
      close();
    };
    // The keys can be on the content beside it, whose own Escape goes first. A field is left first too.
    const key = (e: KeyboardEvent) => {
      const at = e.target;
      if (e.key !== 'Escape' || e.defaultPrevented || e.isComposing || e.keyCode === 229) return;
      if (!(at instanceof Element) || box.current?.contains(at) || typesIn(at)) return;
      if (box.current && !isOverContent(box.current)) return;
      if (at.closest('[role="menu"], [role="dialog"], [role="alertdialog"]')) return;
      close();
    };
    // For styles, and for what closes only once the panel has.
    const mark = () => at.toggleAttribute('data-over', isOverContent(at));
    mark();
    addEventListener('resize', mark);
    addEventListener('pointerdown', press, true);
    addEventListener('keydown', key);
    return () => {
      at.removeEventListener('focusin', enter);
      at.removeAttribute('data-over');
      removeEventListener('resize', mark);
      removeEventListener('pointerdown', press, true);
      removeEventListener('keydown', key);
      if (openPanel === me) openPanel = null;
      if (!back.current) return;
      // The canvas may have put the focus somewhere itself as it closed the panel.
      const now = document.activeElement;
      if (now && now !== document.body && !at.contains(now)) return;
      const own = button();
      // The button may only be there while the panel is closed.
      const to =
        from?.isConnected && from !== document.body ? from : own && document.querySelector(own);
      if (to instanceof HTMLElement) to.focus({ preventScroll: true });
    };
  }, [isOver, close]);
  return (
    <div
      ref={box}
      className={clsx('dc-side-panel', className)}
      data-mode={mode}
      data-open={isOver || undefined}
      role="region"
      aria-label={title}
      hidden={panel && !open}
      // As a rail it is only a place for its cards: a press beside them would put a frame around all.
      tabIndex={panel ? -1 : undefined}
      onKeyDownCapture={(e) => {
        onKeyDownCapture?.(e);
        taken.current = e.defaultPrevented;
      }}
      onKeyDown={(e) => {
        onKeyDown?.(e);
        const at = e.target as Element;
        // What opens from the panel, such as a menu, is over it in the page and not in it.
        if (!isOver || e.key !== 'Escape' || !box.current?.contains(at)) return;
        // Taken by something in the panel, or by an input method.
        const composing = e.nativeEvent.isComposing || e.keyCode === 229;
        if ((e.defaultPrevented && !taken.current) || composing) return;
        e.stopPropagation();
        if (at.closest(FIELD)) box.current.focus();
        else leave();
      }}
      {...rest}
    >
      {panel && (
        <div className="dc-side-panel-header">
          <h2>{title}</h2>
          {onClose && (
            <IconButton
              label={closeLabel ?? `Close ${title.toLowerCase()}`}
              size="sm"
              onClick={leave}
            >
              <X size={16} aria-hidden="true" />
            </IconButton>
          )}
        </div>
      )}
      {children}
    </div>
  );
});

/** The floating button that opens a side panel on narrow screens, with a count when there is one. */
export function PanelToggle({
  label,
  icon,
  count,
  expanded,
  controls,
  onClick,
}: {
  label: string;
  icon?: ReactNode;
  count?: number;
  expanded: boolean;
  controls: string;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      className="dc-panel-toggle"
      aria-expanded={expanded}
      aria-controls={controls}
      onClick={onClick}
    >
      {icon}
      <span>{label}</span>
      {count ? <span className="dc-panel-toggle-count">{count}</span> : null}
    </button>
  );
}
