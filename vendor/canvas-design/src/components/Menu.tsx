import { useRef, useState, type ReactNode } from 'react';
import { DropdownMenu } from 'radix-ui';
import { Kbd } from './Button';
import { useKeysBack } from './focus';
import { notOutside, useOutsideOnlyCloses } from './press';

/** A dropdown menu on Radix primitives, styled by the design system. */
export function Menu({
  trigger,
  children,
  align = 'end',
  label,
  open: held,
}: {
  trigger: ReactNode;
  children: ReactNode;
  align?: 'start' | 'center' | 'end';
  label?: string;
  /** Holds the menu open, as in the gallery. Leave it out in products. */
  open?: boolean;
}) {
  const button = useRef<HTMLButtonElement>(null);
  const content = useRef<HTMLDivElement>(null);
  const [open, setOpen] = useState(false);
  const back = useKeysBack();
  const press = () => {
    back.dismissed();
    setOpen(false);
  };
  useOutsideOnlyCloses(open && held === undefined, content, press, button);
  // Not modal: a modal menu hides the rest of the page with aria-hidden while the controls in it stay
  // focusable, which fails WCAG (axe: aria-hidden-focus). The open menu still takes focus, moves
  // with the arrow keys, and closes on Escape, Tab or a press outside; that press only closes it,
  // as a modal menu's would, and never also reaches what is under the pointer.
  return (
    <DropdownMenu.Root
      modal={false}
      open={held ?? open}
      onOpenChange={(opens) => {
        setOpen(opens);
        if (opens) back.opened();
        // A menu chosen from while it was still coming in stays until that ends. When it opens again
        // before then, it does not take the focus by itself.
        if (opens) content.current?.focus({ preventScroll: true });
      }}
    >
      <DropdownMenu.Trigger asChild ref={button}>
        {trigger}
      </DropdownMenu.Trigger>
      <DropdownMenu.Portal>
        <DropdownMenu.Content
          ref={content}
          className="dc-menu"
          align={align}
          sideOffset={6}
          collisionPadding={8}
          aria-label={label}
          onPointerDownOutside={notOutside(content, button)}
          onEscapeKeyDown={back.dismissed}
          onCloseAutoFocus={back.closed}
        >
          {children}
        </DropdownMenu.Content>
      </DropdownMenu.Portal>
    </DropdownMenu.Root>
  );
}

export function MenuItem({
  children,
  onSelect,
  shortcut,
  icon,
  disabled,
}: {
  children: ReactNode;
  onSelect: () => void;
  shortcut?: string;
  icon?: ReactNode;
  disabled?: boolean;
}) {
  return (
    <DropdownMenu.Item className="dc-menu-item" onSelect={onSelect} disabled={disabled}>
      {icon && <span className="dc-menu-icon">{icon}</span>}
      <span className="dc-menu-label">{children}</span>
      {shortcut && <Kbd keys={shortcut} />}
    </DropdownMenu.Item>
  );
}

export function MenuRadioGroup({
  value,
  onValueChange,
  children,
}: {
  value: string;
  onValueChange: (v: string) => void;
  children: ReactNode;
}) {
  return (
    <DropdownMenu.RadioGroup value={value} onValueChange={onValueChange}>
      {children}
    </DropdownMenu.RadioGroup>
  );
}

export function MenuRadioItem({ value, children }: { value: string; children: ReactNode }) {
  return (
    <DropdownMenu.RadioItem className="dc-menu-item" value={value}>
      <span className="dc-menu-check">
        <DropdownMenu.ItemIndicator aria-hidden="true">✓</DropdownMenu.ItemIndicator>
      </span>
      <span className="dc-menu-label">{children}</span>
    </DropdownMenu.RadioItem>
  );
}

export function MenuLabel({ children }: { children: ReactNode }) {
  return <DropdownMenu.Label className="dc-menu-heading">{children}</DropdownMenu.Label>;
}

export function MenuSeparator() {
  return <DropdownMenu.Separator className="dc-menu-separator" />;
}
