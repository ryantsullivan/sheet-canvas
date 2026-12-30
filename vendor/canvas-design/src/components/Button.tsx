import { forwardRef, useEffect, useState, type ButtonHTMLAttributes, type ReactNode } from 'react';
import { Tooltip as RTooltip } from 'radix-ui';
import clsx from 'clsx';

type Variant = 'primary' | 'secondary' | 'ghost' | 'danger';
type Size = 'sm' | 'md';

export interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: Variant;
  size?: Size;
}

/** Whether the last thing that was used is the keyboard. */
let byKeys = true;
if (typeof window !== 'undefined') {
  window.addEventListener('keydown', () => (byKeys = true), true);
  window.addEventListener('pointerdown', () => (byKeys = false), true);
}

/**
 * A button that is switched off by its own press, as Undo is after the last step, keeps the keyboard until
 * the person leaves it. The browser takes that from a disabled one, and the next Tab would start anywhere.
 * After a press of the mouse it does not: the next key is meant for the content.
 */
function useKeepsFocus({
  disabled,
  onFocus,
  onBlur,
  ...rest
}: ButtonHTMLAttributes<HTMLButtonElement>): ButtonHTMLAttributes<HTMLButtonElement> {
  const [here, setHere] = useState(false);
  const keeps = !!disabled && here && byKeys;
  useEffect(() => {
    // The browser does not say that a button lost the focus by being switched off.
    if (disabled && !keeps) setHere(false);
  }, [disabled, keeps]);
  return {
    ...rest,
    disabled: disabled && !keeps,
    onFocus: (e) => {
      setHere(true);
      onFocus?.(e);
    },
    onBlur: (e) => {
      setHere(false);
      onBlur?.(e);
    },
    ...(keeps && {
      'aria-disabled': true,
      onClick: (e) => e.preventDefault(),
      onPointerDown: undefined,
      onKeyDown: undefined,
    }),
  };
}

export const Button = forwardRef<HTMLButtonElement, ButtonProps>(function Button(
  { variant = 'secondary', size = 'md', className, type = 'button', ...rest },
  ref,
) {
  return (
    <button
      ref={ref}
      type={type}
      className={clsx('dc-button', `dc-button-${variant}`, `dc-button-${size}`, className)}
      {...useKeepsFocus(rest)}
    />
  );
});

export interface IconButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  /** The accessible name, also shown as the tooltip. */
  label: string;
  /** A key hint shown in the tooltip, such as "Mod-B". */
  shortcut?: string;
  /** `mixed` when it holds for only some of what is selected. */
  pressed?: boolean | 'mixed';
  size?: Size;
  children: ReactNode;
}

/** A square button with an icon, a tooltip and an accessible name. */
export const IconButton = forwardRef<HTMLButtonElement, IconButtonProps>(function IconButton(
  { label, shortcut, pressed, size = 'md', className, children, type = 'button', ...rest },
  ref,
) {
  return (
    <Tooltip content={label} shortcut={shortcut}>
      <button
        ref={ref}
        type={type}
        aria-label={label}
        aria-pressed={pressed}
        className={clsx('dc-icon-button', `dc-icon-button-${size}`, className)}
        {...useKeepsFocus(rest)}
      >
        {children}
      </button>
    </Tooltip>
  );
});

export interface LabelButtonProps extends Omit<ButtonProps, 'children'> {
  /** The word on the button, which is also its name and in its tooltip. */
  label: string;
  icon?: ReactNode;
  /** Shows only the icon, as where the window is narrow. The name stays for a screen reader. */
  iconOnly?: boolean;
  shortcut?: string;
}

/** A button with an icon and a word, whose word can drop away where there is little room. */
export const LabelButton = forwardRef<HTMLButtonElement, LabelButtonProps>(function LabelButton(
  { label, icon, iconOnly, shortcut, ...rest },
  ref,
) {
  return (
    <Tooltip content={label} shortcut={shortcut}>
      <Button ref={ref} aria-label={iconOnly ? label : undefined} {...rest}>
        {icon}
        {!iconOnly && label}
      </Button>
    </Tooltip>
  );
});

/** Wraps the app once so tooltips share one delay: half a second, then instant while moving along. */
export function TooltipProvider({ children }: { children: ReactNode }) {
  return (
    <RTooltip.Provider delayDuration={500} skipDelayDuration={200}>
      {children}
    </RTooltip.Provider>
  );
}

export function Tooltip({
  content,
  shortcut,
  children,
  side = 'bottom',
  open,
  onOpenChange,
}: {
  content: ReactNode;
  shortcut?: string;
  children: ReactNode;
  side?: 'top' | 'bottom' | 'left' | 'right';
  /** Holds the tooltip open or shut, as in the gallery. Leave it out to follow hover and focus. */
  open?: boolean;
  /** Hover or focus wants it open or shut, for one that is held. */
  onOpenChange?: (open: boolean) => void;
}) {
  return (
    <RTooltip.Root open={open} onOpenChange={onOpenChange}>
      <RTooltip.Trigger
        asChild
        onFocus={(e) => {
          // A menu that closes gives its button the focus back. After a press nobody asked what it is.
          if (!byKeys) e.preventDefault();
        }}
      >
        {children}
      </RTooltip.Trigger>
      <RTooltip.Portal>
        {/* What it is about can be pushed out of sight while it shows. */}
        <RTooltip.Content className="dc-tooltip" side={side} sideOffset={6} hideWhenDetached>
          {content}
          {shortcut && <Kbd keys={shortcut} />}
        </RTooltip.Content>
      </RTooltip.Portal>
    </RTooltip.Root>
  );
}

const isMac = typeof navigator !== 'undefined' && /Mac|iPhone|iPad/.test(navigator.platform);

/** Shows a Tiptap-style key combination ("Mod-Shift-K") the way this platform writes it. */
export function formatKeys(keys: string): string[] {
  return keys.split('-').map((k) => {
    switch (k) {
      case 'Mod':
        return isMac ? '⌘' : 'Ctrl';
      case 'Shift':
        return isMac ? '⇧' : 'Shift';
      case 'Alt':
        return isMac ? '⌥' : 'Alt';
      case 'Enter':
        return '↵';
      case 'ArrowUp':
        return '↑';
      case 'ArrowDown':
        return '↓';
      case 'ArrowLeft':
        return '←';
      case 'ArrowRight':
        return '→';
      case 'PageUp':
        return 'Page Up';
      case 'PageDown':
        return 'Page Down';
      case 'Minus':
        return '−';
      default:
        return k.length === 1 ? k.toUpperCase() : k;
    }
  });
}

export function Kbd({ keys }: { keys: string }) {
  return (
    <span className="dc-kbd" aria-label={keys.replace(/Mod/g, isMac ? 'Command' : 'Control')}>
      {formatKeys(keys).map((k, i) => (
        <kbd key={i}>{k}</kbd>
      ))}
    </span>
  );
}
