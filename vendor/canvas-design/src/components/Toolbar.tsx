import { forwardRef, type HTMLAttributes, type ReactNode } from 'react';
import clsx from 'clsx';
import { Tooltip } from './Button';

/**
 * A floating toolbar: a raised strip of small buttons over the content (the text selection, a table,
 * a chart). Give it `role="toolbar"` and an `aria-label`, and move focus between buttons with arrows.
 */
export const Toolbar = forwardRef<HTMLDivElement, HTMLAttributes<HTMLDivElement>>(function Toolbar(
  { className, ...rest },
  ref,
) {
  return <div ref={ref} className={clsx('dc-bubble-bar', className)} {...rest} />;
});

export interface ToolbarButtonProps {
  /** The accessible name and the tooltip. A wide button shows its text instead of an aria-label. */
  label: string;
  shortcut?: string;
  /** `mixed` when it holds for only some of what is selected. */
  pressed?: boolean | 'mixed';
  /** Text rather than a square icon. */
  wide?: boolean;
  /** `claude` for actions that hand work to Claude. */
  tone?: 'claude';
  className?: string;
  disabled?: boolean;
  onClick: () => void;
  children: ReactNode;
}

/** A toolbar button with a tooltip above it. */
export function ToolbarButton({
  label,
  shortcut,
  pressed,
  wide,
  tone,
  className,
  disabled,
  onClick,
  children,
}: ToolbarButtonProps) {
  return (
    <Tooltip content={label} shortcut={shortcut} side="top">
      <button
        type="button"
        disabled={disabled}
        aria-label={wide ? undefined : label}
        aria-pressed={pressed}
        className={clsx(
          'dc-bubble-button',
          wide && 'dc-bubble-button-wide',
          tone === 'claude' && 'dc-bubble-claude',
          className,
        )}
        onClick={onClick}
      >
        {children}
      </button>
    </Tooltip>
  );
}

export function ToolbarSeparator() {
  return <span className="dc-bubble-sep" aria-hidden="true" />;
}
